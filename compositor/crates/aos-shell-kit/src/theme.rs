//! Shell 主题与布局常量
//!
//! 视觉主题（颜色、字体、尺寸）定义在 `aos-shell-kit/ui/theme.slint`，
//! 这里只放 Rust 侧也需要知道的数值，避免两处硬编码不一致。
//! 色板参照三栏桌面稿：页面底色 `#1a1b26`、顶/底栏 `#14151f`、前景 `#c0caf5`；
//! 浅色模式使用 Tokyo Night Day 的灰蓝，保证与深色共用同一套尺寸与字体。

/// 布局常量：主题只改配色与字体，尺寸保持编译期一致
///
/// 顶栏高度，同时也是 layer surface 的 exclusive zone
pub const BAR_HEIGHT: i32 = 44;

/// 合成器为窗口预留的顶部区域
pub const TOP_INSET: i32 = BAR_HEIGHT;

/// 深色模式合成器背景（RGB，与 theme.slint 的深色 `bg` 一致）
pub const BACKGROUND_DARK_RGB: (f32, f32, f32) = (0.0431, 0.0549, 0.0784);

/// 浅色模式合成器背景（RGB，与 theme.slint 的浅色 `bg` 一致）
pub const BACKGROUND_LIGHT_RGB: (f32, f32, f32) = (0.9373, 0.9255, 0.8941);

/// 按主题模式取合成器背景色
pub fn background_rgb(dark: bool) -> (f32, f32, f32) {
    if dark {
        BACKGROUND_DARK_RGB
    } else {
        BACKGROUND_LIGHT_RGB
    }
}

/// 把 `#rrggbb` / `rrggbb` 转成 Slint 颜色；非法值回落到中性灰
pub fn color_from_hex(text: &str) -> slint::Color {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() == 6 {
        if let Ok(value) = u32::from_str_radix(hex, 16) {
            return slint::Color::from_rgb_u8(
                ((value >> 16) & 0xff) as u8,
                ((value >> 8) & 0xff) as u8,
                (value & 0xff) as u8,
            );
        }
    }
    slint::Color::from_rgb_u8(128, 128, 128)
}

/// 把合成器下发的活动主题写入 Slint 的 `Theme` global
///
/// 各 Shell 进程的 `Theme` 类型由各自的 `slint::include_modules!()` 生成，
/// 无法在库里接受同一个类型参数，因此用宏在调用处展开。
#[macro_export]
macro_rules! apply_theme {
    ($ui:expr, $active:expr) => {{
        let __aos_theme = $active;
        let __aos_ui = $ui.global::<Theme>();
        __aos_ui.set_dark(__aos_theme.dark);
        __aos_ui.set_theme_name(::slint::SharedString::from(__aos_theme.name.as_str()));
        __aos_ui.set_bg($crate::theme::color_from_hex(&__aos_theme.colors.bg));
        __aos_ui.set_panel($crate::theme::color_from_hex(&__aos_theme.colors.panel));
        __aos_ui.set_panel_raised($crate::theme::color_from_hex(
            &__aos_theme.colors.panel_raised,
        ));
        __aos_ui.set_fg($crate::theme::color_from_hex(&__aos_theme.colors.fg));
        __aos_ui.set_muted($crate::theme::color_from_hex(&__aos_theme.colors.muted));
        __aos_ui.set_faint($crate::theme::color_from_hex(&__aos_theme.colors.faint));
        __aos_ui.set_border($crate::theme::color_from_hex(&__aos_theme.colors.border));
        __aos_ui.set_accent($crate::theme::color_from_hex(&__aos_theme.colors.accent));
        __aos_ui.set_accent_strong($crate::theme::color_from_hex(
            &__aos_theme.colors.accent_strong,
        ));
        __aos_ui.set_accent_dim($crate::theme::color_from_hex(
            &__aos_theme.colors.accent_dim,
        ));
        __aos_ui.set_grid($crate::theme::color_from_hex(&__aos_theme.colors.grid));
        __aos_ui.set_inverse($crate::theme::color_from_hex(&__aos_theme.colors.inverse));
        __aos_ui.set_danger($crate::theme::color_from_hex(&__aos_theme.colors.danger));
        __aos_ui.set_success($crate::theme::color_from_hex(&__aos_theme.colors.success));
        __aos_ui.set_warning($crate::theme::color_from_hex(&__aos_theme.colors.warning));
        __aos_ui.set_accent_alt($crate::theme::color_from_hex(
            &__aos_theme.colors.accent_alt,
        ));
        __aos_ui.set_mono(::slint::SharedString::from(__aos_theme.mono.as_str()));
        __aos_ui.set_mono_fallback(::slint::SharedString::from(
            __aos_theme.mono_fallback.as_str(),
        ));
        __aos_ui.set_font_size(__aos_theme.font_size);
        __aos_ui.set_padding(__aos_theme.padding);
    }};
}

