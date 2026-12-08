//! Shell 进程的抽象
//!
//! 每个 Shell 组件实现 [`ShellApp`]，由 [`run`](crate::run) 接管 Wayland 连接、
//! layer surface、shm 缓冲与 Slint 渲染。

use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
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
    /// 动画帧：只有声明了 `frame_interval` 的组件才会收到
    Frame,
    /// 键盘按下（只上报按下，重复输入由组件自行过滤）
    Key {
        keysym: Keysym,
        /// 可打印文本；修饰键或功能键为 `None`
        text: Option<String>,
        modifiers: Modifiers,
    },
    /// 键盘焦点变化
    KeyboardFocus(bool),
    /// 输入法组合中的预编辑文本；空串表示组合结束
    Preedit(String),
    /// 输入法上屏的最终文本
    Commit(String),
    /// 退出
    Quit,
}

/// 事件处理结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellAction {
    /// 继续运行
    Continue,
    /// 结束进程（启动器等一次性组件用）
    Exit,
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

    /// 渲染缓冲的产品缩放倍数；`None` 表示跟随输出缩放
    ///
    /// 全屏动态背景不需要逐像素锐利，按 1 倍渲染再由合成器放大，
    /// 可以把像素填充量降到 1/4。
    fn render_scale() -> Option<i32> {
        None
    }

    /// 相对锚定边的外边距（上、右、下、左），用于让出顶栏/底栏/侧栏区域
    fn margin() -> (i32, i32, i32, i32) {
        (0, 0, 0, 0)
    }

    /// 动画帧间隔；返回 `Some` 时 `run` 会按该节奏推送 `ShellEvent::Frame`
    ///
    /// 需要持续动画的组件（星图）用它驱动时间轴：软件渲染下由宿主循环
    /// 统一推进，比在 Slint 里挂 Timer 更可控，也能按需限帧省电。
    fn frame_interval() -> Option<std::time::Duration> {
        None
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    /// 是否接收指针输入
    ///
    /// 全屏透明的通知层返回 `false`，由 `run` 设置空输入区域实现点击穿透。
    fn accept_pointer() -> bool {
        true
    }

    /// 指针可交互区域（surface 局部坐标，x/y/宽/高）
    ///
    /// `None` 表示整个 surface 都可点击；通知层只让卡片所在列接收指针，
    /// 其余透明区域保持点击穿透。
    fn input_region(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }

    /// 是否接收输入法（`zwp_text_input_v3`）事件
    ///
    /// 只有真正带文本输入框的组件返回 `true`；否则 fcitx5 会为纯展示的
    /// 层表面启动组合，抢占键盘。
    fn wants_text_input() -> bool {
        false
    }

    /// 光标矩形（surface 局部坐标，x/y/宽/高），供输入法定位候选窗
    fn text_cursor(&self) -> Option<(i32, i32, i32, i32)> {
        None
    }

    /// 处理一个事件；返回 [`ShellAction::Exit`] 时进程退出
    fn on_event(&mut self, ui: &Self::Ui, event: ShellEvent) -> ShellAction;
}
