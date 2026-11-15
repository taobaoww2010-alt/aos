//! Shell 主题与布局常量
//!
//! 颜色在 `.slint` 文件里以全局单例 `Theme` 定义，这里只放 Rust 侧也需要知道的
//! 布局数值，避免两处硬编码不一致。

/// 顶栏高度，同时也是 layer surface 的 exclusive zone
pub const BAR_HEIGHT: i32 = 40;

/// 合成器为窗口预留的顶部区域
pub const TOP_INSET: i32 = BAR_HEIGHT;

/// 合成器背景色（RGB，深色）
pub const BACKGROUND_RGB: (f32, f32, f32) = (0.055, 0.063, 0.075);
