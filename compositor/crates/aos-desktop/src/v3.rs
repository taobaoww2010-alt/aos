//! 「夜航知识星环 v3」重设计视觉层（对应 `aos-desktop-redesign.html` 原型）。
//!
//! 设计稿：/Users/amyyu12/Documents/aos/aos-desktop-redesign.html
//! （AOS 2.1.0 · 夜航知识星环，2560×1600 全屏重设计原型 v3）
//!
//! v5 配色：按用户指定「大自然的配色 · 天空之梦」中国传统色（晨雾蓝 / 飞燕草蓝 /
//! 藤紫色 / 兰花粉 / 铃铛花蓝 / 绀桔梗）重搭虹彩与 UI 令牌，见 [`IRID_PRISM`]；
//! 底色与暖灰白地图沿用 v4 裁定不变（不回退到黑、不引入偏蓝）。
//!
//! 本模块只负责**装饰层视觉**，不承载任何运行时状态数据、事件计数、消息来源或交互：
//! - `draw_atlas`  静态层：经纬网 + Natural Earth 1:110m 真实陆地边界点阵（复用
//!   [`world::coast_cells`]，暖灰白三档）+ 240 点离散虹彩星尘 Bézier 弧。
//! - `draw_nebula` 动态层：离散莫比斯粒子星云（无带线、无连续轮廓），粒子数由
//!   `mobius::node_count` 的**存量规模**派生，而非运行时计数。
//! - `draw_ingest` 取流层：5 个 Region 预置接入点锚点 + 离散散点沿二次 Bézier 汇入星环，
//!   纯装饰相位，不写时间戳、不计数、不增节点。
//!
//! 确定性契约：全部随机性来自编译期常量与 [`hash_u32`]/LCG 相位，动态只依赖
//! `anim_t`（--dump 的 --t）与 `yaw`（--rot）；**无 SystemTime / rand / thread_rng**，
//! 固定 `--rot` / `--t` 时顶栏以下逐字节可复现。
//!
//! 尺度：原型坐标基于 2560×1600，运行时按 `sx = w/2560`、`sy = h/1600` 铺满画布
//! （等距圆柱投影本就允许纵横拉伸），环几何用 `s = min(sx, sy)` 等比缩放。

use crate::canvas::Canvas;
use crate::theme::{self, Rgb};
use crate::{mobius, world};

const TAU: f32 = std::f32::consts::TAU;

/// 原型几何基线 K（`K=12 → R=468.8 / W=148 / N=1064 @2560×1600`）。
/// 这是**编译期构型常量**，不是上屏数据、不是运行时计数；颗粒数在此基线上叠加
/// `mobius::node_count` 的存量规模，保持「稳态隐喻 + 存量规模」语义。
const BASE_K: usize = 12;

/// 「天空之梦」中国传统色搭配（用户指定配色图：大自然的配色·天空之梦）。
///
/// 六色原值（图内 RGB）：
///   晨雾蓝 211 220 240 / 飞燕草蓝 223 212 232 / 藤紫色 164 155 202 /
///   兰花粉 214 161 199 / 铃铛花蓝 134 127 186 / 绀桔梗 77 91 160。
/// v5 起以「近白为绝对主体 + 稀疏传统色彩点」构成珠光质感，取代 v4 的高饱和霓虹虹彩；
/// 彩点均远离 `theme::ACCENT` 的 ±24 容差，不污染 amber_px 口径。
/// 主体白取晨雾蓝提亮，柔白取飞燕草蓝，8 色盘 = 六传统色 + 两处相邻过渡。
const IRID_WHITE: Rgb = [224, 230, 247];
const IRID_SOFT: Rgb = [223, 212, 232]; // 飞燕草蓝
const IRID_PRISM: [Rgb; 8] = [
    [211, 220, 240], // 晨雾蓝
    [223, 212, 232], // 飞燕草蓝
    [164, 155, 202], // 藤紫色
    [214, 161, 199], // 兰花粉
    [134, 127, 186], // 铃铛花蓝
    [77, 91, 160],   // 绀桔梗
    [217, 216, 236], // 晨雾蓝 → 飞燕草蓝 过渡
    [174, 144, 192], // 兰花粉 → 铃铛花蓝 过渡
];

