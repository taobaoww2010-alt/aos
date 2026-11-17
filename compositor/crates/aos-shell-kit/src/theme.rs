//! Shell 主题与布局常量
//!
//! 视觉主题（颜色、字体、尺寸）定义在 `aos-shell-kit/ui/theme.slint`，
//! 这里只放 Rust 侧也需要知道的数值，避免两处硬编码不一致。
//! 色板参照 eDEX-UI 2.2.2 tron-disrupted 截图：页面底色 `#0d1015`、前景 `#a8ced0`；
//! 浅色模式取反相的中性灰蓝，保证与深色共用同一套尺寸与字体。

/// 顶栏高度，同时也是 layer surface 的 exclusive zone
pub const BAR_HEIGHT: i32 = 40;

/// 合成器为窗口预留的顶部区域
pub const TOP_INSET: i32 = BAR_HEIGHT;

/// 深色模式合成器背景（RGB，与 theme.slint 的深色 `bg` 一致）
pub const BACKGROUND_DARK_RGB: (f32, f32, f32) = (0.0510, 0.0627, 0.0824);

/// 浅色模式合成器背景（RGB，与 theme.slint 的浅色 `bg` 一致）
pub const BACKGROUND_LIGHT_RGB: (f32, f32, f32) = (0.9333, 0.9490, 0.9569);

/// 按主题模式取合成器背景色
pub fn background_rgb(dark: bool) -> (f32, f32, f32) {
    if dark {
        BACKGROUND_DARK_RGB
    } else {
        BACKGROUND_LIGHT_RGB
    }
}

/// 通知卡片宽度，与 `theme.slint` 的 `notice-width` 一致
pub const NOTICE_WIDTH: i32 = 320;

/// 通知卡片与屏幕边缘的间距
pub const NOTICE_MARGIN: i32 = 20;

/// 通知卡片之间的间距，与 `theme.slint` 的 `notice-spacing` 一致
pub const NOTICE_SPACING: i32 = 8;

/// 同时展示的最大通知数
pub const NOTICE_STACK: usize = 4;

/// eDEX 布局左侧监控栏总宽度（SYSTEM + NETWORK 两列）
pub const HUD_SIDE_WIDTH: i32 = 340;

/// eDEX 布局底部（文件系统 + 屏幕键盘）高度
pub const HUD_BOTTOM_HEIGHT: i32 = 230;
