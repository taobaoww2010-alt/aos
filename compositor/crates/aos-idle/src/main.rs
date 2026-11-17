//! AOS 空闲检测
//!
//! 通过 `ext-idle-notify-v1` 订阅合成器的空闲通知，按配置依次执行：
//! 调暗（合成器半透明遮罩）→ 锁屏（IPC 请求）→ 挂起（systemctl）。
//! 任意输入都会收到 `resumed`，撤掉遮罩并重新计时。
//!
//! 配置文件：`$XDG_CONFIG_HOME/aos/idle.toml`（缺省 `~/.config/aos/idle.toml`），
//! 不存在时读取 `/etc/xdg/aos/idle.toml`，都没有就用内置默认值。

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use aos_ipc::{Event, IpcClient, Request};
use calloop::timer::{TimeoutAction, Timer};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    self, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

/// 状态机轮询间隔
const TICK: Duration = Duration::from_secs(1);
/// IPC 断线重连间隔
const IPC_RETRY: Duration = Duration::from_secs(1);

/// 空闲策略
#[derive(Debug, Clone)]
struct Config {
    /// 是否启用调暗
    dim: bool,
    /// 空闲多少秒后调暗，0 表示关闭
    dim_seconds: u64,
    /// 是否启用自动锁屏
    lock: bool,
    /// 空闲多少秒后锁屏，0 表示关闭
    lock_seconds: u64,
    /// 空闲多少秒后挂起，0 表示不自动挂起
    suspend_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dim: true,
            dim_seconds: 240,
            lock: true,
            lock_seconds: 300,
            suspend_seconds: 0,
        }
    }
}

impl Config {
    fn dim_seconds(&self) -> Option<u64> {
        (self.dim && self.dim_seconds > 0).then_some(self.dim_seconds)
    }

    fn lock_seconds(&self) -> Option<u64> {
        (self.lock && self.lock_seconds > 0).then_some(self.lock_seconds)
    }

    fn suspend_seconds(&self) -> Option<u64> {
        (self.suspend_seconds > 0).then_some(self.suspend_seconds)
    }

    /// 需要向合成器订阅的空闲超时：三项里最早的那个
    fn watch_seconds(&self) -> Option<u64> {
        [
            self.dim_seconds(),
            self.lock_seconds(),
            self.suspend_seconds(),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|seconds| seconds.max(1))
    }
}

/// 配置文件路径：用户配置优先，其次系统默认
fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        let path = PathBuf::from(dir).join("aos/idle.toml");
        if path.exists() {
            return Some(path);
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        let path = PathBuf::from(home).join(".config/aos/idle.toml");
        if path.exists() {
            return Some(path);
        }
    }
    let system = PathBuf::from("/etc/xdg/aos/idle.toml");
    system.exists().then_some(system)
}

fn load_config() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let config = parse_config(&text);
            tracing::info!(path = %path.display(), ?config, "读取空闲配置");
            config
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "读取空闲配置失败，使用默认值");
            Config::default()
        }
    }
}

/// 极简 `key = value` 配置解析：只支持本文件用到的布尔与整数，
/// 忽略空行、`#` 注释和未知键，避免为几行配置引入额外依赖。
fn parse_config(text: &str) -> Config {
    let mut config = Config::default();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            tracing::warn!(line = number + 1, "忽略无法解析的配置行");
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "dim" => match parse_bool(value) {
                Some(flag) => config.dim = flag,
                None => tracing::warn!(line = number + 1, "dim 需要 true/false"),
            },
            "lock" => match parse_bool(value) {
                Some(flag) => config.lock = flag,
                None => tracing::warn!(line = number + 1, "lock 需要 true/false"),
            },
            "dim_seconds" => match value.parse() {
                Ok(seconds) => config.dim_seconds = seconds,
                Err(_) => tracing::warn!(line = number + 1, "dim_seconds 需要整数秒"),
            },
            "lock_seconds" => match value.parse() {
                Ok(seconds) => config.lock_seconds = seconds,
                Err(_) => tracing::warn!(line = number + 1, "lock_seconds 需要整数秒"),
            },
            "suspend_seconds" => match value.parse() {
                Ok(seconds) => config.suspend_seconds = seconds,
                Err(_) => tracing::warn!(line = number + 1, "suspend_seconds 需要整数秒"),
            },
            other => tracing::debug!(key = other, "忽略未知配置项"),
        }
    }
    config
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "yes" | "1" => Some(true),
        "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

struct State {
    config: Config,
    /// 当前是否处于空闲状态
    idle: bool,
    /// 本轮空闲开始时间
    idle_since: Instant,
    /// 合成器遮罩已开启
    dimmed: bool,
    /// 会话已锁定（来自 IPC 广播）
    locked: bool,
    /// 本轮空闲已经请求过锁屏
    lock_requested: bool,
    /// 本轮空闲已经请求过挂起
    suspend_requested: bool,
    ipc: Option<IpcClient>,
    ipc_retry: Instant,
    /// 保活：对象销毁时合成器会停止发送空闲通知
    #[allow(dead_code)]
    notification: Option<ExtIdleNotificationV1>,
}