/// 暗底可见度提亮系数：六传统色原值偏中低明度，直接铺在深石墨底上会融进背景。
/// 按固定系数向白插值，**色相与通道比例不变**（只做明度归一），不引入任何外部熵；
/// 原值仍完整保留在 [`IRID_PRISM`] 中可审计。
const PRISM_LIFT: f32 = 0.34;

#[inline]
fn lift_prism(c: Rgb) -> Rgb {
    let f = |v: u8| (v as f32 + (255.0 - v as f32) * PRISM_LIFT).round().clamp(0.0, 255.0) as u8;
    [f(c[0]), f(c[1]), f(c[2])]
}

/// 虹彩着色：`h ∈ [0,1)` 决定白 / 柔白 / 彩点，`seed` 决定彩点色相（不引入外部熵）。
#[inline]
fn iridescent(h: f32, seed: u32) -> Rgb {
    if h < 0.32 {
        let idx = (hash01(seed) * IRID_PRISM.len() as f32) as usize;
        lift_prism(IRID_PRISM[idx.min(IRID_PRISM.len() - 1)])
    } else if h < 0.44 {
        IRID_SOFT
    } else {
        IRID_WHITE
    }
}

/// 彩点在白主体之外的稀疏占比（用于 alpha 提亮，视觉上「白里透彩」）。
#[inline]
fn is_prism(h: f32) -> bool {
    h < 0.32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 「天空之梦」配色图给定的六个原值，逐字节冻结（RGB 顺序与图中一致）。
    const SKY_DREAM_ORIGINALS: [Rgb; 6] = [
        [211, 220, 240], // 晨雾蓝
        [223, 212, 232], // 飞燕草蓝
        [164, 155, 202], // 藤紫色
        [214, 161, 199], // 兰花粉
        [134, 127, 186], // 铃铛花蓝
        [77, 91, 160],   // 绀桔梗
    ];

    #[test]
    fn sky_dream_palette_is_frozen_and_lift_keeps_hue_without_amber() {
        for (i, &o) in SKY_DREAM_ORIGINALS.iter().enumerate() {
            assert_eq!(IRID_PRISM[i], o, "第 {} 色应为天空之梦原值", i + 1);
            let l = lift_prism(o);
            // 向白提亮：只增不减、不溢出
            for ch in 0..3 {
                assert!(l[ch] >= o[ch], "提亮不应压暗任何通道: {o:?} -> {l:?}");
            }
            // 色相（最大通道序号）不变
            let argmax = |c: Rgb| (0..3).max_by_key(|&k| c[k]).unwrap();
            assert_eq!(argmax(l), argmax(o), "提亮不得改变色相: {o:?} -> {l:?}");
            // 远离 ACCENT ±24，不污染 amber_px
            let near = l
                .iter()
                .zip(theme::ACCENT.iter())
                .all(|(&a, &b)| (a as i32 - b as i32).abs() <= theme::AMBER_TOLERANCE as i32);
            assert!(!near, "传统色彩点不得落入 amber 容差: {l:?}");
        }
    }
}

/// 与 world.rs / streams.rs 同款确定性 hash。
#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn hash01(seed: u32) -> f32 {
    (hash_u32(seed) & 0x00ff_ffff) as f32 / 0x0100_0000 as f32
}

/// 原型星尘弧的 LCG（1664525 / 1013904223，种子 20270103），仅用于静态层点阵。
#[inline]
fn lcg(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *state as f32 / 4_294_967_296.0
}

#[inline]
fn in_avoid(avoid: Option<(i32, i32, i32, i32)>, x: i32, y: i32) -> bool {
    match avoid {
        Some((ax, ay, aw, ah)) => x >= ax && x < ax + aw && y >= ay && y < ay + ah,
        None => false,
    }
}

