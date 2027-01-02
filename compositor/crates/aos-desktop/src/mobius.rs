//! 3D Möbius strip: parametric surface, perspective projection and a **particle** rasterizer.
//!
//! Surface (ring radius R = 1, half-width `a = A_RATIO`):
//!   P(u,v) = ((1 + a·v·cos(u/2))·cos u, (1 + a·v·cos(u/2))·sin u, a·v·sin(u/2)),  u∈[0,2π), v∈[-1,1]
//! Then: rotate about Z by yaw (animated, `OMEGA` rad/s; equivalent to u → u + yaw), tilt about X by
//! `TILT_DEG` (≈65°, looking down on the ring), perspective project from camera on +z at `CAM_D`
//! (scale = CAM_D / (CAM_D − z)).
//!
//! Rendering is **pure point-cloud** (no ribbons / ribs / edge polylines): `PARTICLE_COUNT` =
//! `N_U × N_V` grid samples jittered deterministically by hash (≈45% of the step in u and v) plus
//! `N_EDGE` extra particles concentrated at the band edges v ≈ ±1 to outline the twisted ribbon.
//! G5「NIGHT ATLAS」景深：全环琥珀色（最远侧也从暖暗琥珀 [22,16,10] 起，经 [94,58,24] → [178,106,38]
//! → [240,150,52] 到最近端 [255,206,130]），远侧仍可辨认整条莫比斯带；带边粒子（`|v| ≥ 0.82`
//! 或 `N_EDGE` 追加粒子）画得比同级更大并向 ACCENT_STRONG 提亮 18%，用更亮的粒子串勾勒扭转边缘。
//! Every particle is a dot (`Canvas::put` / `blend` / tiny `fill_rect`): far = 1px warm dust (edge:
//! ≥2px), mid = 2px point with a faint neighbour, near = 3×3 core + soft halo (edge near: 3×3 + plus
//! arms + wider halo). Flicker is a deterministic sin modulation of hash phase + yaw. Two passes (far
//! dust thinned 1/3 + ±1px jitter, then near sparks) so dim dots never overpaint bright cores; no allocation.
//! Knowledge/capability nodes sit on top of the particles as brighter stars (capability amber,
//! knowledge cyan; 3–5px core + glow rings). Colors come only from the DECK tokens in `theme.rs`.

use crate::canvas::Canvas;
use crate::theme::{self, Rgb};

pub const TAU: f32 = std::f32::consts::TAU;
/// 绕 X 轴俯视倾角（度）
pub const TILT_DEG: f32 = 65.0;
/// 绕 Z 轴自转角速度（rad/s）
pub const OMEGA: f32 = 0.25;
/// 带半宽 / 环半径
pub const A_RATIO: f32 = 0.105;
/// 相机距离（环半径单位，位于 +z）
pub const CAM_D: f32 = 3.6;
/// 沿 u 的粒子宫格步数
pub const N_U: usize = 288;
/// 沿 v 的粒子宫格行数
pub const N_V: usize = 15;
/// 额外集中于带边（v ≈ ±1）的轮廓粒子数（≈ 网格粒子数的 26.7%；G5 起 600 → 1152 强化扭转边缘）
pub const N_EDGE: usize = 1152;
/// 每帧粒子总数 = 288×15 + 1152 = 5472（纯点云，无任何线段）
pub const PARTICLE_COUNT: usize = N_U * N_V + N_EDGE;
/// 环上知识/能力节点上限
pub const MAX_NODES: usize = 64;
/// 节点在 v 方向的确定性散布幅度
pub const NODE_V_SPREAD: f32 = 0.66;
/// 倾斜后 z 的归一化半幅（用于近度 t ∈ [0,1]）
pub const Z_HALF: f32 = 1.15;

#[derive(Clone, Copy, Debug)]
pub struct RingGeom {
    pub a: f32,
    pub tilt_cos: f32,
    pub tilt_sin: f32,
    pub cam_d: f32,
}

impl RingGeom {
    pub fn new() -> Self {
        let t = TILT_DEG.to_radians();
        RingGeom {
            a: A_RATIO,
            tilt_cos: t.cos(),
            tilt_sin: t.sin(),
            cam_d: CAM_D,
        }
    }
}

impl Default for RingGeom {
    fn default() -> Self {
        Self::new()
    }
}

/// 投影结果（单位环半径坐标，相对环心）：sx 向右、sy 向下；z 为倾斜后朝向相机的深度（越大越近）。
#[derive(Clone, Copy, Debug)]
pub struct Proj {
    pub sx: f32,
    pub sy: f32,
    /// 仅测试/调试断言读取；渲染只用 `t`。
    #[allow(dead_code)]
    pub z: f32,
    /// 近度 t ∈ [0,1]（0 最远、1 最近）
    pub t: f32,
}

