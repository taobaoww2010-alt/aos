//! AOS HUD：eDEX-UI 风格的三块监控区域
//!
//! 用法：`aos-hud --region left|right|bottom`。三个区域是独立的 layer surface，
//! 通过 `exclusive_zone` 让合成器把工作区窗口限制在中间：
//! 左栏 SYSTEM、右栏 NETWORK、底栏 FILESYSTEM + 屏幕键盘。
//! 数据全部来自 `/proc` 与 `/sys`，按键经 IPC 注入焦点窗口。

slint::include_modules!();

mod disk;
mod keyboard;
mod network;
mod processes;
mod sysinfo;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::theme::{HUD_BOTTOM_HEIGHT, HUD_SIDE_WIDTH};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use network::NetSample;
use processes::ProcRow;
use sysinfo::SystemSample;

/// 监控数据刷新间隔
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
/// 磁盘用量刷新间隔（statvfs 变化慢）
const DISK_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Left,
    Right,
    Bottom,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let region = parse_region();
    tracing::info!(?region, "AOS HUD 启动");
    match region {
        Region::Left => aos_shell_kit::run(LeftApp::new()),
        Region::Right => aos_shell_kit::run(RightApp::new()),
        Region::Bottom => aos_shell_kit::run(BottomApp::new()),
    }
}

fn parse_region() -> Region {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let value = if arg == "--region" {
            index += 1;
            args.get(index).map(String::as_str)
        } else {
            arg.strip_prefix("--region=")
        };
        match value {
            Some("left") => return Region::Left,
            Some("right") => return Region::Right,
            Some("bottom") => return Region::Bottom,
            Some(other) => tracing::warn!(%other, "未知 HUD 区域，按左栏处理"),
            None => {}
        }
        index += 1;
    }
    Region::Left
}

/// 简单的 IPC 连接：订阅一次，之后每轮拉取事件
struct IpcLink {
    name: &'static str,
    client: Option<IpcClient>,
}

impl IpcLink {
    fn new(name: &'static str) -> Self {
        Self { name, client: None }
    }

    fn ensure(&mut self) {
        if self.client.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: self.name.into(),
                });
                self.client = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn events(&mut self) -> Vec<Event> {
        self.client
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default()
    }
}

/// 左栏：SYSTEM
struct LeftApp {
    sys: sysinfo::Sampler,
    procs: processes::Sampler,
    ipc: IpcLink,
    last_sample: Option<Instant>,
    last_clock: String,
}

impl LeftApp {
    fn new() -> Self {
        Self {
            sys: sysinfo::Sampler::new(),
            procs: processes::Sampler::new(),
            ipc: IpcLink::new("aos-hud-left"),
            last_sample: None,
            last_clock: String::new(),
        }
    }
}

impl ShellApp for LeftApp {
    type Ui = HudLeft;

    fn build_ui() -> HudLeft {
        HudLeft::new().expect("创建左栏 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-hud-left"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::LEFT | Anchor::BOTTOM
    }

    fn exclusive_zone() -> i32 {
        HUD_SIDE_WIDTH
    }

    fn size() -> (u32, u32) {
        (HUD_SIDE_WIDTH as u32, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudLeft, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ipc.ensure();
            for event in self.ipc.events() {
                if let Event::ThemeChanged { dark } = event {
                    ui.global::<Theme>().set_dark(dark);
                }
            }

            let now = chrono::Local::now();
            let clock = now.format("%H:%M:%S").to_string();
            if clock != self.last_clock {
                self.last_clock = clock.clone();
                ui.set_clock(clock.as_str().into());
                ui.set_date(now.format("%Y-%m-%d  %a").to_string().as_str().into());
            }

            let due = self
                .last_sample
                .map(|at| at.elapsed() >= SAMPLE_INTERVAL)
                .unwrap_or(true);
            if due {
                self.last_sample = Some(Instant::now());
                let sample = self.sys.sample();
                let rows = self.procs.sample();
                apply_left(ui, &sample, &rows);
            }
        }
        ShellAction::Continue
    }
}

/// 右栏：NETWORK
struct RightApp {
    net: network::Sampler,
    ipc: IpcLink,
    last_sample: Option<Instant>,
}

impl RightApp {
    fn new() -> Self {
        Self {
            net: network::Sampler::new(),
            ipc: IpcLink::new("aos-hud-right"),
            last_sample: None,
        }
    }
}

impl ShellApp for RightApp {
    type Ui = HudRight;

