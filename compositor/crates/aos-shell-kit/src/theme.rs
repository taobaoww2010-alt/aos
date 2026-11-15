//! Shell 主题与布局常量
//!
//! 视觉主题（颜色、字体、尺寸）定义在 `aos-shell-kit/ui/theme.slint`，
//! 这里只放 Rust 侧也需要知道的数值，避免两处硬编码不一致。
//! 色板参照 eDEX-UI 的 tron 主题：近黑蓝底 `#05080d`、淡青前景 `#aacfd1`。

/// 顶栏高度，同时也是 layer surface 的 exclusive zone
pub const BAR_HEIGHT: i32 = 40;

/// 合成器为窗口预留的顶部区域
pub const TOP_INSET: i32 = BAR_HEIGHT;

/// 合成器背景色（RGB，与 theme.slint 的 `bg` 一致）
pub const BACKGROUND_RGB: (f32, f32, f32) = (0.0196, 0.0314, 0.0510);

/// 通知卡片宽度，与 `theme.slint` 的 `notice-width` 一致
pub const NOTICE_WIDTH: i32 = 320;

/// 通知卡片与屏幕边缘的间距
pub const NOTICE_MARGIN: i32 = 20;

/// 同时展示的最大通知数
pub const NOTICE_STACK: usize = 4;
