//! DECK 色板（`docs/design/AOS-DESIGN-SYSTEM.md` 默认令牌）。
//!
//! v5「天空之梦」中国传统色搭配：UI 中性令牌由暖石墨灰转蓝紫灰，取色自
//! 大自然的配色·天空之梦（晨雾蓝 / 飞燕草蓝 / 藤紫色 / 兰花粉 / 铃铛花蓝 / 绀桔梗）；
//! 星环虹彩彩点亦改用该六色（见 `v3.rs::IRID_PRISM`）。
//! `BG` 仍保持暖中性深石墨灰：底色不回退到黑，且避免冷底与暖灰白海岸线
//! 混合产生偏蓝像素（沿用 v4「地图不要蓝色」的裁定）。面板层级相对 BG 的
//! 明暗关系保持不变（PANEL 仍略亮于 BG，字幕带暗幕语义不变）；信号色
//! ACCENT / SUCCESS / DANGER / WARNING 属契约层，逐字节冻结不动。
//! 只用规格 §5 列出的令牌：深石墨底 + 琥珀信号色 + 方角 / 1px 线 / 角标。

pub type Rgb = [u8; 3];

pub const BG: Rgb = [0x2a, 0x28, 0x26];
pub const PANEL: Rgb = [0x36, 0x34, 0x42];
pub const PANEL_RAISED: Rgb = [0x44, 0x42, 0x54];
pub const FG: Rgb = [0xe2, 0xe7, 0xf6]; // 晨雾蓝提亮作近白正文
pub const MUTED: Rgb = [0xa4, 0x9b, 0xca]; // 藤紫色
pub const FAINT: Rgb = [0x4a, 0x48, 0x5c];
pub const BORDER: Rgb = [0x5c, 0x58, 0x7c]; // 铃铛花蓝压暗
pub const ACCENT: Rgb = [0xff, 0xa0, 0x28];
pub const ACCENT_STRONG: Rgb = [0xff, 0xc0, 0x7a];
#[allow(dead_code)]
pub const ACCENT_DIM: Rgb = [0x4a, 0x33, 0x16];
pub const GRID: Rgb = [0x3a, 0x38, 0x4c];
pub const DANGER: Rgb = [0xff, 0x4d, 0x3d];
pub const SUCCESS: Rgb = [0x3f, 0xd2, 0xc7];
pub const WARNING: Rgb = [0xff, 0xb6, 0x48];
pub const GHOST: Rgb = [0x76, 0x70, 0x94];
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
