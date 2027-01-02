//! DECK 色板（`docs/design/AOS-DESIGN-SYSTEM.md` 默认令牌）。
//!
//! v3「虹彩夜航」改版：底色由深空黑提亮为深石墨灰，面板层级相对 BG 的明暗关系
//! 保持不变（PANEL 仍略亮于 BG，字幕带暗幕语义不变）；信号色 ACCENT / SUCCESS /
//! DANGER / WARNING 属契约层，逐字节冻结不动。
//! 只用规格 §5 列出的令牌：深石墨底 + 琥珀信号色 + 方角 / 1px 线 / 角标。

pub type Rgb = [u8; 3];

pub const BG: Rgb = [0x2a, 0x28, 0x26];
pub const PANEL: Rgb = [0x38, 0x35, 0x32];
pub const PANEL_RAISED: Rgb = [0x44, 0x41, 0x3e];
pub const FG: Rgb = [0xf0, 0xee, 0xea];
pub const MUTED: Rgb = [0x96, 0x90, 0x8a];
pub const FAINT: Rgb = [0x4c, 0x48, 0x44];
pub const BORDER: Rgb = [0x58, 0x54, 0x50];
pub const ACCENT: Rgb = [0xff, 0xa0, 0x28];
pub const ACCENT_STRONG: Rgb = [0xff, 0xc0, 0x7a];
#[allow(dead_code)]
pub const ACCENT_DIM: Rgb = [0x4a, 0x33, 0x16];
pub const GRID: Rgb = [0x36, 0x34, 0x30];
pub const DANGER: Rgb = [0xff, 0x4d, 0x3d];
pub const SUCCESS: Rgb = [0x3f, 0xd2, 0xc7];
pub const WARNING: Rgb = [0xff, 0xb6, 0x48];
pub const GHOST: Rgb = [0x6e, 0x6a, 0x64];
pub const LINE_HOT: Rgb = [0x6b, 0x4a, 0x1f];

/// amber 像素判定容差：与 `#ffa028` 每通道差 ≤ 24（规格 §3 `amber_px`）
pub const AMBER_TOLERANCE: u8 = 24;

/// 与底色任一通道差 > 4 记为「非黑」像素（bg 自身与纯黑不计）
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