/// 通知卡片宽度，与 `theme.slint` 的 `notice-width` 一致
pub const NOTICE_WIDTH: i32 = 320;

/// 通知卡片与屏幕边缘的间距
pub const NOTICE_MARGIN: i32 = 20;

/// 通知卡片之间的间距，与 `theme.slint` 的 `notice-spacing` 一致
pub const NOTICE_SPACING: i32 = 8;

/// 同时展示的最大通知数
pub const NOTICE_STACK: usize = 4;

/// 全宽底栏高度（版本 / 模式 / 时间）
pub const HUD_STATUS_HEIGHT: i32 = 38;

/// 左侧观测栏宽度：21vw，260–380px（观测台布局稿的 --rail-w）
pub fn observer_width() -> i32 {
    let (width, _) = crate::run::screen_size();
    ((width as f32 * 0.21).round() as i32).clamp(260, 380)
}

/// 观测栏收起后的窄条宽度（DECK 左窄轨，66 物理像素）
pub const OBSERVER_STRIP_WIDTH: i32 = 33;

/// 观测栏悬浮时距舞台左边缘的留白
pub const OBSERVER_FLOAT_GAP: i32 = 12;

/// 副驾浮层宽度：30vw，360–520px（--copilot-w，DECK 768 物理像素）
pub fn copilot_width() -> i32 {
    let (width, _) = crate::run::screen_size();
    ((width as f32 * 0.30).round() as i32).clamp(360, 520)
}

/// AI 呈现位宽度：屏宽的一半（随分辨率，不写死像素）
pub fn present_width() -> i32 {
    let (width, _) = crate::run::screen_size();
    (width / 2).max(360)
}

/// 副驾坞高度：顶栏与底栏之间铺满，保留呼吸间距
pub fn copilot_height() -> i32 {
    let (_, height) = crate::run::screen_size();
    (height - BAR_HEIGHT - HUD_STATUS_HEIGHT - float_gap() * 2).max(420)
}

/// 文件抽屉高度：34vh，240–380px（按需唤起的浮层）
pub fn files_height() -> i32 {
    let (_, height) = crate::run::screen_size();
    ((height as f32 * 0.34).round() as i32).clamp(240, 380)
}

/// 底部输入栏高度：整条底栏，56–64px
pub fn capsule_height() -> i32 {
    let (_, height) = crate::run::screen_size();
    ((height as f32 * 0.073).round() as i32).clamp(56, 64)
}

/// 输入栏内边距
pub const CAPSULE_PAD: i32 = 10;

/// 输入栏内元素间距
pub const CAPSULE_GAP: i32 = 10;

/// 底栏首尾圆形按钮直径
pub const CAPSULE_ACTION: i32 = 32;

/// 模型标签固定宽度：写死宽度，输入区才不会随文本长度左右跳动
pub const CAPSULE_CHIP: i32 = 128;

/// 文本输入框宽度：底栏铺满整屏，扣掉两侧按钮与模型标签
pub fn capsule_input_width() -> i32 {
    let (width, _) = crate::run::screen_size();
    (width - CAPSULE_PAD * 2 - CAPSULE_ACTION * 3 - CAPSULE_CHIP - CAPSULE_GAP * 4).max(120)
}

/// 舞台标签行高度（DECK 56 物理像素）
pub const STAGE_TABS_HEIGHT: i32 = 28;

/// 舞台文件架高度：与输入胶囊同一行
pub const STAGE_SHELF_HEIGHT: i32 = 26;

/// 文件架高度：DECK 52 物理像素的拖放条
pub fn shelf_height() -> i32 {
    STAGE_SHELF_HEIGHT
}

/// 文件架底部间距：与胶囊同一条基线
pub fn shelf_bottom() -> i32 {
    HUD_STATUS_HEIGHT + float_gap()
}

/// 观测台浮层与屏幕边缘的呼吸间距：2vh，16–28px
pub fn float_gap() -> i32 {
    let (_, height) = crate::run::screen_size();
    ((height as f32 * 0.02).round() as i32).clamp(16, 28)
}
