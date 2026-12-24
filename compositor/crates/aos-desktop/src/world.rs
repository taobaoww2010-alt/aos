//! G3「WORLD」背景：点阵式暗尘世界地图（等距圆柱投影，仅示意性陆地轮廓）。
//!
//! - 数据：`world_data.rs`（由 `build/real-machine/gen-world-mask.py` 从 Natural Earth 1:110m land
//!   栅格化而来；Natural Earth 1:110m land 为公有领域数据，仅示意性陆地轮廓，不表示国界，
//!   不标注任何国家/地名/城市文字）。运行期不读任何文件、不访问网络/地图服务。
//! - 投影：经度 -180..180 铺满画面宽度，纬度约 +84..-58 铺满画面高度（装饰性底图，可有轻微纵向拉伸）。
//! - 画法：每个陆地格只画 1–2px 钢青/蓝灰暗点（普通约 RGB 44..68 / 56..90 / 68..116，约 22% 热点格
//!   70..90 / 84..116 / 96..128；确定性 hash 亮度差 + 随 `anim_t` 的慢呼吸），不画实心色块、
//!   不画连线/国界。始终 R<G<B 且明显暗于 FG/amber，不会产生任何 amber 像素，不污染门禁 `amber_px` 口径。
//! - 中央面板矩形附近挖空（由调用方传入 `avoid`），保证面板文字清晰。

use crate::canvas::Canvas;
use crate::theme::Rgb;
use crate::world_data;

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

/// 点阵点距（像素）：2560×1600 → 6（约 427×267 格，2× DPI 屏上视觉密度与 1280×800 的 4px 点距一致）；
/// 1280×800 / 1024×768 / 640×400 → 4。
#[inline]
pub fn dot_pitch(h: usize) -> usize {
    ((h as f32 / 266.0).round() as usize).clamp(4, 12)
}