    fn build_ui() -> HudRight {
        HudRight::new().expect("创建右栏 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-hud-right"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::RIGHT | Anchor::BOTTOM
    }

    fn exclusive_zone() -> i32 {
        HUD_SIDE_WIDTH
    }

    fn size() -> (u32, u32) {
        (HUD_SIDE_WIDTH as u32, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudRight, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ipc.ensure();
            for event in self.ipc.events() {
                if let Event::ThemeChanged { dark } = event {
                    ui.global::<Theme>().set_dark(dark);
                }
            }

            let due = self
                .last_sample
                .map(|at| at.elapsed() >= SAMPLE_INTERVAL)
                .unwrap_or(true);
            if due {
                self.last_sample = Some(Instant::now());
                let sample = self.net.sample();
                apply_right(ui, &sample);
            }
        }
        ShellAction::Continue
    }
}

/// 底栏：FILESYSTEM + 屏幕键盘
type SharedIpc = Rc<RefCell<Option<IpcClient>>>;

struct BottomApp {
    ipc: SharedIpc,
    initialized: bool,
    last_sample: Option<Instant>,
}

impl BottomApp {
    fn new() -> Self {
        Self {
            ipc: Rc::new(RefCell::new(None)),
            initialized: false,
            last_sample: None,
        }
    }

    fn ensure(&self) {
        if self.ipc.borrow().is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-hud-bottom".into(),
                });
                *self.ipc.borrow_mut() = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn events(&self) -> Vec<Event> {
        self.ipc
            .borrow_mut()
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default()
    }

    fn wire(&self, ui: &HudBottom) {
        let keys = keyboard::rows();
        ui.set_row_numbers(keys_model(&keys.numbers));
        ui.set_row_upper(keys_model(&keys.upper));
        ui.set_row_home(keys_model(&keys.home));
        ui.set_row_lower(keys_model(&keys.lower));
        ui.set_row_space(keys_model(&keys.space));

        let ipc = self.ipc.clone();
        ui.on_key_pressed(move |code| {
            let code = code.to_string();
            let request = if code.chars().count() == 1 {
                Request::TypeText { text: code }
            } else {
                Request::PressKey { key: code }
            };
            if let Some(client) = ipc.borrow_mut().as_mut() {
                if let Err(error) = client.send(&request) {
                    tracing::warn!(%error, "屏幕键盘发送失败");
                }
            }
        });
    }
}

impl ShellApp for BottomApp {
    type Ui = HudBottom;

