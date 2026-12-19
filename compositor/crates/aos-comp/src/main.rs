//! AOS 合成器主程序
//!
//! 后端选择：
//! - `--backend winit`：嵌套到现有 Wayland/X11 会话，socket `wayland-5`
//! - `--backend drm`：裸机 TTY，socket `wayland-1`
//! - `--backend headless`：无显示栈的 agent 内核，只起 IPC + 意志账本
//! - 不指定时看 `WAYLAND_DISPLAY`：有值走 winit，否则走 drm

mod backend;
mod clipboard;
mod cursor;
mod handlers;
mod headless;
mod input;
mod ipc_bridge;
mod ipc_bridge_headless;
mod keybindings;
mod launch;
mod locale;
mod render;
mod scale;
mod screencopy;
mod state;
mod system;
mod virtual_pointer;
mod workspace;
mod xwayland;

use aos_ipc::IpcServer;
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::wayland_server::{Display, ListeningSocket};
use smithay::wayland::idle_notify::IdleNotifierState;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::state::AosState;

/// winit 嵌套后端固定 socket 名，便于与现有桌面里的客户端手动联调
const WINIT_SOCKET: &str = "wayland-5";
/// 裸机后端固定 socket 名，systemd units 里同步写死
const DRM_SOCKET: &str = "wayland-1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BackendKind {
    Winit,
    Drm,
    /// 无显示栈：跳过 `Display::new`、`ListeningSocket`、壁纸与空闲通知
    Headless,
}

fn main() -> anyhow::Result<()> {
    init_logging();
    info!(version = env!("CARGO_PKG_VERSION"), "AOS 合成器启动");

    let kind = select_backend();
    info!(?kind, "选择后端");

    // headless 完全绕过显示路径：不创建 Display / Wayland socket，
    // 不写终端配色、不刷壁纸、不注册 idle_notifier（对照下方显示路径 :53-81）。
    if kind == BackendKind::Headless {
        let state = headless::HeadlessState::new(aos_ipc::default_socket_path())?;
        return headless::run(state);
    }

    let display: Display<AosState> = Display::new()?;
    let dh = display.handle();

    let socket_name = match kind {
        BackendKind::Winit => WINIT_SOCKET,
        BackendKind::Drm => DRM_SOCKET,
        BackendKind::Headless => {
            return Err(anyhow::anyhow!("headless 后端不应进入显示路径"))
        }
    };
    let socket = ListeningSocket::bind(socket_name)?;
    info!(socket = socket_name, "Wayland socket 就绪");

    // 之后 spawn 的子进程需要连回本合成器；只在子进程环境里设置，
    // 不能改自身环境，否则 winit 后端会改去连接自己的 socket。
    launch::set_wayland_display(socket_name);

    let ipc = IpcServer::bind(aos_ipc::default_socket_path())?;
    let mut state = AosState::new(&dh, ipc)?;

    // 主题决定终端配色；启动时写一次，之后每次切换主题都会重写
    if let Err(error) = aos_ipc::theme::apply_terminal(&state.theme, state.theme_dark) {
        warn!(%error, "写入终端配色失败");
    }
    state.reload_wallpaper();
    // 星图是主界面：启动时不拉起终端，也不常驻副驾坞；
    // 终端走启动器/快捷键按需出现，副驾用 Super+A 或胶囊唤醒。

    // 空闲通知的定时器需要一个独立靠 AOS 状态分发的 calloop 循环，
    // 两个后端都在主循环里以零超时排空它。
    let idle_loop: EventLoop<'static, AosState> = EventLoop::try_new()?;
    state.idle_notifier = Some(IdleNotifierState::new(&dh, idle_loop.handle()));

    match kind {
        BackendKind::Winit => backend::winit::run(display, state, socket, idle_loop),
        BackendKind::Drm => backend::drm::run(display, state, socket, idle_loop),
        BackendKind::Headless => unreachable!("headless 后端已在主循环前返回"),
    }
}

/// 后端优先级：`--backend` 参数 > 环境变量
fn select_backend() -> BackendKind {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let value = if arg == "--backend" {
            index += 1;
            args.get(index).map(String::as_str)
        } else {
            arg.strip_prefix("--backend=")
        };
        match value {
            Some("winit") => return BackendKind::Winit,
            Some("drm") => return BackendKind::Drm,
            Some("headless") => return BackendKind::Headless,
            Some(other) => warn!(%other, "--backend 参数无效，按环境判断"),
            None => {}
        }
        index += 1;
    }

    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        BackendKind::Winit
    } else {
        BackendKind::Drm
    }
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