/// 参数曲面点 → 倾斜 + 透视投影。
pub fn project(g: &RingGeom, u: f32, v: f32, yaw: f32) -> Proj {
    let uu = u + yaw;
    let half = uu * 0.5;
    let cu = uu.cos();
    let su = uu.sin();
    let ch = half.cos();
    let sh = half.sin();
    let rr = 1.0 + g.a * v * ch;
    let x = rr * cu;
    let y = rr * su;
    let z0 = g.a * v * sh;
    // 绕 X 轴倾斜
    let y2 = y * g.tilt_cos - z0 * g.tilt_sin;
    let z2 = y * g.tilt_sin + z0 * g.tilt_cos;
    let persp = g.cam_d / (g.cam_d - z2).max(0.2);
    Proj {
        sx: x * persp,
        sy: -y2 * persp,
        z: z2,
        t: ((z2 + Z_HALF) / (2.0 * Z_HALF)).clamp(0.0, 1.0),
    }
}

// ===== 确定性哈希（粒子抖动 / 闪烁相位；不依赖随机数发生器） =====

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// [0, 1) 确定性伪随机
#[inline]
fn rand01(seed: u32) -> f32 {
    (hash_u32(seed) >> 8) as f32 / 16_777_216.0
}

/// 第 `idx` 个粒子在曲面上的确定性参数位置 (u, v)：
/// * `idx < N_U*N_V`：网格采样，u、v 各按 hash 抖动约 ±45% 步长（分层抖动，不结块）；
/// * 其余 `N_EDGE` 个：沿 u 随机、v ≈ ±1（0.93..1.0）集中在带边勾勒轮廓。
pub fn particle_uv(idx: usize) -> (f32, f32) {
    let grid = N_U * N_V;
    if idx < grid {
        let iu = idx / N_V;
        let iv = idx % N_V;
        let i = idx as u32;
        let ju = rand01(i.wrapping_mul(3).wrapping_add(11)) - 0.5;
        let jv = rand01(i.wrapping_mul(3).wrapping_add(23)) - 0.5;
        let u = TAU * (iu as f32 + 0.5 + ju * 0.9) / N_U as f32;
        let v = (-1.0 + 2.0 * (iv as f32 + 0.5 + jv * 0.9) / N_V as f32).clamp(-1.0, 1.0);
        (u, v)
    } else {
        let e = (idx - grid) as u32;
        let ju = rand01(e.wrapping_mul(5).wrapping_add(101));
        let jv = rand01(e.wrapping_mul(5).wrapping_add(211));
        let side = if hash_u32(e.wrapping_mul(5).wrapping_add(307)) & 1 == 0 {
            -1.0
        } else {
            1.0
        };
        let u = TAU * ju;
        let v = side * (0.93 + 0.07 * jv);
        (u, v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// 能力（manifest available）：amber `ACCENT`
    Capability,
    /// 知识（experiences + skills）：cyan `SUCCESS`
    Knowledge,
}

/// 节点数：`min(64, experiences + skills_total + manifest_available)`（为 0 不画节点）
pub fn node_count(experiences: usize, skills_total: usize, manifest_available: usize) -> usize {
    experiences
        .saturating_add(skills_total)
        .saturating_add(manifest_available)
        .min(MAX_NODES)
}

/// 确定性节点类型：能力与知识交替排布；能力数 = min(manifest_available, n)，其余为知识。
pub fn node_kinds(n: usize, cap_available: usize) -> Vec<NodeKind> {
    let cap_n = cap_available.min(n);
    let know_n = n - cap_n;
    let mut out = Vec::with_capacity(n);
    let (mut c, mut k) = (0usize, 0usize);
    for i in 0..n {
        let cap = if i % 2 == 0 {
            c < cap_n || k >= know_n
        } else {
            c < cap_n && k >= know_n
        };
        if cap && c < cap_n {
            out.push(NodeKind::Capability);
            c += 1;
        } else {
            out.push(NodeKind::Knowledge);
            k += 1;
        }
    }
    out
}

/// 第 i 个节点（共 n 个）的确定性参数位置 (u, v)：u 均匀分布（相位偏移 0.5 避开接缝），
/// v 用黄金比例序列确定性地散布在 [-NODE_V_SPREAD, NODE_V_SPREAD]。
pub fn node_uv(i: usize, n: usize) -> (f32, f32) {
    let nf = n.max(1) as f32;
    let u = TAU * ((i as f32 + 0.5) / nf);
    let frac = ((i as f32 + 0.5) * 0.618_034).fract();
    let v = NODE_V_SPREAD * (frac * 2.0 - 1.0);
    (u, v)
}

// ===== 颜色（仅 DECK 令牌，按深度插值） =====

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [lerp_u8(a[0], b[0], t), lerp_u8(a[1], b[1], t), lerp_u8(a[2], b[2], t)]
}

/// G5 全环琥珀景深色标（近度 t → 颜色）：远侧也不是黑洞，而是暖暗琥珀，逐段向最近端提亮
const RIB_STOPS: [(f32, Rgb); 5] = [
    (0.00, [62, 58, 54]),
    (0.30, [128, 96, 62]),
    (0.55, [190, 136, 76]),
    (0.80, [248, 158, 54]),
    (1.00, [255, 214, 158]),
];

/// 粒子基色：全段琥珀景深（分段线性 lerp：远侧仍可读，近侧接近 ACCENT_STRONG）
fn rib_color(t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    if t <= RIB_STOPS[0].0 {
        return RIB_STOPS[0].1;
    }
    for w in RIB_STOPS.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let u = if (t1 - t0).abs() < 1e-6 { 1.0 } else { (t - t0) / (t1 - t0) };
            return lerp_rgb(c0, c1, u);
        }
    }
    RIB_STOPS[RIB_STOPS.len() - 1].1
}