    fn build_ui() -> HudBottom {
        HudBottom::new().expect("创建底栏 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-hud-bottom"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        HUD_BOTTOM_HEIGHT
    }

    fn size() -> (u32, u32) {
        (0, HUD_BOTTOM_HEIGHT as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudBottom, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ensure();
            if !self.initialized {
                self.initialized = true;
                self.wire(ui);
            }
            for event in self.events() {
                if let Event::ThemeChanged { dark } = event {
                    ui.global::<Theme>().set_dark(dark);
                }
            }

            let due = self
                .last_sample
                .map(|at| at.elapsed() >= DISK_INTERVAL)
                .unwrap_or(true);
            if due {
                self.last_sample = Some(Instant::now());
                apply_disks(ui);
            }
        }
        ShellAction::Continue
    }
}

fn keys_model(defs: &[keyboard::KeyDef]) -> ModelRc<Key> {
    let items: Vec<Key> = defs
        .iter()
        .map(|key| Key {
            label: key.label.into(),
            shifted: key.shifted.into(),
            code: key.code.into(),
            wide: key.wide,
            letter: key.letter,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn apply_left(ui: &HudLeft, sample: &SystemSample, rows: &[ProcRow]) {
    ui.set_hostname(sample.hostname.as_str().into());
    ui.set_os_name(sample.os_name.as_str().into());
    ui.set_kernel(sample.kernel.as_str().into());
    ui.set_uptime(sample.uptime.as_str().into());
    ui.set_load(sample.load.as_str().into());
    ui.set_battery(sample.battery.as_str().into());
    ui.set_cpu_model(sample.cpu_model.as_str().into());
    ui.set_cpu_freq(if sample.cpu_freq_mhz > 0 {
        format!("{} MHz", sample.cpu_freq_mhz).as_str().into()
    } else {
        "--".into()
    });
    ui.set_core_count(sample.core_count as i32);
    ui.set_cpu_usage(sample.cpu_usage);

    let cores: Vec<CoreRow> = sample
        .cores
        .iter()
        .take(8)
        .enumerate()
        .map(|(index, usage)| CoreRow {
            index: index as i32,
            usage: *usage,
        })
        .collect();
    ui.set_cores(ModelRc::new(VecModel::from(cores)));

    ui.set_mem_usage(ratio(sample.mem_used_kb, sample.mem_total_kb));
    ui.set_mem_detail(
        format!(
            "{} / {}",
            sysinfo::format_kb(sample.mem_used_kb),
            sysinfo::format_kb(sample.mem_total_kb)
        )
        .as_str()
        .into(),
    );
    if sample.swap_total_kb == 0 {
        ui.set_swap_usage(0.0);
        ui.set_swap_detail("OFF".into());
    } else {
        ui.set_swap_usage(ratio(sample.swap_used_kb, sample.swap_total_kb));
        ui.set_swap_detail(
            format!(
                "{} / {}",
                sysinfo::format_kb(sample.swap_used_kb),
                sysinfo::format_kb(sample.swap_total_kb)
            )
            .as_str()
            .into(),
        );
    }

    let processes: Vec<ProcessRow> = rows
        .iter()
        .take(7)
        .map(|row| ProcessRow {
            pid: row.pid as i32,
            name: row.name.as_str().into(),
            cpu: format!("{:.1}", row.cpu).as_str().into(),
            mem: sysinfo::format_kb(row.mem_kb).as_str().into(),
        })
        .collect();
    ui.set_processes(ModelRc::new(VecModel::from(processes)));
}

fn apply_right(ui: &HudRight, sample: &NetSample) {
    let interfaces: Vec<NetRow> = sample
        .interfaces
        .iter()
        .map(|row| NetRow {
            name: row.name.as_str().into(),
            addr: row.addr.as_str().into(),
            rx: network::format_rate(row.rx).as_str().into(),
            tx: network::format_rate(row.tx).as_str().into(),
        })
        .collect();
    ui.set_interfaces(ModelRc::new(VecModel::from(interfaces)));
    ui.set_rx_total(network::format_rate(sample.rx_total).as_str().into());
    ui.set_tx_total(network::format_rate(sample.tx_total).as_str().into());
    ui.set_rx_history(ModelRc::new(VecModel::from(sample.rx_history.clone())));
    ui.set_tx_history(ModelRc::new(VecModel::from(sample.tx_history.clone())));

    let connections: Vec<ConnRow> = sample
        .connections
        .iter()
        .map(|row| ConnRow {
            local: row.local.as_str().into(),
            remote: row.remote.as_str().into(),
            state: row.state.as_str().into(),
        })
        .collect();
    ui.set_connections(ModelRc::new(VecModel::from(connections)));
    ui.set_connection_count(sample.active as i32);
}

fn apply_disks(ui: &HudBottom) {
    let rows = disk::sample();
    let items: Vec<DiskRow> = rows
        .iter()
        .map(|row| DiskRow {
            mount: row.mount.as_str().into(),
            detail: row.detail.as_str().into(),
            used: row.used,
        })
        .collect();
    ui.set_disks(ModelRc::new(VecModel::from(items)));
}

fn ratio(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) as f32
    }
}