/// 装饰层 alpha 混合：绝不产生恰好等于 `theme::PANEL` / `theme::BORDER` 的像素。
///
/// 抽屉未展开时整屏不应出现「面板实底」色或「抽屉边框」色（单测以此判定抽屉确实没画）。
/// 低 alpha 混合偶然可能撞上该色值，单像素微扰 1 级即可消除偶合，
/// 且不改变视觉、不引入任何状态数据。
#[inline]
fn blend_v3(c: &mut Canvas, x: i32, y: i32, col: Rgb, a: u8) {
    if !c.in_bounds(x, y) {
        return;
    }
    c.blend(x, y, col, a);
    let i = (y as usize * c.w + x as usize) * 3;
    let p = [c.px[i], c.px[i + 1], c.px[i + 2]];
    if p == theme::PANEL {
        c.px[i] = theme::PANEL[0].saturating_add(1);
    } else if p == theme::BORDER {
        c.px[i] = theme::BORDER[0].saturating_add(1);
    }
}

/// 低 alpha 方形点（原型 `globalAlpha` 画 2×2 / 3×3 小方块）。
#[inline]
fn dot(c: &mut Canvas, avoid: Option<(i32, i32, i32, i32)>, x: i32, y: i32, sz: i32, col: Rgb, a: u8) {
    for dy in 0..sz {
        for dx in 0..sz {
            let (px, py) = (x + dx, y + dy);
            if !in_avoid(avoid, px, py) {
                blend_v3(c, px, py, col, a);
            }
        }
    }
}

/// 原型星尘弧的两段二次 Bézier（2560×1600 设计坐标）。
fn stardust_bez(t: f32) -> (f32, f32) {
    if t < 0.5 {
        let u = t * 2.0;
        let (a, b, c) = (1.0 - u, u, 1.0 - u);
        (
            a * a * 160.0 + 2.0 * a * b * 740.0 + b * b * 1360.0,
            c * c * 620.0 + 2.0 * c * u * 260.0 + u * u * 300.0,
        )
    } else {
        let v = (t - 0.5) * 2.0;
        let a = 1.0 - v;
        (
            a * a * 1360.0 + 2.0 * a * v * 1920.0 + v * v * 1980.0,
            a * a * 300.0 + 2.0 * a * v * 340.0 + v * v * 470.0,
        )
    }
}

/// 静态层：真实陆地边界点阵 + 经纬网 + 离散虹彩星尘弧。
///
/// - 底图直接复用 [`world::draw_background`]：Natural Earth 1:110m land 海岸格点阵，
///   暖灰白 R>G>B、0 amber、无国界无地名，随 `anim_t` 空间相干呼吸并遵守 `avoid` 挖空。
///   与原型 MAP 同源（原型亦为 Natural Earth 110m 真实陆地边界点阵），故不另造数据。
/// - 经纬网：经度 -180..180 / 30°、纬度 -60..90 / 30°；0° 线用 BORDER、其余用 GRID。
/// - 星尘弧：240 点 LCG 确定性散点，止于设计坐标 x=1960；虹彩白，无连续线。
pub fn draw_atlas(c: &mut Canvas, anim_t: f64, avoid: Option<(i32, i32, i32, i32)>) {
    let w = c.w as f32;
    let h = c.h as f32;
    if w < 16.0 || h < 16.0 {
        return;
    }
    let sx = w / 2560.0;
    let sy = h / 1600.0;
    let s = sx.min(sy);

    // ===== 0) 真实陆地边界点阵（复用既有夜光海岸线，0 amber） =====
    world::draw_background(c, anim_t, avoid);

    // ===== 1) 经纬网（静态、低 alpha） =====
    for lon in (-180..=180).step_by(30) {
        let x = ((lon + 180) as f32 / 360.0 * w).round() as i32;
        let (col, a) = if lon == 0 {
            (theme::BORDER, 140u8)
        } else {
            (theme::GRID, 107u8)
        };
        for y in 0..c.h as i32 {
            if !in_avoid(avoid, x, y) {
                blend_v3(c, x, y, col, a);
            }
        }
    }
    for lat in (-60..=90).step_by(30) {
        let y = ((84 - lat) as f32 / 142.0 * h).round() as i32;
        let (col, a) = if lat == 0 {
            (theme::BORDER, 140u8)
        } else {
            (theme::GRID, 107u8)
        };
        for x in 0..c.w as i32 {
            if !in_avoid(avoid, x, y) {
                blend_v3(c, x, y, col, a);
            }
        }
    }

    // ===== 2) 离散虹彩星尘弧（无连续线，止于 x=1960 设计坐标） =====
    let mut sd = 20_270_103u32;
    for _ in 0..240 {
        let tt = lcg(&mut sd) * 0.96;
        let p = stardust_bez(tt);
        let jx = (lcg(&mut sd) - 0.5) * 28.0;
        let jy = (lcg(&mut sd) - 0.5) * 20.0;
        if p.0 > 1960.0 {
            continue;
        }
        let x = ((p.0 + jx) * sx).round() as i32;
        let y = ((p.1 + jy) * sy).round() as i32;
        let a = (255.0
            * (0.20 + 0.58 * (0.5 + 0.5 * (tt * std::f32::consts::PI).sin()) * lcg(&mut sd)))
            .round()
            .clamp(0.0, 255.0) as u8;
        let sz = if lcg(&mut sd) < 0.35 { 3 } else { 2 };
        let sz = ((sz as f32 * s).round().max(1.0)) as i32;
        let col = iridescent(hash01(sd ^ 0x51ed_2701), sd);
        dot(c, avoid, x, y, sz, col, a);
    }
}

