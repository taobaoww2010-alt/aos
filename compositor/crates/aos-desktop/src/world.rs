//! G5「NIGHT ATLAS」背景：夜光海岸线世界地图（等距圆柱投影，仅示意性陆地轮廓）。
//!
//! - 数据：`world_data.rs`（由 `build/real-machine/gen-world-mask.py` 从 Natural Earth 1:110m land
//!   栅格化而来；Natural Earth 1:110m land 为公有领域数据，仅示意性陆地轮廓，不表示国界，
//!   不标注任何国家/地名/城市文字）。运行期不读任何文件、不访问网络/地图服务。
//! - 投影：经度 -180..180 铺满画面宽度，纬度约 +84..-58 铺满画面高度（装饰性底图，可有轻微纵向拉伸）。
//! - 画法（主角 = 海岸线）：
//!   * 海岸线：海岸格 = 陆地格且上下左右 4 邻域有海洋/越界（约 6224 格，一次性 `OnceLock` 预计算）。
//!     每格取格心像素，基色 (152..184, 144..176, 136..168)（暖灰白 / 米白，严格 R>G>B，非蓝），按格 hash 在 0.86..1.0
//!     抖动并随 `anim_t` ±10% 慢呼吸（周期 ≈9s，相位按经纬度线性成空间相干行波）。1280 档画 2×2 + 提亮，2560 档 3×3
//!     提亮，并在半径 2（大屏 3）画方形 halo（blend 低 alpha）做柔光发光感；**全是点/小方块，无线段**。
//!   * 内陆底纹：沿用点阵网格（[`dot_pitch`]），但压暗到 r=44..58 / g=r-2..6 / b=g-2..7，
//!     只作安静的陆地剪影，让海岸线当主角。
//! - 整体 0 amber 像素（海岸最亮约 (220,209,198) 暖白系，R 远低于 amber (255,160,40) 判定 ±24 下界 231），
//!   不污染门禁 `amber_px` 口径。
//! - 面板/抽屉矩形附近挖空（由调用方传入 `avoid`），保证面板文字清晰。

use crate::canvas::Canvas;
use crate::theme::Rgb;
use crate::world_data;
use std::sync::OnceLock;

const TAU: f32 = std::f32::consts::TAU;

/// 经纬度（度）→ 画面像素坐标（等距圆柱；经度 -180..180 → x 0..w，纬度 84..-58 → y 0..h）。
#[inline]
pub fn project_lonlat(lon: f32, lat: f32, w: usize, h: usize) -> (f32, f32) {
    let x = (lon + 180.0) / 360.0 * w as f32;
    let y = (world_data::LAT_TOP - lat) / (world_data::LAT_TOP - world_data::LAT_BOTTOM) * h as f32;
    (x, y)
}

/// 反投影：画面像素坐标 → (经度, 纬度)。
#[allow(dead_code)]
#[inline]
pub fn unproject_lonlat(x: f32, y: f32, w: usize, h: usize) -> (f32, f32) {
    let lon = (x / w as f32) * 360.0 - 180.0;
    let lat = world_data::LAT_TOP
        - (y / h as f32) * (world_data::LAT_TOP - world_data::LAT_BOTTOM);
    (lon, lat)
}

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

/// 海岸格列表（掩膜坐标 `(cx, cy)`）：陆地格且上下左右 4 邻域存在海洋（或越界）。
/// 720×284 掩膜一次性预计算并缓存（`OnceLock`），每帧只做一次投影遍历，不再做掩膜二分。
pub fn coast_cells() -> &'static [(u16, u16)] {
    static CELLS: OnceLock<Vec<(u16, u16)>> = OnceLock::new();
    CELLS.get_or_init(|| {
        let mw = world_data::MASK_W;
        let mh = world_data::MASK_H;
        let land = |cx: i32, cy: i32| -> bool {
            if cx < 0 || cy < 0 || cx >= mw as i32 || cy >= mh as i32 {
                false // 越界视为海洋
            } else {
                world_data::land_cell(cx as usize, cy as usize)
            }
        };
        let mut out = Vec::new();
        for cy in 0..mh {
            for cx in 0..mw {
                if !world_data::land_cell(cx, cy) {
                    continue;
                }
                let x = cx as i32;
                let y = cy as i32;
                if !land(x - 1, y) || !land(x + 1, y) || !land(x, y - 1) || !land(x, y + 1) {
                    out.push((cx as u16, cy as u16));
                }
            }
        }
        out
    })
}