impl State {
    fn new(config: Config) -> Self {
        let now = Instant::now();
        Self {
            config,
            idle: false,
            idle_since: now,
            dimmed: false,
            locked: false,
            lock_requested: false,
            suspend_requested: false,
            ipc: None,
            ipc_retry: now,
            notification: None,
        }
    }

    /// 发一个 IPC 请求；失败就断开，下一轮重连
    fn send(&mut self, request: &Request) {
        let Some(ipc) = self.ipc.as_mut() else {
            return;
        };
        if let Err(error) = ipc.send(request) {
            tracing::warn!(%error, "发送 IPC 请求失败，稍后重连");
            self.ipc = None;
            self.ipc_retry = Instant::now() + IPC_RETRY;
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() || Instant::now() < self.ipc_retry {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                if let Err(error) = client.send(&Request::Subscribe {
                    name: "aos-idle".into(),
                }) {
                    tracing::debug!(%error, "订阅合成器状态失败");
                    self.ipc_retry = Instant::now() + IPC_RETRY;
                    return;
                }
                // 重连后把当前遮罩状态同步回去
                let _ = client.send(&Request::SetDim {
                    enabled: self.dimmed,
                });
                tracing::info!("已连接合成器 IPC");
                self.ipc = Some(client);
            }
            Err(_) => {
                self.ipc_retry = Instant::now() + IPC_RETRY;
            }
        }
    }

    fn poll_ipc(&mut self) {
        let Some(ipc) = self.ipc.as_mut() else {
            return;
        };
        for event in ipc.poll() {
            match event {
                Event::SessionLocked => {
                    self.locked = true;
                    self.lock_requested = true;
                    self.dimmed = false;
                }
                Event::SessionUnlocked => {
                    self.locked = false;
                    self.lock_requested = false;
                    // 解锁本身来自输入，空闲计时下一轮由 resumed 重置
                }
                _ => {}
            }
        }
    }

    /// 空闲开始
    fn on_idled(&mut self) {
        tracing::info!("进入空闲状态");
        self.idle = true;
        self.idle_since = Instant::now();
        self.lock_requested = false;
        self.suspend_requested = false;
    }

    /// 有输入，撤掉遮罩并重新计时
    fn on_resumed(&mut self) {
        self.idle = false;
        self.idle_since = Instant::now();
        self.suspend_requested = false;
        self.lock_requested = self.locked;
        if self.dimmed {
            self.dimmed = false;
            self.send(&Request::SetDim { enabled: false });
        }
    }

    fn step(&mut self) {
        self.ensure_ipc();
        self.poll_ipc();

        if !self.idle {
            return;
        }
        let elapsed = self.idle_since.elapsed().as_secs();

        if let Some(seconds) = self.config.dim_seconds() {
            if !self.locked && !self.dimmed && elapsed >= seconds {
                self.dimmed = true;
                self.send(&Request::SetDim { enabled: true });
            }
        }

        if let Some(seconds) = self.config.lock_seconds() {
            if !self.locked && !self.lock_requested && elapsed >= seconds {
                self.lock_requested = true;
                if self.dimmed {
                    self.dimmed = false;
                    self.send(&Request::SetDim { enabled: false });
                }
                tracing::info!("空闲到点，请求锁屏");
                self.send(&Request::Lock);
            }
        }

        if let Some(seconds) = self.config.suspend_seconds() {
            if !self.suspend_requested && elapsed >= seconds {
                self.suspend_requested = true;
                tracing::info!("空闲到点，请求挂起");
                if let Err(error) = Command::new("systemctl").arg("suspend").spawn() {
                    tracing::warn!(%error, "拉起 systemctl suspend 失败");
                }
            }
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: <WlRegistry as wayland_client::Proxy>::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlSeat,
        _event: <WlSeat as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtIdleNotifierV1,
        _event: <ExtIdleNotifierV1 as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => state.on_idled(),
            ext_idle_notification_v1::Event::Resumed => state.on_resumed(),
            _ => {}
        }
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = load_config();
    let watch = config.watch_seconds();

    let conn = Connection::connect_to_env().context("无法连接 Wayland 显示")?;
    let (globals, event_queue) = registry_queue_init::<State>(&conn)?;
    let qh = event_queue.handle();

    let notifier: ExtIdleNotifierV1 = globals
        .bind(&qh, 1..=1, ())
        .context("合成器未提供 ext-idle-notify-v1")?;

    let mut state = State::new(config);
    if let Some(seconds) = watch {
        let seat: WlSeat = globals.bind(&qh, 1..=9, ())?;
        let timeout = (seconds * 1000).min(u32::MAX as u64) as u32;
        state.notification = Some(notifier.get_idle_notification(timeout, &seat, &qh, ()));
        tracing::info!(seconds, "空闲监听起来");
    } else {
        tracing::info!("所有空闲动作已关闭，仅保持 IPC 连接");
    }
    let _ = conn.flush();

    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;
    event_loop
        .handle()
        .insert_source(
            Timer::from_duration(TICK),
            |_: Instant, _: &mut (), state: &mut State| {
                state.step();
                TimeoutAction::ToDuration(TICK)
            },
        )
        .map_err(|_| anyhow::anyhow!("注册空闲定时器失败"))?;

    loop {
        event_loop.dispatch(None, &mut state)?;
    }
}