/// 莫比斯投影（原型 `project`）：返回 (画面 x, 画面 y, 深度 z)。
#[inline]
fn project_nebula(u: f32, v: f32, drift: f32, cx: f32, cy: f32, r: f32, yaw: f32) -> (f32, f32, f32) {
    let tilt = 0.52f32;
    let (ct, st) = (tilt.cos(), tilt.sin());
    let (cyaw, syaw) = (yaw.cos(), yaw.sin());
    let rr = r + drift;
    let x = (rr + v * (u / 2.0).cos()) * u.cos();
    let y = (rr + v * (u / 2.0).cos()) * u.sin();
    let z = v * (u / 2.0).sin();
    let y1 = y * ct - z * st;
    let z1 = y * st + z * ct;
    (cx + x * cyaw - y1 * syaw, cy + x * syaw + y1 * cyaw, z1)
}

/// 动态层：离散莫比斯粒子星云（无带线、无连续轮廓）。
///
/// 粒子数 `N = 440 + 52 * K`，`K` 为 `mobius::node_count` 的**存量规模**（≤64），
/// 不是运行时计数；`N` 上限 3768，与既有 5472 点环同量级。
/// 所有粒子参数由编译期 hash 生成，动态相位只用 `anim_t` 与 `yaw`。
pub fn draw_nebula(c: &mut Canvas, anim_t: f64, yaw: f32, nodes_n: usize) {
    let w = c.w as f32;
    let h = c.h as f32;
    if w < 16.0 || h < 16.0 {
        return;
    }
    let sx = w / 2560.0;
    let sy = h / 1600.0;
    let s = sx.min(sy);
    let t = anim_t as f32;
    let cx = 1400.0 * sx;
    let cy = 700.0 * sy;
    let yaw_total = -0.42 + yaw;

    let kk = BASE_K + nodes_n.min(mobius::MAX_NODES - BASE_K);
    let k = kk as f32;
    let r = (440.0 + k * 2.4) * s;
    let ww = (112.0 + k * 3.0) * s;
    let n = 440 + kk * 52;
    let head_u = 1.1 + 0.055 * t;
    let max_z = ww * 1.2 + r * 0.4;

    let mut arr: Vec<(f32, i32, i32, i32, u8, Rgb)> = Vec::with_capacity(n);
    for idx in 0..n {
        let seed = hash_u32((idx as u32).wrapping_mul(0x9e37_79b9) ^ 0xa0f1_7c3d);
        let h1 = hash01(seed ^ 0x11);
        let h2 = hash01(seed ^ 0x22);
        let h3 = hash01(seed ^ 0x33);
        let h4 = hash01(seed ^ 0x44);
        let h5 = hash01(seed ^ 0x55);
        let h6 = hash01(seed ^ 0x66);
        let h7 = hash01(seed ^ 0x77);
        let h8 = hash01(seed ^ 0x88);
        let h9 = hash01(seed ^ 0x99);
        let h10 = hash01(seed ^ 0xaa);

        let u0 = TAU * h1;
        let g = (h2 + h3 + h4 - 1.5) / 1.5;
        let v = g * ww * 1.15 + (h5 - 0.5) * ww * 0.18;
        let drift = if h6 < 0.20 { (h7 - 0.5) * 110.0 * s } else { 0.0 };
        // 虹彩白主体：32% 稀疏传统色彩点、12% 柔白、其余近白
        let soft = h8 >= 0.32 && h8 < 0.44;
        let spd = 0.006 + 0.012 * h9;
        let sz = if h10 < 0.10 {
            5
        } else if h10 < 0.40 {
            4
        } else if h10 < 0.78 {
            3
        } else {
            2
        };
        let sz = ((sz as f32 * s).round().max(2.0)) as i32;
        let ph = h2 * TAU;
        let amp = (0.4 + 1.2 * h3) * s;

        let u = u0 + spd * t;
        let vv = v + (t * 0.6 + ph).sin() * amp;
        let (qx, qy, qz) = project_nebula(u, vv, drift, cx, cy, r, yaw_total);
        let depth = ((qz + max_z) / (2.0 * max_z)).clamp(0.0, 1.0);
        let mut alpha = 0.55 + 0.45 * depth;
        if is_prism(h8) {
            alpha = (alpha * 1.20 + 0.10).min(1.0);
        }
        let du = (((u - head_u + 3.0 * std::f32::consts::PI) % TAU) - std::f32::consts::PI).abs();
        let face = (u / 2.0).cos();
        let is_front = (face * 0.78 + (depth - 0.5) * 0.55) > 0.0;
        if is_front {
            alpha += 0.06;
        }
        let mut col = iridescent(h8, seed);
        let mut boost = 0.0f32;
        if du < 0.28 {
            boost = (1.0 - du / 0.28) * 0.30;
            if boost > 0.14 && soft {
                col = IRID_WHITE;
            }
        }
        if soft {
            alpha *= 0.48;
        }
        arr.push((
            qz,
            qx.round() as i32,
            qy.round() as i32,
            sz,
            ((alpha + boost).min(1.0) * 255.0).round().clamp(0.0, 255.0) as u8,
            col,
        ));
    }
    // 按深度从远到近绘制（原型 arr.sort by z）
    arr.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for a in arr {
        for dy in 0..a.3 {
            for dx in 0..a.3 {
                blend_v3(c, a.1 + dx, a.2 + dy, a.5, a.4);
            }
        }
    }
}