/// 点阵点距（像素）：2560×1600 → 6；1280×800 / 1024×768 / 640×400 → 4。
#[inline]
pub fn dot_pitch(h: usize) -> usize {
    ((h as f32 / 266.0).round() as usize).clamp(4, 12)
}

/// 像素是否落在 `avoid` 矩形内（严格矩形，不加余量）。
#[inline]
fn in_avoid(avoid: Option<(i32, i32, i32, i32)>, x: i32, y: i32) -> bool {
    match avoid {
        Some((ax, ay, aw, ah)) => x >= ax && x < ax + aw && y >= ay && y < ay + ah,
        None => false,
    }
}

/// 中心 (cx, cy) 附近（±4px）是否触及挖空矩形：用于跳过整颗海岸点（点 + halo）。
#[inline]
fn near_avoid(avoid: Option<(i32, i32, i32, i32)>, cx: i32, cy: i32) -> bool {
    match avoid {
        Some((ax, ay, aw, ah)) => {
            cx >= ax - 4 && cx < ax + aw + 4 && cy >= ay - 4 && cy < ay + ah + 4
        }
        None => false,
    }
}

/// 装饰层绝不产生恰好等于 `theme::PANEL` / `theme::BORDER` 的像素
/// （抽屉未展开时「无面板实底 / 无抽屉边框」的判据）。
/// 单像素微扰 1 级，不改变视觉、不改变 0 amber / R>G>B 口径。
#[inline]
fn no_panel_color(c: &mut Canvas, x: i32, y: i32) {
    if !c.in_bounds(x, y) {
        return;
    }
    let i = (y as usize * c.w + x as usize) * 3;
    let p = [c.px[i], c.px[i + 1], c.px[i + 2]];
    if p == crate::theme::PANEL {
        c.px[i] = crate::theme::PANEL[0].saturating_add(1);
    } else if p == crate::theme::BORDER {
        c.px[i] = crate::theme::BORDER[0].saturating_add(1);
    }
}

/// 带 avoid 保护的像素写：落在挖空矩形内的像素不写。
#[inline]
fn put_guard(c: &mut Canvas, avoid: Option<(i32, i32, i32, i32)>, x: i32, y: i32, col: Rgb) {
    if !in_avoid(avoid, x, y) {
        c.put(x, y, col);
        no_panel_color(c, x, y);
    }
}

#[inline]
fn blend_guard(
    c: &mut Canvas,
    avoid: Option<(i32, i32, i32, i32)>,
    x: i32,
    y: i32,
    col: Rgb,
    alpha: u8,
) {
    if !in_avoid(avoid, x, y) {
        c.blend(x, y, col, alpha);
        no_panel_color(c, x, y);
    }
}