/// 节点颜色：能力 amber / 知识 cyan；亮度随近度衰减
fn node_color(kind: NodeKind, t: f32) -> Rgb {
    match kind {
        NodeKind::Capability => lerp_rgb(theme::GHOST, theme::ACCENT, 0.45 + 0.55 * t),
        NodeKind::Knowledge => lerp_rgb(theme::FAINT, theme::SUCCESS, 0.45 + 0.55 * t),
    }
}

/// 粒子最终颜色：基色按闪烁系数在 BG 与基色之间插值（flick ∈ [0,1]，越接近 1 越亮）；
/// G5：最低亮度从 0.70 提到 0.82（`0.82 + 0.18·flick`），整环更实。
#[inline]
fn particle_color(t: f32, flick: f32) -> Rgb {
    let base = rib_color(t);
    let k = (0.82 + 0.18 * flick).clamp(0.0, 1.0);
    lerp_rgb(theme::BG, base, k)
}

/// 带边粒子（|v| ≥ 0.82 的网格粒子或 N_EDGE 追加粒子）的判定阈值
pub const EDGE_ABS_V: f32 = 0.82;

/// 单个粒子（纯点/小方块，无任何线段）。G5 全环景深 + 带边提亮：
///   非 edge：t < 0.32 → 1px 暖尘 put；t < 0.60 → 2px 点 + 弱邻；t ≥ 0.60 → 3×3 亮心 + hot + halo(r=2)
///   edge  ：颜色向 ACCENT_STRONG lerp 0.30 提亮；t < 0.32 → 2px 点 + 弱邻；t < 0.60 → 3×3 亮心 + hot +
///           halo(r=2)；t ≥ 0.60 → 3×3 亮心 + 十字亮臂（约 5×5 视觉体量）+ hot + halo(r=3)
#[inline]
fn draw_particle(c: &mut Canvas, x: i32, y: i32, t: f32, flick: f32, edge: bool) {
    let mut col = particle_color(t, flick);
    if edge {
        col = lerp_rgb(col, theme::ACCENT_STRONG, 0.18);
    }
    // 档位：0 = 远侧、1 = 中段、2 = 近侧；edge 整体 +1 档
    let mut level = if t < 0.32 {
        0
    } else if t < 0.60 {
        1
    } else {
        2
    };
    if edge {
        level += 1;
    }
    match level {
        0 => {
            c.put(x, y, col);
        }
        1 => {
            c.put(x, y, col);
            c.put(x + 1, y, col);
            let soft = lerp_rgb(theme::BG, col, 0.5);
            c.put(x - 1, y, soft);
            c.put(x, y + 1, soft);
        }
        _ => {
            c.fill_rect(x - 1, y - 1, 3, 3, col);
            let hot = lerp_rgb(col, theme::ACCENT_STRONG, (0.55 * flick).max(0.35));
            c.put(x, y, hot);
            // edge 近侧：十字亮臂，视觉体量比同级 +1 档（仍为点阵，不是线段）
            if level >= 3 {
                let arm = lerp_rgb(col, theme::ACCENT_STRONG, 0.25);
                for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2)] {
                    c.put(x + dx, y + dy, arm);
                }
                for (dx, dy) in [(-2, -1), (2, -1), (-1, 2), (1, 2), (-2, 1), (2, 1), (-1, -2), (1, -2)] {
                    c.blend(x + dx, y + dy, col, 60);
                }
            }
            let a = ((22.0 + 46.0 * flick) * (0.5 + 0.5 * t)).round().clamp(4.0, 72.0) as u8;
            // 微 halo：半径 2（edge 近侧半径 3）的方环（blend，低 alpha 柔和发光）
            let hr: i32 = if level >= 3 { 3 } else { 2 };
            for dx in -hr..=hr {
                for dy in -hr..=hr {
                    if dx.abs() == hr || dy.abs() == hr {
                        let aa = if hr == 3 && (dx.abs() == 3 && dy.abs() > 0 || dy.abs() == 3 && dx.abs() > 0) {
                            a / 2
                        } else {
                            a
                        };
                        c.blend(x + dx, y + dy, col, aa);
                    }
                }
            }
        }
    }
}

/// 知识/能力节点（画在全部粒子之后）：亮心（3×3..5×5 方块）+ 同心方形光晕（blend）。
fn draw_node_glow(c: &mut Canvas, x: i32, y: i32, t: f32, kind: NodeKind, scale: f32) {
    let base = node_color(kind, t);
    let core_half: i32 = if t > 0.55 {
        2
    } else if t > 0.25 {
        ((0.5 + t * 1.6) * scale).round().clamp(1.0, 2.0) as i32
    } else {
        0
    };
    let glow_r = ((4.0 + 6.0 * t) * scale).round().clamp(3.0, 9.0) as i32;
    let peak = 60.0 + 165.0 * t;
    for r in (core_half + 1..=glow_r).rev() {
        let d = (r - core_half) as f32 / (glow_r - core_half + 1) as f32;
        let alpha = ((1.0 - d) * peak).round().clamp(6.0, 180.0) as u8;
        for dx in -r..=r {
            c.blend(x + dx, y - r, base, alpha);
            c.blend(x + dx, y + r, base, alpha);
        }
        for dy in -r + 1..r {
            c.blend(x - r, y + dy, base, alpha);
            c.blend(x + r, y + dy, base, alpha);
        }
    }
    // 亮心
    let size = 2 * core_half + 1;
    c.fill_rect(x - core_half, y - core_half, size, size, base);
    // 中心高光（向 FG 提亮）
    let hot = lerp_rgb(base, theme::FG, 0.45 + 0.4 * t);
    c.put(x, y, hot);
    if core_half >= 2 {
        let inner = lerp_rgb(base, theme::FG, 0.2);
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            c.put(x + dx, y + dy, inner);
        }
    }
}