/// 绘制世界地图点阵背景。
/// `anim_t` 秒（慢呼吸亮度调制，确定性）；`avoid` = 中央面板矩形 (x, y, w, h)，其附近（±4px）不画点。
pub fn draw_background(c: &mut Canvas, anim_t: f64, avoid: Option<(i32, i32, i32, i32)>) {
    let w = c.w;
    let h = c.h;
    if w < 16 || h < 16 {
        return;
    }
    let pitch = dot_pitch(h);
    let nx = w.div_ceil(pitch);
    let ny = h.div_ceil(pitch);
    let t = anim_t as f32;
    let lat_span = world_data::LAT_TOP - world_data::LAT_BOTTOM;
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
            if let Some((ax, ay, aw, ah)) = avoid {
                if px >= ax - 4 && px < ax + aw + 4 && py >= ay - 4 && py < ay + ah + 4 {
                    continue;
                }
            }
            let fx = (px as f32 + 0.5) / w as f32;
            let lon = fx * 360.0 - 180.0;
            if !world_data::is_land(lon, lat) {
                continue;
            }
            // 确定性 hash：亮度档位 + 呼吸相位（同一格每帧相同，仅随 anim_t 缓慢起伏）
            let s1 = (gx as u32)
                .wrapping_mul(0x0002_69ec)
                .wrapping_add((gy as u32).wrapping_mul(0x0009_e377))
                .wrapping_add(0x1234_5678);
            let hv = hash01(s1);
            let h2 = hash01(s1 ^ 0x51ed_2701);
            let h3 = hash01(s1 ^ 0x0bad_c0de);
            let phase = hash01(s1 ^ 0x9e37_79b9) * TAU;
            // 慢呼吸（0.82..1.0，周期 ~11s）；确定性 hash 亮度差 + ~22% 的「热点」陆地格更亮以出轮廓层次
            let breathe = 0.82 + 0.18 * (0.5 + 0.5 * (t * 0.55 + phase).sin());
            let hot = hash01(s1 ^ 0x2545_f491) < 0.22;
            // 钢青 / 蓝灰点阵：普通 (44..74, 58..92, 70..108)，热点 (70..96, 92..120, 106..136)；
            // 始终 R < G < B，明显暗于面板文字 FG 与环 amber，且远离 amber 参考色（±24 判定 0 像素）
            // 逐通道在上一通道基础上递增，保证每个点都严格 R < G < B
            let (br, bgc, bbc) = if hot {
                let r = 70.0 + 20.0 * hv;
                let g = r + 14.0 + 12.0 * h2;
                (r, g, g + 12.0 + 12.0 * h3)
            } else {
                let r = 44.0 + 24.0 * hv;
                let g = r + 12.0 + 10.0 * h2;
                (r, g, g + 12.0 + 14.0 * h3)
            };
            let col: Rgb = [
                (br * breathe).round().clamp(0.0, 255.0) as u8,
                (bgc * breathe).round().clamp(0.0, 255.0) as u8,
                (bbc * breathe).round().clamp(0.0, 255.0) as u8,
            ];
            if pitch >= 6 {
                // 大屏（2560×1600，2× DPI）：1–2px 点（较亮档 hv>0.55 画 2×2），保证缩略图/远看仍可辨认轮廓
                c.put(px, py, col);
                c.put(px + 1, py, col);
                if hv > 0.55 {
                    c.put(px, py + 1, col);
                    c.put(px + 1, py + 1, col);
                }
            } else {
                c.put(px, py, col);
                // 少量 2px 点增加点阵层次（仍为暗色，绝不接近 amber）
                if hv > 0.88 {
                    c.put(px + 1, py, col);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    fn count_px(c: &Canvas, f: &dyn Fn([u8; 3]) -> bool) -> usize {
        c.px.chunks_exact(3).filter(|p| f([p[0], p[1], p[2]])).count()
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
    fn background_dots_are_dark_deterministic_and_never_amber() {
        let mut a = Canvas::new(640, 400);
        let mut b = Canvas::new(640, 400);
        draw_background(&mut a, 0.0, None);
        draw_background(&mut b, 0.0, None);
        assert_eq!(a.px, b.px, "同参数背景应逐像素一致");
        // 不产生 amber 像素（amber 判定口径：与 ACCENT 每通道差 ≤ AMBER_TOLERANCE）
        let tol = theme::AMBER_TOLERANCE as i32;
        let acc = theme::ACCENT;
        let amber = count_px(&a, &|p| {
            (p[0] as i32 - acc[0] as i32).abs() <= tol
                && (p[1] as i32 - acc[1] as i32).abs() <= tol
                && (p[2] as i32 - acc[2] as i32).abs() <= tol
        });
        assert_eq!(amber, 0, "世界地图背景不应产生 amber 像素");
        // 所有像素都是钢青/蓝灰暗点：R<G<B、r ≤ 104、g ≤ 124、b ≤ 140（远低于 amber 的 255/160/40 与 FG 215+）
        for p in a.px.chunks_exact(3) {
            if [p[0], p[1], p[2]] != theme::BG {
                assert!(p[0] < p[1] && p[1] < p[2], "陆地点应为 R<G<B 钢青/蓝灰: {p:?}");
            }
            assert!(p[0] <= 104 && p[1] <= 124 && p[2] <= 140, "点阵不应过亮: {p:?}");
        }
        // 非黑占比合理：有点阵但不是实心铺满
        let bg = theme::BG;
        let ink = count_px(&a, &|p| {
            (p[0] as i32 - bg[0] as i32).abs() > 4
                || (p[1] as i32 - bg[1] as i32).abs() > 4
                || (p[2] as i32 - bg[2] as i32).abs() > 4
        });
        let pct = ink as f32 * 100.0 / (640.0 * 400.0);
        assert!((0.5..30.0).contains(&pct), "陆地点阵占比应合理（非空且非铺满）: {pct}%");
    }

    #[test]
    fn background_respects_avoid_rect_and_animates_with_t() {
        // 面板矩形内（含 4px 余量）完全不画点：这些像素保持 BG
        let mut c = Canvas::new(640, 400);
        let avoid = (220, 120, 200, 160);
        draw_background(&mut c, 0.0, Some(avoid));
        let bg = theme::BG;
        let mut inside_ink = 0usize;
        for y in avoid.1..avoid.1 + avoid.3 {
            for x in avoid.0..avoid.0 + avoid.2 {
                let i = (y as usize * 640 + x as usize) * 3;
                if c.px[i..i + 3] != bg {
                    inside_ink += 1;
                }
            }
        }
        assert_eq!(inside_ink, 0, "面板区域内不应有背景点（{inside_ink} px）");
        // 呼吸：anim_t 不同画面应缓慢变化（有像素差异，但变化很小）
        let mut c2 = Canvas::new(640, 400);
        draw_background(&mut c2, 2.0, Some(avoid));
        let diff = c.px.iter().zip(c2.px.iter()).filter(|(a, b)| a != b).count();
        assert!(diff > 0, "anim_t=0 与 2.0 背景应有呼吸差异");
        assert!(diff < c.px.len() / 4, "背景呼吸应轻微而非整屏闪变（差异字节 {diff}）");
        // 投影：经度 -180..180 → x 0..w；纬度 84 → y≈0，-58 → y≈h
        assert_eq!(project_lonlat(-180.0, 84.0, 640, 400), (0.0, 0.0));
        let (x1, y1) = project_lonlat(180.0, -58.0, 640, 400);
        assert!((x1 - 640.0).abs() < 1e-3 && (y1 - 400.0).abs() < 1e-3);
        let (lon, lat) = unproject_lonlat(320.0, 200.0, 640, 400);
        assert!(lon.abs() < 1e-4 && (lat - 13.0).abs() < 1e-3, "中心点经度 0 / 纬度 13: {lon},{lat}");
    }
}
