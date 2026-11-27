//! 内置光标
//!
//! 合成器既要支持客户端通过 `wl_pointer.set_cursor` 自绘光标，也要在没有客户端
//! 指定时画出自己的箭头——否则纯 layer-shell 桌面（本项目的 Shell 全部如此）
//! 根本没有光标可看。这里用几何多边形现场栅格化一只 24 逻辑像素的箭头，
//! 按输出缩放倍数生成对应物理位图，不依赖任何光标主题包。

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::utils::Transform;

/// 光标的逻辑边长（物理位图 = 该值 × 缩放倍数）
pub const CURSOR_LOGICAL: i32 = 24;

/// 箭头主体轮廓（逻辑坐标，热点在左上角）
const ARROW: [(f64, f64); 7] = [
    (1.0, 1.0),
    (1.0, 18.8),
    (5.7, 14.5),
    (8.8, 22.0),
    (11.9, 20.7),
    (8.8, 13.4),
    (15.3, 13.4),
];

/// 每个像素的采样数（4×4 超采样做抗锯齿）
const SAMPLES: i32 = 4;

/// 生成内置箭头光标
///
/// 返回 Argb8888 预乘像素与位图边长（物理像素）；白色箭头配黑色描边，
/// 深浅背景下都能看清。
pub fn arrow_buffer(scale: u32) -> (MemoryRenderBuffer, i32) {
    let s = scale.max(1) as i32;
    let dim = CURSOR_LOGICAL * s;
    // 描边：以热点为中心把轮廓放大一点，铺在箭头下面
    let outline: Vec<(f64, f64)> = ARROW
        .iter()
        .map(|(x, y)| {
            let k = 1.16;
            (1.0 + (x - 1.0) * k, 1.0 + (y - 1.0) * k)
        })
        .collect();

    let mut data = vec![0u8; (dim * dim * 4) as usize];
    let total = (SAMPLES * SAMPLES) as f64;
    for py in 0..dim {
        for px in 0..dim {
            let mut covered = 0.0;
            let mut white = 0.0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f64 + (sx as f64 + 0.5) / SAMPLES as f64) / s as f64;
                    let y = (py as f64 + (sy as f64 + 0.5) / SAMPLES as f64) / s as f64;
                    if inside(&ARROW, x, y) {
                        covered += 1.0;
                        white += 1.0;
                    } else if inside(&outline, x, y) {
                        covered += 1.0;
                    }
                }
            }
            if covered == 0.0 {
                continue;
            }
            let offset = ((py * dim + px) * 4) as usize;
            // 预乘 alpha：白 = 255×覆盖，黑 = 0
            let value = (white / total * 255.0).round() as u8;
            let alpha = (covered / total * 255.0).round() as u8;
            data[offset] = value;
            data[offset + 1] = value;
            data[offset + 2] = value;
            data[offset + 3] = alpha;
        }
    }

    let buffer = MemoryRenderBuffer::from_slice(
        &data,
        Fourcc::Argb8888,
        (dim, dim),
        s,
        Transform::Normal,
        None,
    );
    (buffer, dim)
}

/// 射线法判断点是否在多边形内
fn inside(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 箭头热点（左上角）附近必须不透明，远处必须透明
    #[test]
    fn arrow_covers_tip_only() {
        let (buffer, dim) = arrow_buffer(2);
        assert_eq!(dim, CURSOR_LOGICAL * 2);
        let _ = buffer;
        assert!(inside(&ARROW, 2.0, 2.0));
        assert!(!inside(&ARROW, 22.0, 2.0));
    }
}
