//! DECK 深空色板（`docs/design/AOS-DESIGN-SYSTEM.md` 默认深空令牌）。
//!
//! 只用规格 §5 列出的令牌：深空底 + 琥珀信号色 + 方角 / 1px 线 / 角标。

pub type Rgb = [u8; 3];

pub const BG: Rgb = [0x05, 0x08, 0x0b];
pub const PANEL: Rgb = [0x0a, 0x10, 0x15];
pub const PANEL_RAISED: Rgb = [0x10, 0x1a, 0x21];
pub const FG: Rgb = [0xd7, 0xe3, 0xe9];
pub const MUTED: Rgb = [0x6b, 0x80, 0x8d];
pub const FAINT: Rgb = [0x18, 0x22, 0x29];
pub const BORDER: Rgb = [0x20, 0x2e, 0x36];
pub const ACCENT: Rgb = [0xff, 0xa0, 0x28];
pub const ACCENT_STRONG: Rgb = [0xff, 0xc0, 0x7a];
#[allow(dead_code)]
pub const ACCENT_DIM: Rgb = [0x4a, 0x33, 0x16];
pub const GRID: Rgb = [0x0f, 0x17, 0x1d];
pub const DANGER: Rgb = [0xff, 0x4d, 0x3d];
pub const SUCCESS: Rgb = [0x3f, 0xd2, 0xc7];
pub const WARNING: Rgb = [0xff, 0xb6, 0x48];
pub const GHOST: Rgb = [0x3d, 0x4f, 0x5a];
pub const LINE_HOT: Rgb = [0x6b, 0x4a, 0x1f];

/// amber 像素判定容差：与 `#ffa028` 每通道差 ≤ 24（规格 §3 `amber_px`）
pub const AMBER_TOLERANCE: u8 = 24;

/// 与深空底任一通道差 > 4 记为「非黑」像素（bg 自身与纯黑不计）
pub const NONBLACK_DELTA: u8 = 4;

/// 状态词颜色：idle=muted / thinking=amber / ready=cyan / offline=danger
pub fn state_color(state: &str) -> Rgb {
    match state {
        "thinking" => ACCENT,
        "ready" => SUCCESS,
        "offline" => DANGER,
        _ => MUTED,
    }
}
