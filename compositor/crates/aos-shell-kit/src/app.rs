//! Shell 进程的抽象
//!
//! 每个 Shell 组件实现 [`ShellApp`]，由 [`run`](crate::run) 接管 Wayland 连接、
//! layer surface、shm 缓冲与 Slint 渲染。

use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// Wayland 层
pub use smithay_client_toolkit::shell::wlr_layer::Layer as ShellLayer;

/// 发给 Shell 的事件
#[derive(Debug, Clone)]
pub enum ShellEvent {
    /// compositor 下发了新的尺寸
    Configure { width: u32, height: u32 },
    /// 来自合成器的语义事件
    Ipc(aos_ipc::Event),
    /// 周期心跳（约 500ms），用于时钟与 IPC 轮询
    Tick,
    /// 退出
    Quit,
}

/// 一个 Shell 组件
pub trait ShellApp {
    /// Slint 生成的组件类型
    type Ui: slint::ComponentHandle;

    fn build_ui() -> Self::Ui;

    /// layer-shell namespace，便于合成器识别
    fn namespace() -> &'static str;

    fn layer() -> Layer;

    fn anchor() -> Anchor;

    /// 独占区域；顶栏返回自身高度，overlay 返回 -1（忽略）
    fn exclusive_zone() -> i32;

    /// 初始尺寸，宽或高为 0 表示由 compositor 补全
    fn size() -> (u32, u32);

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &Self::Ui, event: ShellEvent);
}