/// 绘制夜光海岸线世界地图背景。
/// `anim_t` 秒（海岸线 ±10% 慢呼吸 / 内陆极轻微呼吸，确定性）；
/// `avoid` = 面板/抽屉矩形 (x, y, w, h)，其内部及附近（±4px）不画点。
pub fn draw_background(c: &mut Canvas, anim_t: f64, avoid: Option<(i32, i32, i32, i32)>) {
    let w = c.w;
    let h = c.h;
    if w < 16 || h < 16 {
        return;
    }
    let t = anim_t as f32;
    let pitch = dot_pitch(h);
    let big = pitch >= 6;
    let nx = w.div_ceil(pitch);
    let ny = h.div_ceil(pitch);
    let lat_span = world_data::LAT_TOP - world_data::LAT_BOTTOM;

    // ===== 1) 内陆底纹（次要）：压暗的点阵，安静地勾出陆地剪影 =====
    for gy in 0..ny {
        let py = (gy * pitch + pitch / 2) as i32;
        if py < 0 || py >= h as i32 {
            continue;
        }
        let fy = (py as f32 + 0.5) / h as f32;
        let lat = world_data::LAT_TOP - fy * lat_span;
        if !(world_data::LAT_BOTTOM..=world_data::LAT_TOP).contains(&lat) {
            continue;
        }
        for gx in 0..nx {
            let px = (gx * pitch + pitch / 2) as i32;
            if px < 0 || px >= w as i32 {
                continue;
            }
            if near_avoid(avoid, px, py) {
                continue;
            }
            let fx = (px as f32 + 0.5) / w as f32;
            let lon = fx * 360.0 - 180.0;
            if !world_data::is_land(lon, lat) {
                continue;
            }
            let s1 = (gx as u32)
                .wrapping_mul(0x0002_69ec)
                .wrapping_add((gy as u32).wrapping_mul(0x0009_e377))
                .wrapping_add(0x1234_5678);
            let hv = hash01(s1);
            let h2 = hash01(s1 ^ 0x51ed_2701);
            let h3 = hash01(s1 ^ 0x0bad_c0de);
            let phase = TAU * (gx as f32 / nx as f32 + 0.35 * gy as f32 / ny as f32);
            // 极轻微呼吸（0.90..1.0，周期 ~13s），空间相干的行波
            let breathe = 0.90 + 0.10 * (0.5 + 0.5 * (t * 0.48 + phase).sin());
            // 压暗的内陆底纹：r 44..58、g = r-2..6、b = g-2..7（严格 R>G>B 暖灰，远暗于海岸线）
            let r = 44.0 + 14.0 * hv;
            let g = r - 2.0 - 4.0 * h2;
            let b = g - 2.0 - 5.0 * h3;
            let col: Rgb = [
                (r * breathe).round().clamp(0.0, 255.0) as u8,
                (g * breathe).round().clamp(0.0, 255.0) as u8,
                (b * breathe).round().clamp(0.0, 255.0) as u8,
            ];
            if big {
                put_guard(c, avoid, px, py, col);
                put_guard(c, avoid, px + 1, py, col);
                if hv > 0.55 {
                    put_guard(c, avoid, px, py + 1, col);
                    put_guard(c, avoid, px + 1, py + 1, col);
                }
            } else {
                put_guard(c, avoid, px, py, col);
                if hv > 0.88 {
                    put_guard(c, avoid, px + 1, py, col);
                }
            }
        }
    }

    // ===== 2) 夜光海岸线（主角）：预计算的海岸格 → 亮芯 + 提亮左上角 + 方形 halo =====
    let mw = world_data::MASK_W as f32;
    let mh = world_data::MASK_H as f32;
    let wf = w as f32;
    let hf = h as f32;
    let period = 9.0f32;
    for &(cx, cy) in coast_cells() {
        let px = (((cx as f32 + 0.5) * wf / mw).floor()) as i32;
        let py = (((cy as f32 + 0.5) * hf / mh).floor()) as i32;
        if px < -3 || py < -3 || px >= w as i32 + 3 || py >= h as i32 + 3 {
            continue;
        }
        if near_avoid(avoid, px, py) {
            continue;
        }
        // 确定性 hash：基色抖动（0.86..1.0）+ 呼吸相位时移
        let s1 = (cx as u32)
            .wrapping_mul(0x0002_69ec)
            .wrapping_add((cy as u32).wrapping_mul(0x0009_e377))
            .wrapping_add(0x7f4a_7c15);
        let hv = hash01(s1);
        let h2 = hash01(s1 ^ 0x51ed_2701);
        let h3 = hash01(s1 ^ 0x0bad_c0de);
        let phase = TAU * (cx as f32 / mw + 0.45 * cy as f32 / mh);
        let jitter = 0.86 + 0.14 * hv;
        // ±10% 慢呼吸，周期约 9s
        let breathe = 1.0 + 0.10 * (t * TAU / period + phase).sin();
        let k = jitter * breathe;
        // 基色 (152..184, 144..176, 136..168)，逐通道严格递减保证 R>G>B（暖灰白，非蓝）
        let br = 168.0 + 16.0 * hv;
        let bgc = br - 8.0 - 8.0 * h2;
        let bbc = bgc - 8.0 - 8.0 * h3;
        let col: Rgb = [
            (br * k).round().clamp(0.0, 255.0) as u8,
            (bgc * k).round().clamp(0.0, 255.0) as u8,
            (bbc * k).round().clamp(0.0, 255.0) as u8,
        ];
        // 左上 1px 提亮到约 (200,190,180) 暖白高光（同样随呼吸轻微起伏）
        let kb = breathe;
        let hot: Rgb = [
            (200.0 * kb).round().clamp(0.0, 255.0) as u8,
            (190.0 * kb).round().clamp(0.0, 255.0) as u8,
            (180.0 * kb).round().clamp(0.0, 255.0) as u8,
        ];
        // 方形 halo（半径 2；大屏 3），低 alpha 的 blend 发光
        let hr: i32 = if big { 3 } else { 2 };
        let halpha = (22.0 + 6.0 * hash01(s1 ^ 0x2545_f491)).round().clamp(18.0, 30.0) as u8;
        for dx in -hr..=hr {
            for dy in -hr..=hr {
                // 只画方形环（Chebyshev 距离 == hr），避免中心过亮成实块
                if dx.abs() == hr || dy.abs() == hr {
                    blend_guard(c, avoid, px + dx, py + dy, col, halpha);
                }
            }
        }
        // 亮芯：1280 档 2×2；2560 档 3×3（全部为小方块点，不是线段）
        let core = if big { 3 } else { 2 };
        for dy in 0..core {
            for dx in 0..core {
                put_guard(c, avoid, px + dx, py + dy, col);
            }
        }
        put_guard(c, avoid, px, py, hot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    fn count_px(c: &Canvas, f: &dyn Fn([u8; 3]) -> bool) -> usize {
        c.px.chunks_exact(3).filter(|p| f([p[0], p[1], p[2]])).count()
    }

    fn is_amber(p: [u8; 3]) -> bool {
        let tol = theme::AMBER_TOLERANCE as i32;
        let acc = theme::ACCENT;
        (p[0] as i32 - acc[0] as i32).abs() <= tol
            && (p[1] as i32 - acc[1] as i32).abs() <= tol
            && (p[2] as i32 - acc[2] as i32).abs() <= tol
    }

    #[test]
    fn mask_has_land_probes_and_open_ocean() {
        // 陆地探针（北京 / 伦敦 / 纽约 / 悉尼 / 台湾中部 / 海南）
        for (name, lon, lat) in [
            ("Beijing", 116.4f32, 39.9f32),
            ("London", -0.13, 51.51),
            ("New York", -74.01, 40.71),
            ("Sydney", 151.21, -33.87),
            ("Taiwan (central)", 120.98, 23.7),
            ("Hainan", 109.8, 19.2),
        ] {
            assert!(world_data::is_land(lon, lat), "{name} 应落在陆地掩膜内");
        }
        // 海洋探针：太平洋中部 / 大西洋中部
        for (name, lon, lat) in [("Pacific (mid)", -150.0f32, 0.0f32), ("Atlantic (mid)", -30.0, 25.0)] {
            assert!(!world_data::is_land(lon, lat), "{name} 应为海洋");
        }
        // 掩膜栅格自洽：总陆地占比在合理范围（不是全陆地/全海洋），RLE 游程数一致
        let land_cells = (0..world_data::MASK_H)
            .flat_map(|cy| (0..world_data::MASK_W).map(move |cx| (cx, cy)))
            .filter(|(cx, cy)| world_data::land_cell(*cx, *cy))
            .count();
        let ratio = land_cells as f32 / (world_data::MASK_W * world_data::MASK_H) as f32;
        assert!((0.2..0.45).contains(&ratio), "陆地占比异常: {ratio}");
        assert_eq!(world_data::RLE.len(), world_data::RUN_COUNT);
        assert_eq!(world_data::RUN_START.len(), world_data::RUN_COUNT);
        // 越界安全
        assert!(!world_data::land_cell(world_data::MASK_W, 0));
        assert!(!world_data::is_land(0.0, 89.9));
    }

    #[test]
    fn coast_cells_are_precomputed_bounded_and_on_the_rim() {
        let cells = coast_cells();
        // 海岸格数量 4200..8500（实测约 6224）
        assert!(
            (4200..8500).contains(&cells.len()),
            "海岸格数量异常: {}",
            cells.len()
        );
        // OnceLock 缓存：两次调用返回同一份（地址相同）
        assert!(std::ptr::eq(cells.as_ptr(), coast_cells().as_ptr()), "海岸格应只预计算一次");
        // 每个海岸格都是陆地格，且 4 邻域至少有一个非陆地（或越界）
        let land = |x: i32, y: i32| -> bool {
            x >= 0
                && y >= 0
                && (x as usize) < world_data::MASK_W
                && (y as usize) < world_data::MASK_H
                && world_data::land_cell(x as usize, y as usize)
        };
        for &(cx, cy) in cells {
            let (x, y) = (cx as i32, cy as i32);
            assert!(land(x, y), "海岸格 ({cx},{cy}) 应是陆地");
            assert!(
                !land(x - 1, y) || !land(x + 1, y) || !land(x, y - 1) || !land(x, y + 1),
                "海岸格 ({cx},{cy}) 应紧邻海洋/越界"
            );
        }
        // 并非所有陆地格都是海岸格（内陆底纹仍有意义）
        let land_cells = (0..world_data::MASK_H)
            .flat_map(|cy| (0..world_data::MASK_W).map(move |cx| (cx, cy)))
            .filter(|(cx, cy)| world_data::land_cell(*cx, *cy))
            .count();
        assert!(cells.len() < land_cells, "海岸格 {} 应少于陆地格 {}", cells.len(), land_cells);
    }

    #[test]
    fn background_is_bright_coast_dim_inland_deterministic_and_never_amber() {
        let mut a = Canvas::new(1280, 800);
        let mut b = Canvas::new(1280, 800);
        draw_background(&mut a, 0.0, None);
        draw_background(&mut b, 0.0, None);
        assert_eq!(a.px, b.px, "同参数背景应逐像素一致");
        // 0 amber 像素
        let amber = count_px(&a, &is_amber);
        assert_eq!(amber, 0, "夜光海岸线背景不应产生 amber 像素");
        // 全部像素：R>=G>=B（暖灰白 / 米白系，绝不偏蓝），且从不过亮（远离 FG / amber）
        for p in a.px.chunks_exact(3) {
            if [p[0], p[1], p[2]] != theme::BG {
                assert!(p[0] >= p[1] && p[1] >= p[2], "背景点应 R>=G>=B（非蓝）: {p:?}");
                assert!(p[0] > p[2], "背景点不得偏蓝（B 须低于 R）: {p:?}");
            }
            assert!(p[0] <= 225 && p[1] <= 215 && p[2] <= 205, "背景点不应过亮: {p:?}");
        }
        // 海岸线像素（亮：g ≥ 120）明显亮于内陆底纹像素（暗：g < 100）
        let bg = theme::BG;
        let mut coast_bright = 0usize;
        let mut inland_dim = 0usize;
        let mut inland_max_b = 0u8;
        let mut coast_max_g = 0u8;
        let mut coast_sum = 0u64;
        let mut inland_sum = 0u64;
        for p in a.px.chunks_exact(3) {
            let c = [p[0], p[1], p[2]];
            if c == bg {
                continue;
            }
            if c[1] >= 120 {
                coast_bright += 1;
                coast_max_g = coast_max_g.max(c[1]);
                coast_sum += c[0] as u64 + c[1] as u64 + c[2] as u64;
            } else if c[0] <= 70 && c[1] < 70 && c[2] <= 70 {
                // 内陆底纹（暖灰 r 40..58 / g 36..56 / b 32..54，含轻微呼吸后的柔光 halo）
                inland_dim += 1;
                inland_max_b = inland_max_b.max(c[2]);
                inland_sum += c[0] as u64 + c[1] as u64 + c[2] as u64;
            }
        }
        assert!(coast_bright > 4000, "1280×800 应画出海量夜光海岸像素（{coast_bright}）");
        assert!(inland_dim > 5000, "应保留内陆底纹点阵（{inland_dim}）");
        assert!(coast_max_g >= 150, "海岸线峰值应明显偏亮（max g={coast_max_g}）");
        assert!(inland_max_b <= 74, "内陆底纹应被压暗（max b={inland_max_b}）");
        let coast_avg = coast_sum as f32 / (coast_bright.max(1) * 3) as f32;
        let inland_avg = inland_sum as f32 / (inland_dim.max(1) * 3) as f32;
        assert!(
            coast_avg > inland_avg * 3.0,
            "海岸线平均亮度（{coast_avg:.1}）应明显高于内陆底纹（{inland_avg:.1}）"
        );
        // 非黑占比：约 2%..30%
        let ink = count_px(&a, &|p| {
            (p[0] as i32 - bg[0] as i32).abs() > 4
                || (p[1] as i32 - bg[1] as i32).abs() > 4
                || (p[2] as i32 - bg[2] as i32).abs() > 4
        });
        let pct = ink as f32 * 100.0 / (1280.0 * 800.0);
        assert!((2.0..30.0).contains(&pct), "背景非黑占比应合理: {pct}%");
    }

    #[test]
    fn background_respects_avoid_rect_and_breathes_with_t() {
        // 面板/抽屉矩形（含 4px 余量）内不画任何点：这些像素保持 BG
        for (w, h) in [(1280usize, 800usize), (2560, 1600)] {
            let mut c = Canvas::new(w, h);
            let avoid = (w as i32 / 8, h as i32 / 5, w as i32 / 3, h as i32 / 2);
            draw_background(&mut c, 0.0, Some(avoid));
            let bg = theme::BG;
            let mut inside_ink = 0usize;
            for y in avoid.1..avoid.1 + avoid.3 {
                for x in avoid.0..avoid.0 + avoid.2 {
                    let i = (y as usize * w + x as usize) * 3;
                    if c.px[i..i + 3] != bg {
                        inside_ink += 1;
                    }
                }
            }
            assert_eq!(inside_ink, 0, "{w}x{h} 挖空矩形内不应有任何背景像素（{inside_ink} px）");
        }
        // 呼吸：anim_t=0 与 2.0 有轻微差异（>0 且 <25% 字节）
        let mut c = Canvas::new(640, 400);
        let avoid = (220, 120, 200, 160);
        draw_background(&mut c, 0.0, Some(avoid));
        let mut c2 = Canvas::new(640, 400);
        draw_background(&mut c2, 2.0, Some(avoid));
        let diff = c.px.iter().zip(c2.px.iter()).filter(|(a, b)| a != b).count();
        assert!(diff > 0, "anim_t=0 与 2.0 背景应有呼吸差异");
        assert!(diff * 4 < c.px.len(), "背景呼吸应轻微而非整屏闪变（差异字节 {diff}）");
        // 投影：经度 -180..180 → x 0..w；纬度 84 → y≈0，-58 → y≈h
        assert_eq!(project_lonlat(-180.0, 84.0, 640, 400), (0.0, 0.0));
        let (x1, y1) = project_lonlat(180.0, -58.0, 640, 400);
        assert!((x1 - 640.0).abs() < 1e-3 && (y1 - 400.0).abs() < 1e-3);
        let (lon, lat) = unproject_lonlat(320.0, 200.0, 640, 400);
        assert!(lon.abs() < 1e-4 && (lat - 13.0).abs() < 1e-3, "中心点经度 0 / 纬度 13: {lon},{lat}");
    }
}