/// 粗线（Bresenham，1–3px）——**不用于莫比斯环**（环是纯粒子）；仅保留给 views 的品牌六边形标记。
pub fn draw_thick_line(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, thick: i32, color: Rgb) {
    if x0.abs() > 20_000 || y0.abs() > 20_000 || x1.abs() > 20_000 || y1.abs() > 20_000 {
        return;
    }
    let thick = thick.clamp(1, 3);
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        match thick {
            1 => c.put(x, y, color),
            2 => {
                c.put(x, y, color);
                c.put(x + 1, y, color);
                c.put(x, y + 1, color);
                c.put(x + 1, y + 1, color);
            }
            _ => {
                for oy in -1..=1 {
                    for ox in -1..=1 {
                        c.put(x + ox, y + oy, color);
                    }
                }
            }
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// 在画布上绘制整条**粒子**莫比斯环 + 环上节点。
/// `cx, cy` 环心像素坐标，`r_px` 环半径像素，`yaw` 自转角（弧度），`nodes` 节点类型序列。
/// 不分配任何堆内存（`nodes` 由调用方持有）；环本体只有 put / blend / 小方块，没有任何线段。
pub fn draw_ring(c: &mut Canvas, cx: f32, cy: f32, r_px: f32, yaw: f32, nodes: &[NodeKind]) {
    if r_px < 8.0 || c.w == 0 || c.h == 0 {
        return;
    }
    let g = RingGeom::new();
    let w_i = c.w as i32 + 4;
    let h_i = c.h as i32 + 4;
    // 小屏（r_px 小 → 带面投影面积按 r² 缩小）按步长抽稀，保持与 2560×1600 相同的「星尘」密度：
    //   2560×1600（r=832）→ 全部 4,920 粒；1024×768（r=333）→ 每 6 粒取 1（820 粒，点距更疏朗不结块）
    let stride: usize = if r_px >= 540.0 {
        1
    } else if r_px >= 400.0 {
        2
    } else {
        6
    };
    // 两遍：先远侧暗尘（t < 0.5），再近侧亮粒（t ≥ 0.5，带微 halo），避免暗粒盖住亮心
    for pass in 0..2 {
        let want_near = pass == 1;
        for idx in (0..PARTICLE_COUNT).step_by(stride) {
            let (u, v) = particle_uv(idx);
            let p = project(&g, u, v, yaw);
            if (p.t >= 0.5) != want_near {
                continue;
            }
            if !want_near && idx % 3 != 0 {
                continue; // 远侧确定性抽稀：远带退为稀疏暖尘，与近带拉开景深
            }
            let (_, pv) = particle_uv(idx);
            if want_near && idx % 4 == 3 && pv.abs() < EDGE_ABS_V {
                continue; // 近侧带面内部稀疏化，保留定义扭转轮廓的带边粒子
            }
            let jx = (rand01((idx as u32).wrapping_mul(13).wrapping_add(0x51ed)) * 3.0).floor() as i32 - 1;
            let jy = (rand01((idx as u32).wrapping_mul(17).wrapping_add(0xc0de)) * 3.0).floor() as i32 - 1;
            let x = (cx + p.sx * r_px).round() as i32 + jx;
            let y = (cy + p.sy * r_px).round() as i32 + jy;
            if x < -4 || y < -4 || x > w_i || y > h_i {
                continue;
            }
            // 闪烁：hash 相位 + yaw 的正弦调制（--dump yaw=0 仍完全确定可复现）
            let h = rand01((idx as u32).wrapping_mul(7).wrapping_add(59));
            let phase = h * TAU + idx as f32 * 0.618_034;
            let flick = 0.80 + 0.20 * (0.5 + 0.5 * (phase + yaw * 2.5).sin());
            let edge = idx >= N_U * N_V || v.abs() >= EDGE_ABS_V;
            draw_particle(c, x, y, p.t, flick, edge);
        }
    }
    // 节点：最后画（压在粒子之上）
    let n = nodes.len();
    if n > 0 {
        let scale = (r_px / 832.0).clamp(0.55, 1.3);
        for (i, kind) in nodes.iter().enumerate() {
            let (u, v) = node_uv(i, n);
            let p = project(&g, u, v, yaw);
            let x = (cx + p.sx * r_px).round() as i32;
            let y = (cy + p.sy * r_px).round() as i32;
            if x < -12 || y < -12 || x > c.w as i32 + 12 || y > c.h as i32 + 12 {
                continue;
            }
            draw_node_glow(c, x, y, p.t, *kind, scale);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_is_deterministic_and_periodic_in_yaw() {
        let g = RingGeom::new();
        let a1 = project(&g, 0.7, 0.3, 0.4);
        let a2 = project(&g, 0.7, 0.3, 0.4);
        assert_eq!((a1.sx, a1.sy, a1.z), (a2.sx, a2.sy, a2.z));
        // yaw 等价于 u 平移
        let b1 = project(&g, 1.2, -0.4, 0.0);
        let b2 = project(&g, 1.2 - TAU, -0.4, TAU);
        assert!((b1.sx - b2.sx).abs() < 1e-4 && (b1.sy - b2.sy).abs() < 1e-4);
        // yaw 0 与 90° 投影位置显著不同
        let p0 = project(&g, 0.0, 0.0, 0.0);
        let p90 = project(&g, 0.0, 0.0, std::f32::consts::FRAC_PI_2);
        assert!((p0.sx - p90.sx).abs() > 0.5, "yaw 旋转应改变投影: {p0:?} vs {p90:?}");
        // 中心点 (u=0, v=0) 在 yaw=0 时落在 +x 轴、y=0
        assert!((p0.sx - 1.0).abs() < 0.05 && p0.sy.abs() < 1e-4, "p0={p0:?}");
        // 近度 t 在 [0,1]
        for i in 0..32 {
            let u = TAU * i as f32 / 32.0;
            let p = project(&g, u, 0.5, 0.3);
            assert!((0.0..=1.0).contains(&p.t));
        }
    }

    #[test]
    fn particle_sampling_is_deterministic_bounded_and_covers_band() {
        // 总量区间 3500–6000（G5：N_EDGE 600 → 1152，总数 5472）
        assert!(
            PARTICLE_COUNT >= 3500 && PARTICLE_COUNT <= 6000,
            "PARTICLE_COUNT={PARTICLE_COUNT}"
        );
        assert_eq!(PARTICLE_COUNT, N_U * N_V + N_EDGE);
        assert_eq!(PARTICLE_COUNT, 5472, "G5 粒子总数 = 288×15 + 1152");
        // 带边额外粒子占比 ~26.7%（G5 校准到 22–32%）
        let edge_frac = N_EDGE as f32 / (N_U * N_V) as f32;
        assert!((0.22..=0.32).contains(&edge_frac), "边粒子占比 {edge_frac}");
        // 确定性 + 范围 + 覆盖
        let mut near_edge = 0usize;
        let mut min_u = f32::MAX;
        let mut max_u = f32::MIN;
        let mut distinct_u_buckets = [false; 8];
        for idx in 0..PARTICLE_COUNT {
            let (u, v) = particle_uv(idx);
            let (u2, v2) = particle_uv(idx);
            assert_eq!((u, v), (u2, v2), "particle_uv 应确定");
            assert!(u >= 0.0 && u < TAU, "u 越界 {u}");
            assert!(v >= -1.0 && v <= 1.0, "v 越界 {v}");
            if v.abs() > 0.9 {
                near_edge += 1;
            }
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            distinct_u_buckets[((u / TAU) * 8.0) as usize % 8] = true;
        }
        assert!(min_u < 0.05 && max_u > TAU - 0.05, "u 应铺满整圈: {min_u}..{max_u}");
        assert!(distinct_u_buckets.iter().all(|x| *x), "u 应覆盖 8 个扇区");
        assert!(
            near_edge >= N_EDGE,
            "带边集中粒子应 ≥ N_EDGE: {near_edge} < {N_EDGE}"
        );
        let edge_share = near_edge as f32 / PARTICLE_COUNT as f32;
        assert!(edge_share < 0.35, "带边粒子不应压倒带面: {edge_share}");
        // 网格粒子（前 N_U*N_V 个）在 v 上应覆盖两半带面（不只贴在边）
        let inner = (0..N_U * N_V).filter(|i| particle_uv(*i).1.abs() < 0.85).count();
        assert!(
            inner > N_U * N_V / 2,
            "网格粒子应铺满带面（|v|<0.85 只有 {inner}）"
        );
    }

    #[test]
    fn g5_depth_palette_lights_whole_ring_and_edge_particles_stand_out() {
        // 全环琥珀景深色标：5 个分段点精确命中，亮度沿近度单调上升（远侧不再黑）
        assert_eq!(rib_color(0.00), [62, 58, 54]);
        assert_eq!(rib_color(0.30), [128, 96, 62]);
        assert_eq!(rib_color(0.55), [190, 136, 76]);
        assert_eq!(rib_color(0.80), [248, 158, 54]);
        assert_eq!(rib_color(1.00), [255, 214, 158]);
        let lum = |c: Rgb| c[0] as i32 + c[1] as i32 + c[2] as i32;
        let bg_lum = lum(theme::BG);
        let mut prev = 0;
        for i in 0..=200 {
            let t = i as f32 / 200.0;
            let l = lum(rib_color(t));
            assert!(l >= prev, "rib_color 亮度应随 t 单调不降（t={t}: {l} < {prev}）");
            prev = l;
        }
        // 远侧粒子（t=0.05）也比背景明显亮：整环可读
        let far = particle_color(0.05, 0.5);
        assert!(lum(far) > bg_lum + 20, "远侧粒子应清晰可见: {far:?} vs BG {:?}", theme::BG);
        // 闪烁下限从 0.70 提到 0.82：同一 t 下 flick=0 也比 BG 亮很多
        let dim = particle_color(0.9, 0.0);
        assert!(lum(dim) > bg_lum + 150, "flick=0 的近侧粒子仍应明亮: {dim:?}");
        // 带边粒子 vs 同级非带边：更亮、覆盖像素更多（远侧至少 2px；中近侧 +1 档）
        let non_bg = |c: &Canvas| -> usize {
            let bg = theme::BG;
            c.px.chunks_exact(3)
                .filter(|p| {
                    (p[0] as i32 - bg[0] as i32).abs() > 4
                        || (p[1] as i32 - bg[1] as i32).abs() > 4
                        || (p[2] as i32 - bg[2] as i32).abs() > 4
                })
                .count()
        };
        let max_lum = |c: &Canvas| -> i32 {
            c.px.chunks_exact(3).map(|p| p[0] as i32 + p[1] as i32 + p[2] as i32).max().unwrap_or(0)
        };
        for (t, label) in [(0.15f32, "far"), (0.45, "mid"), (0.9, "near")] {
            let mut e = Canvas::new(64, 64);
            let mut n = Canvas::new(64, 64);
            draw_particle(&mut e, 32, 32, t, 0.9, true);
            draw_particle(&mut n, 32, 32, t, 0.9, false);
            assert!(
                non_bg(&e) > non_bg(&n),
                "{label}（t={t}）带边粒子应比非带边大/多（{} vs {}）",
                non_bg(&e),
                non_bg(&n)
            );
            assert!(
                max_lum(&e) >= max_lum(&n),
                "{label}（t={t}）带边粒子不应比非带边暗（{} vs {}）",
                max_lum(&e),
                max_lum(&n)
            );
        }
        // 远侧非带边仅 1px、带边至少 2px（不连线：单颗粒子覆盖 ≤ 8 px）
        let mut e = Canvas::new(64, 64);
        let mut n = Canvas::new(64, 64);
        draw_particle(&mut e, 32, 32, 0.1, 0.9, true);
        draw_particle(&mut n, 32, 32, 0.1, 0.9, false);
        assert_eq!(non_bg(&n), 1, "远侧非带边应为 1px 点");
        assert!(non_bg(&e) >= 2 && non_bg(&e) <= 8, "远侧带边应至少为 2px 点（{}）", non_bg(&e));
        // 带边近侧仍为点/小方块（不画长线段：单颗粒子 ≤ 60 px，远小于 3×3+halo 的 2 倍）
        let mut e3 = Canvas::new(64, 64);
        draw_particle(&mut e3, 32, 32, 0.95, 1.0, true);
        let n3 = non_bg(&e3);
        assert!(n3 > 20 && n3 <= 90, "带边近侧粒子体量应适中（{n3} px）");
        // 整环渲染（无节点）：远侧（t<0.3）也有大量可见像素；带 stride 抽稀后仍非空
        let mut c = Canvas::new(640, 400);
        draw_ring(&mut c, 320.0, 200.0, 160.0, 0.0, &[]);
        assert!(c.stats().nonblack_pct >= 2, "640×400 整环应清晰可见: {:?}", c.stats());
        assert!(c.stats().amber_px > 0, "整环应含琥珀色像素");
    }

    #[test]
    fn node_count_caps_at_64_and_kinds_interleave() {
        assert_eq!(node_count(0, 0, 0), 0);
        assert_eq!(node_count(14, 3, 7), 24);
        assert_eq!(node_count(100, 100, 100), MAX_NODES);
        let k = node_kinds(24, 7);
        assert_eq!(k.len(), 24);
        assert_eq!(k.iter().filter(|x| **x == NodeKind::Capability).count(), 7);
        assert_eq!(k.iter().filter(|x| **x == NodeKind::Knowledge).count(), 17);
        // 交替排布：前两个节点一个是能力、一个是知识
        assert_eq!(k[0], NodeKind::Capability);
        assert_eq!(k[1], NodeKind::Knowledge);
        // 全能力 / 全知识边界
        assert!(node_kinds(5, 5).iter().all(|x| *x == NodeKind::Capability));
        assert!(node_kinds(5, 0).iter().all(|x| *x == NodeKind::Knowledge));
        assert!(node_kinds(0, 3).is_empty());
        // 确定性位置
        let a = node_uv(3, 24);
        let b = node_uv(3, 24);
        assert_eq!(a, b);
        for i in 0..24 {
            let (_, v) = node_uv(i, 24);
            assert!(v.abs() <= NODE_V_SPREAD + 1e-4);
        }
    }

    #[test]
    fn particle_ring_is_deterministic_dense_and_yaw_changes_pixels() {
        let nodes = node_kinds(24, 7);
        let mut a = Canvas::new(320, 200);
        let mut b = Canvas::new(320, 200);
        draw_ring(&mut a, 160.0, 100.0, 80.0, 0.0, &nodes);
        draw_ring(&mut b, 160.0, 100.0, 80.0, 0.0, &nodes);
        assert_eq!(a.px, b.px, "相同 yaw 应逐像素一致");
        let st = a.stats();
        assert!(st.nonblack_pct >= 1, "粒子环应绘制出非黑像素: {st:?}");
        assert!(st.amber_px > 0, "近侧粒子/能力节点应含 amber: {st:?}");
        // 粒子数量：非 BG 像素应 ≥ 粒子数的一半（2–3px 亮心与 halo 让每粒不止 1px）
        let bg = theme::BG;
        let ink = a
            .px
            .chunks_exact(3)
            .filter(|p| {
                (p[0] as i32 - bg[0] as i32).abs() > 4
                    || (p[1] as i32 - bg[1] as i32).abs() > 4
                    || (p[2] as i32 - bg[2] as i32).abs() > 4
            })
            .count();
        assert!(ink >= PARTICLE_COUNT / 2, "非 BG 像素（{ink}）应 ≥ 粒子数的一半");
        // yaw 0 vs 90° 显著不同
        let mut c = Canvas::new(320, 200);
        draw_ring(&mut c, 160.0, 100.0, 80.0, std::f32::consts::FRAC_PI_2, &nodes);
        let diff = a.px.iter().zip(c.px.iter()).filter(|(x, y)| x != y).count();
        assert!(diff > 2000, "yaw 0 与 90° 画面应显著不同（差异字节 {diff}）");
        // 无节点时也能画粒子环
        let mut d = Canvas::new(320, 200);
        draw_ring(&mut d, 160.0, 100.0, 80.0, 0.0, &[]);
        assert!(d.stats().nonblack_pct >= 1);
        // 莫比斯拓扑：yaw 转一整圈 (2π) 等价于把带面沿 v 翻面 —— project(u, v, 2π) == project(u, −v, 0)
        let g = RingGeom::new();
        let p0 = project(&g, 1.3, 0.4, 0.0);
        let p2 = project(&g, 1.3, -0.4, TAU);
        assert!(
            (p0.sx - p2.sx).abs() < 1e-3 && (p0.sy - p2.sy).abs() < 1e-3,
            "半扭转：{p0:?} vs {p2:?}"
        );
    }

    #[test]
    fn nodes_add_bright_pixels_on_top_of_particles() {
        // 节点随数量叠加在粒子之上：0 节点 vs 24 节点（7 能力 + 17 知识）亮像素明显更多
        let cap = node_kinds(24, 7);
        let mut p0 = Canvas::new(640, 400);
        let mut p1 = Canvas::new(640, 400);
        draw_ring(&mut p0, 320.0, 200.0, 160.0, 0.0, &[]);
        draw_ring(&mut p1, 320.0, 200.0, 160.0, 0.0, &cap);
        let count = |cv: &Canvas, f: &dyn Fn([u8; 3]) -> bool| -> usize {
            cv.px.chunks_exact(3).filter(|p| f([p[0], p[1], p[2]])).count()
        };
        // 青色（知识节点）：g、b 明显偏高且 r 低；粒子本身只有 amber 系，不应有青色
        let cyan =
            |c: [u8; 3]| c[0] < 140 && c[1] > 130 && c[2] > 130 && (c[2] as i32 - c[0] as i32) > 40;
        // 更宽松的「青色光晕」：blend 后的低亮度青点也算（g、b 相对 r 的优势；GHOST 灰蓝只有 47）
        let cyanish = |c: [u8; 3]| {
            c[1] > 36 && (c[1] as i32 + c[2] as i32 - 2 * c[0] as i32) > 60
        };
        let c0 = count(&p0, &cyan);
        let c1 = count(&p1, &cyan);
        let g0 = count(&p0, &cyanish);
        let g1 = count(&p1, &cyanish);
        assert_eq!(c0, 0, "无节点时不应出现青色像素（{c0}）");
        assert!(c1 >= 32, "知识节点应有青色亮心（≥32px，实际 {c1}）");
        println!("nodes test: strict cyan {c0}->{c1}, cyanish {g0}->{g1}");
        assert!(g0 == 0, "无节点时不应出现青色光晕（{g0}）");
        assert!(g1 > c1, "知识节点应带青色光晕（总计 {g1}，亮心 {c1}）");
        // 能力节点核心为 amber，但近侧粒子的 hot 色也在 amber 容差内，单看 amber 总数增量很小（~20px）；
        // 因此改为两条更稳的判据：
        //   a) 节点全部画在粒子之后 —— 整个画面的总亮度（ΣRGB）明显增加，且变亮像素数远多于节点数；
        //   b) 逐个能力节点：投影中心像素在 p1 与 p0 不同，且是朝 FG 提亮的亮心（亮度高）。
        let lum = |cv: &Canvas| -> i64 {
            cv.px.iter().map(|&b| b as i64).sum::<i64>()
        };
        let l0 = lum(&p0);
        let l1 = lum(&p1);
        assert!(
            l1 - l0 > 24 * 600,
            "节点叠加应显著增加总亮度: ΔΣRGB={} (l0={l0}, l1={l1})",
            l1 - l0
        );
        let brightened = p0
            .px
            .chunks_exact(3)
            .zip(p1.px.chunks_exact(3))
            .filter(|(a, b)| {
                let sa = a[0] as i32 + a[1] as i32 + a[2] as i32;
                let sb = b[0] as i32 + b[1] as i32 + b[2] as i32;
                sb - sa > 24
            })
            .count();
        assert!(
            brightened > 24 * 10,
            "应有很多像素因节点光晕/亮心而变亮: {brightened}"
        );
        let g = RingGeom::new();
        let mut cap_n = 0usize;
        let mut cap_on_top = 0usize;
        for (i, kind) in cap.iter().enumerate() {
            if *kind != NodeKind::Capability {
                continue;
            }
            let (u, v) = node_uv(i, cap.len());
            let pr = project(&g, u, v, 0.0);
            let x = (320.0 + pr.sx * 160.0).round() as i32;
            let y = (200.0 + pr.sy * 160.0).round() as i32;
            assert!((0..640).contains(&x) && (0..400).contains(&y));
            let o = ((y as usize) * 640 + x as usize) * 3;
            let c0p = [p0.px[o], p0.px[o + 1], p0.px[o + 2]];
            let c1p = [p1.px[o], p1.px[o + 1], p1.px[o + 2]];
            let s1 = c1p[0] as i32 + c1p[1] as i32 + c1p[2] as i32;
            cap_n += 1;
            if c1p != c0p && s1 > 360 {
                cap_on_top += 1;
            }
        }
        println!(
            "nodes test: ΔΣRGB={} brightened={brightened} cap_center_on_top={cap_on_top}/{cap_n}",
            l1 - l0
        );
        assert!(cap_n >= 5, "应有足够的能力节点被检查: {cap_n}");
        assert_eq!(
            cap_on_top, cap_n,
            "每个能力节点中心都应是压在粒子上的亮心: {cap_on_top}/{cap_n}"
        );
    }

    #[test]
    fn particle_ring_has_no_long_straight_runs() {
        // 纯粒子渲染：在 1024×768 生产密度（r_px=333）下统计最长连续非 BG 像素段。
        // 旧版横肋/边线会把带面画成连续曲线（水平 run 可达上百像素）；粒子版只有短点簇。
        let (w, h) = (1024usize, 768usize);
        let mut c = Canvas::new(w, h);
        draw_ring(&mut c, 512.0, 337.9, 332.8, 0.0, &[]);
        let bg = theme::BG;
        let non_bg = |x: usize, y: usize| -> bool {
            let i = (y * w + x) * 3;
            (c.px[i] as i32 - bg[0] as i32).abs() > 4
                || (c.px[i + 1] as i32 - bg[1] as i32).abs() > 4
                || (c.px[i + 2] as i32 - bg[2] as i32).abs() > 4
        };
        let mut max_run = 0usize;
        for y in 0..h {
            let mut run = 0usize;
            for x in 0..w {
                if non_bg(x, y) {
                    run += 1;
                    max_run = max_run.max(run);
                } else {
                    run = 0;
                }
            }
        }
        let mut max_col = 0usize;
        for x in 0..w {
            let mut run = 0usize;
            for y in 0..h {
                if non_bg(x, y) {
                    run += 1;
                    max_col = max_col.max(run);
                } else {
                    run = 0;
                }
            }
        }
        println!("straight-run check: max_row_run={max_run} max_col_run={max_col}");
        // 粒子总数有限：最长连续段应远小于环半径（333px）。旧版横肋/边线让横 run 可达上百像素；
        // 粒子版近侧 3×3 亮心 + 半径 2 halo 偶发相邻时最多连成 ~33px 的短点簇，取 40 为上限（< r/8）。
        assert!(max_run <= 40, "不应出现横向长直线（最长连续非 BG run = {max_run}）");
        assert!(max_col <= 40, "不应出现竖向长直线（最长连续非 BG run = {max_col}）");
        assert!((max_run as f32) < 332.8 / 8.0);
        let ink = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|(x, y)| non_bg(*x, *y))
            .count();
        // 1024×768（r=333 < 400）按 stride=6 抽稀 → 实际绘制 820 粒；每粒 1–25px（亮心+halo），
        // 总非 BG 像素应远大于实际粒子数（说明不是个别噪点）也远小于带面面积。
        let drawn = PARTICLE_COUNT.div_ceil(6);
        assert!(
            ink > drawn * 3,
            "非 BG 像素过少（{ink}，实际绘制粒子 ~{drawn}），环可能没画出来"
        );
        assert!(ink < w * h / 4, "非 BG 像素过多（{ink}），不应是实心带面");
    }
    #[test]
    fn sub_degree_yaw_steps_change_pixels_continuously() {
        // 自转不再量化到整度：相邻 0.5° 步进必须产生不同像素（主循环 ≤30fps 连续推进的前提）
        let nodes = node_kinds(24, 7);
        let render = |deg: f32| {
            let mut c = Canvas::new(640, 400);
            draw_ring(&mut c, 320.0, 200.0, 160.0, deg.to_radians(), &nodes);
            c.px
        };
        let a = render(0.0);
        let b = render(0.5);
        let c = render(1.0);
        let diff_ab = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
        let diff_bc = b.iter().zip(c.iter()).filter(|(x, y)| x != y).count();
        assert!(diff_ab > 0, "0° → 0.5° 应有像素变化（连续自转）");
        assert!(diff_bc > 0, "0.5° → 1.0° 应有像素变化（连续自转）");
        // 0.5° 步进在 r=160 处弧长约 1.4px：像素差应远小于 90° 整步，避免过度抖动
        assert!(diff_ab < 30_000, "0.5° 步进像素差过小或过大: {diff_ab}");
    }
}