/// 5 个 Region 的预置接入点（编译期常量：各 Region 中位枢纽经纬度，不命名城市）。
/// 与 `streams.rs::Region` 枚举顺序一致：美洲 / 欧洲 / 非洲 / 亚洲 / 大洋洲。
const REGION_ANCHORS: [(f32, f32); 5] = [
    (-99.13, 19.43),
    (4.90, 52.37),
    (36.82, -1.29),
    (139.69, 35.69),
    (144.96, -37.81),
];

/// 各 Region 的确定性取流周期（秒），与 `streams::REGION_PERIOD` 同量级。
const INGEST_PERIOD: [f32; 5] = [4.2, 4.4, 4.3, 4.6, 4.8];

/// 取流层：预置接入点锚点 + 离散散点沿二次 Bézier 汇入星环。
///
/// 锚点是「预置覆盖范围」的静态示意，不命名城市、不写来源时间戳、不上消息计数；
/// 散点流由 `anim_t` 的确定性相位驱动，抵达不触发任何节点增殖或状态变化（纯装饰层）。
pub fn draw_ingest(c: &mut Canvas, anim_t: f64, yaw: f32, nodes_n: usize) {
    let w = c.w as f32;
    let h = c.h as f32;
    if w < 16.0 || h < 16.0 {
        return;
    }
    let sx = w / 2560.0;
    let sy = h / 1600.0;
    let s = sx.min(sy);
    let t = anim_t as f32;
    let cx = 1400.0 * sx;
    let cy = 700.0 * sy;
    let yaw_total = -0.42 + yaw;
    let k = (BASE_K + nodes_n.min(mobius::MAX_NODES - BASE_K)) as f32;
    let r = (440.0 + k * 2.4) * s;
    let head_u = 1.1 + 0.055 * t;
    let (tx, ty, _) = project_nebula(head_u, 0.0, 0.0, cx, cy, r, yaw_total);

    // 1) 取流：每个 Region 一条周期性离散散点弧，56 颗沿二次 Bézier 飞向星环写入点
    for j in 0..5usize {
        let (lon, lat) = REGION_ANCHORS[j];
        let x0 = (lon + 180.0) / 360.0 * w;
        let y0 = (84.0 - lat) / 142.0 * h;
        let phase = (t / INGEST_PERIOD[j] + j as f32 / 5.0).fract();
        // 只在相位前 65% 显示流动，中间留空档（原型 dur=1.5s / 2.6s 周期）
        if phase > 0.65 {
            continue;
        }
        let tt = phase / 0.65;
        let mx = (x0 + tx) / 2.0;
        let my = y0.min(ty) - 260.0 * sy;
        for pi in 0..56usize {
            let lag = pi as f32 / 56.0 * 0.42;
            let u = (tt - lag) / (1.0 - lag);
            if u < 0.0 || u > 1.0 {
                continue;
            }
            let e = u * u * (3.0 - 2.0 * u);
            let seed = hash_u32((j as u32).wrapping_mul(0x1_0000).wrapping_add(pi as u32) ^ 0x5eed_1a7c);
            let jx = (hash01(seed) - 0.5) * 58.0 * s;
            let jy = (hash01(seed ^ 0x0bad) - 0.5) * 42.0 * s;
            let bx = (1.0 - e) * (1.0 - e) * x0
                + 2.0 * (1.0 - e) * e * mx
                + e * e * tx
                + jx * (u * std::f32::consts::PI).sin();
            let by = (1.0 - e) * (1.0 - e) * y0
                + 2.0 * (1.0 - e) * e * my
                + e * e * ty
                + jy * (u * std::f32::consts::PI).sin();
            let a = (255.0 * (0.40 + 0.55 * (u * std::f32::consts::PI).sin()))
                .round()
                .clamp(0.0, 255.0) as u8;
            let sz = ((if hash01(seed ^ 0xc0de) < 0.32 { 4 } else { 2 }) as f32 * s)
                .round()
                .max(1.0) as i32;
            let col = if u > 0.68 {
                IRID_WHITE
            } else {
                iridescent(hash01(seed ^ 0x7a11_c0de), seed)
            };
            for dy in 0..sz {
                for dx in 0..sz {
                    blend_v3(c, bx.round() as i32 + dx, by.round() as i32 + dy, col, a);
                }
            }
        }
    }

    // 2) 来源锚点：4×4 亮芯 + 十字刻度（零连线、零文字）
    let core = (4.0 * s).round().max(2.0) as i32;
    let arm = (7.0 * s).round().max(2.0) as i32;
    let gap = (4.0 * s).round().max(1.0) as i32;
    for (j, &(lon, lat)) in REGION_ANCHORS.iter().enumerate() {
        let ax = ((lon + 180.0) / 360.0 * w).round() as i32;
        let ay = ((84.0 - lat) / 142.0 * h).round() as i32;
        c.fill_rect(ax - core / 2, ay - core / 2, core, core, lift_prism(IRID_PRISM[j % 6]));
        let tick = (1.0 * s).round().max(1.0) as i32;
        c.fill_rect(ax - gap - arm, ay, arm, tick, IRID_SOFT);
        c.fill_rect(ax + gap, ay, arm, tick, IRID_SOFT);
        c.fill_rect(ax, ay - gap - arm, tick, arm, IRID_SOFT);
        c.fill_rect(ax, ay + gap, tick, arm, IRID_SOFT);
    }
}
