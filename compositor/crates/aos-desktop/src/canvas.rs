//! 纯软件 24-bit RGB 画布与基元（方角、1px 线、角标、alpha 字形混合）。
//!
//! 所有绘制坐标都在画布边界内裁剪（不 panic、不越界）；最终由 `fb.rs` 写入 /dev/fb0
//! 或由 `--dump` 写成 P6 PPM。

use crate::font::{truncate_to_width, FontSet};
use crate::theme::{self, Rgb};

/// 最近一帧像素统计（写入状态文件 `nonblack_pct` / `amber_px`）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub nonblack_pct: u32,
    pub amber_px: u64,
    pub nonblack_px: u64,
    pub total_px: u64,
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// 行优先 RGB24（每像素 3 字节）
    pub px: Vec<u8>,
    /// 本帧实际栅格化的 CJK 字形数（cp ≥ WIDE_CP_MIN，状态字段 reader_cjk 取自它）
    pub cjk_glyphs: u64,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        let w = w.max(1);
        let h = h.max(1);
        let mut px = vec![0u8; w * h * 3];
        let bg = theme::BG;
        for chunk in px.chunks_exact_mut(3) {
            chunk.copy_from_slice(&bg);
        }
        Canvas { w, h, px, cjk_glyphs: 0 }
    }

    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    #[inline]
    #[allow(dead_code)]
    pub fn put(&mut self, x: i32, y: i32, c: Rgb) {
        if !self.in_bounds(x, y) {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 3;
        self.px[i] = c[0];
        self.px[i + 1] = c[1];
        self.px[i + 2] = c[2];
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, alpha: u8) {
        if !self.in_bounds(x, y) || alpha == 0 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 3;
        if alpha == 255 {
            self.px[i] = c[0];
            self.px[i + 1] = c[1];
            self.px[i + 2] = c[2];
            return;
        }
        let a = alpha as u32;
        let inv = 255 - a;
        for k in 0..3 {
            let dst = self.px[i + k] as u32;
            self.px[i + k] = ((c[k] as u32 * a + dst * inv + 127) / 255) as u8;
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = ((x as i64 + w as i64).min(self.w as i64)).max(0) as usize;
        let y1 = ((y as i64 + h as i64).min(self.h as i64)).max(0) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        for yy in y0..y1 {
            let row = yy * self.w * 3;
            for xx in x0..x1 {
                let i = row + xx * 3;
                self.px[i] = c[0];
                self.px[i + 1] = c[1];
                self.px[i + 2] = c[2];
            }
        }
    }

    /// 1px 方角描边
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.fill_rect(x, y, w, 1, c);
        self.fill_rect(x, y + h - 1, w, 1, c);
        self.fill_rect(x, y, 1, h, c);
        self.fill_rect(x + w - 1, y, 1, h, c);
    }

    #[allow(dead_code)]
    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Rgb) {
        let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        self.fill_rect(a, y, b - a + 1, 1, c);
    }

    #[allow(dead_code)]
    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: Rgb) {
        let (a, b) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        self.fill_rect(x, a, 1, b - a + 1, c);
    }

    /// DECK 角标：只画四个角的短折线（选中/焦点框用）
    pub fn corner_brackets(&mut self, x: i32, y: i32, w: i32, h: i32, size: i32, c: Rgb) {
        if w <= 0 || h <= 0 || size <= 0 {
            return;
        }
        let s = size.min(w).min(h);
        // 左上
        self.fill_rect(x, y, s, 2, c);
        self.fill_rect(x, y, 2, s, c);
        // 右上
        self.fill_rect(x + w - s, y, s, 2, c);
        self.fill_rect(x + w - 2, y, 2, s, c);
        // 左下
        self.fill_rect(x, y + h - 2, s, 2, c);
        self.fill_rect(x, y + h - s, 2, s, c);
        // 右下
        self.fill_rect(x + w - s, y + h - 2, s, 2, c);
        self.fill_rect(x + w - 2, y + h - s, 2, s, c);
    }

    /// 画一个字形（按 alpha 混合；支持 8bpp 与 4bpp 位图）；`y_top` 是行顶部，字形按 bearing 落位
    pub fn draw_glyph(
        &mut self,
        font: &FontSet,
        _face: usize,
        x: i32,
        y_top: i32,
        glyph: &crate::font::Glyph,
        c: Rgb,
    ) {
        if glyph.w <= 0 || glyph.h <= 0 {
            return;
        }
        let gx = x + glyph.bearing_x;
        let gy = y_top + glyph.bearing_y;
        let mut ink = false;
        for row in 0..glyph.h {
            let py = gy + row;
            if py < 0 || py as usize >= self.h {
                continue;
            }
            for col in 0..glyph.w {
                let px = gx + col;
                if px < 0 || px as usize >= self.w {
                    continue;
                }
                let alpha = font.bitmap_alpha(glyph, (row * glyph.w + col) as usize);
                if alpha != 0 {
                    self.blend(px, py, c, alpha);
                    ink = true;
                }
            }
        }
        if ink && glyph.cp >= crate::font::WIDE_CP_MIN {
            self.cjk_glyphs = self.cjk_glyphs.saturating_add(1);
        }
    }

    /// 缺字 tofu：1px 空心方框（只画边框，不填充）
    pub fn draw_tofu(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        if w < 2 || h < 2 {
            return;
        }
        self.rect(x, y, w, h, c);
    }

    /// 从 (x, y_top) 起画一行文本，返回结束 x
    pub fn text(
        &mut self,
        font: &FontSet,
        face: usize,
        x: i32,
        y_top: i32,
        s: &str,
        c: Rgb,
    ) -> i32 {
        let mut cursor = x;
        let lh = font.line_height(face) as i32;
        for ch in s.chars() {
            if let Some(glyph) = font.glyph(face, ch) {
                self.draw_glyph(font, face, cursor, y_top, glyph, c);
                cursor += glyph.advance.max(0);
            } else {
                // 缺字（含 14/40 档的 CJK）：画空心方框 tofu，不再画 `?`
                let adv = font.missing_advance(face, ch) as i32;
                let size = (adv - 3).clamp(4, lh.max(4) - 2);
                let bx = cursor + ((adv - size) / 2).max(0);
                let by = y_top + ((lh - size) / 2).max(0);
                self.draw_tofu(bx, by, size, size, c);
                cursor += adv;
            }
        }
        cursor
    }

    /// 文本宽度（像素）
    pub fn text_width(&self, font: &FontSet, face: usize, s: &str) -> i32 {
        font.measure(face, s) as i32
    }

    /// 裁剪到 max_w 内绘制（超出时尾部 `..`），返回结束 x
    pub fn text_clipped(
        &mut self,
        font: &FontSet,
        face: usize,
        x: i32,
        y_top: i32,
        max_w: i32,
        s: &str,
        c: Rgb,
    ) -> i32 {
        if max_w <= 0 {
            return x;
        }
        let fitted = truncate_to_width(font, face, s, max_w as usize);
        self.text(font, face, x, y_top, &fitted, c)
    }

    /// 右对齐绘制（x_right 为右边界，不含），返回起始 x
    pub fn text_right(
        &mut self,
        font: &FontSet,
        face: usize,
        x_right: i32,
        y_top: i32,
        s: &str,
        c: Rgb,
    ) -> i32 {
        let w = self.text_width(font, face, s);
        let x = x_right - w;
        self.text(font, face, x, y_top, s, c);
        x
    }

    /// 以 x_center 为中心绘制，返回起始 x
    #[allow(dead_code)]
    pub fn text_centered(
        &mut self,
        font: &FontSet,
        face: usize,
        x_center: i32,
        y_top: i32,
        s: &str,
        c: Rgb,
    ) -> i32 {
        let w = self.text_width(font, face, s);
        let x = x_center - w / 2;
        self.text(font, face, x, y_top, s, c);
        x
    }

    /// 像素统计：nonblack_pct（相对深空底 #05080b，任一通道差 > 4 记非黑，取整百分比）
    /// 与 amber_px（与 #ffa028 每通道差 ≤ 24）
    pub fn stats(&self) -> FrameStats {
        let bg = theme::BG;
        let amber = theme::ACCENT;
        let tol = theme::AMBER_TOLERANCE as i32;
        let delta = theme::NONBLACK_DELTA as i32;
        let mut nonblack: u64 = 0;
        let mut amber_px: u64 = 0;
        for chunk in self.px.chunks_exact(3) {
            let (r, g, b) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32);
            if (r - bg[0] as i32).abs() > delta
                || (g - bg[1] as i32).abs() > delta
                || (b - bg[2] as i32).abs() > delta
            {
                nonblack += 1;
            }
            if (r - amber[0] as i32).abs() <= tol
                && (g - amber[1] as i32).abs() <= tol
                && (b - amber[2] as i32).abs() <= tol
            {
                amber_px += 1;
            }
        }
        let total = (self.w as u64) * (self.h as u64);
        let pct = if total == 0 {
            0
        } else {
            ((nonblack * 100 + total / 2) / total) as u32
        };
        FrameStats {
            nonblack_pct: pct,
            amber_px,
            nonblack_px: nonblack,
            total_px: total,
        }
    }

    /// 编码为 P6 PPM（header + RGB24 像素）
    pub fn to_ppm(&self) -> Vec<u8> {
        let header = format!("P6\n{} {}\n255\n", self.w, self.h);
        let mut out = Vec::with_capacity(header.len() + self.px.len());
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(&self.px);
        out
    }
}

/// 原子写文件（同目录 .tmp + rename；父目录不存在则创建）
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_clip_and_never_panic() {
        let mut c = Canvas::new(64, 48);
        // 越界绘制不 panic 且不越界
        c.fill_rect(-10, -10, 20, 20, theme::ACCENT);
        c.fill_rect(60, 44, 20, 20, theme::DANGER);
        c.rect(2, 2, 40, 30, theme::BORDER);
        c.hline(-5, 100, 10, theme::FG);
        c.vline(10, -5, 100, theme::FG);
        c.corner_brackets(5, 5, 30, 20, 6, theme::ACCENT);
        c.put(1000, 1000, theme::FG);
        assert_eq!(c.px.len(), 64 * 48 * 3);
        // 边框像素存在
        assert_eq!(&c.px[(2 * 64 + 2) * 3..(2 * 64 + 2) * 3 + 3], &theme::BORDER);
        // 角标像素存在
        assert_eq!(&c.px[(5 * 64 + 5) * 3..(5 * 64 + 5) * 3 + 3], &theme::ACCENT);
    }

    #[test]
    fn fill_rect_and_outline_geometry() {
        let mut c = Canvas::new(40, 40);
        c.fill_rect(10, 10, 10, 10, theme::FG);
        assert_eq!(c.stats().nonblack_px, 100);
        let mut d = Canvas::new(20, 20);
        d.rect(0, 0, 20, 20, theme::SUCCESS);
        // 20x20 描边 = 20*4 - 4 = 76 像素
        assert_eq!(d.stats().nonblack_px, 76);
    }

    #[test]
    fn text_renders_pixels_and_stats_detect_amber() {
        let font = FontSet::embedded();
        let face = font.face_index_of_px(26);
        let mut c = Canvas::new(400, 120);
        let before = c.stats();
        assert_eq!(before.amber_px, 0);
        assert_eq!(before.nonblack_px, 0);
        let end_x = c.text(font, face, 10, 10, "AOS // DESKTOP", theme::ACCENT);
        assert!(end_x > 10);
        let after = c.stats();
        assert!(after.nonblack_px > 500, "文字应产生非黑像素: {:?}", after);
        assert!(after.amber_px > 50, "amber 文字应被统计: {:?}", after);
        assert!(after.nonblack_pct >= 1 && after.nonblack_pct <= 100);
    }

    #[test]
    fn clipped_text_fits_and_appends_dots() {
        let font = FontSet::embedded();
        let face = font.face_index_of_px(18);
        let mut c = Canvas::new(300, 60);
        let end = c.text_clipped(font, face, 5, 5, 80, "CAP_LEASE cap=disk_free_mb rule=goal-x", theme::FG);
        assert!(end <= 5 + 80, "裁剪后不得越出 max_w: end={end}");
        assert!(end > 5);
    }

    #[test]
    fn blend_and_put_are_exact_for_opaque() {
        let mut c = Canvas::new(4, 4);
        c.put(1, 1, [1, 2, 3]);
        assert_eq!(&c.px[(4 + 1) * 3..(4 + 1) * 3 + 3], &[1, 2, 3]);
        c.blend(2, 2, [255, 255, 255], 255);
        assert_eq!(&c.px[(2 * 4 + 2) * 3..(2 * 4 + 2) * 3 + 3], &[255, 255, 255]);
        c.blend(2, 2, [0, 0, 0], 0);
        assert_eq!(&c.px[(2 * 4 + 2) * 3..(2 * 4 + 2) * 3 + 3], &[255, 255, 255]);
    }

    #[test]
    fn cjk_text_draws_glyphs_and_missing_draws_tofu() {
        let font = FontSet::embedded();
        // 26px 档：中 文 有真实字形（4bpp）→ cjk_glyphs 计数
        let f26 = font.face_index_of_px(26);
        let mut c = Canvas::new(400, 120);
        let end = c.text(font, f26, 10, 10, "中文", theme::FG);
        assert_eq!(c.cjk_glyphs, 2, "两个 CJK 字形应被栅格化");
        assert_eq!(end, 10 + 52, "全宽 advance 26*2");
        assert!(c.stats().nonblack_px > 100, "中文应产生像素");
        // 40px 档无 CJK 字形 → tofu 空心方框（不是 ? 字形）
        let f40 = font.face_index_of_px(40);
        let mut d = Canvas::new(200, 120);
        let end = d.text(font, f40, 10, 10, "中", theme::FG);
        assert!(end > 10);
        assert_eq!(d.cjk_glyphs, 0, "tofu 不算 CJK 字形");
        assert!(d.stats().nonblack_px > 20, "tofu 方框应有像素");
        // tofu 为空心：中点不填充（中心附近像素是背景）
        let mid_x = 10 + (end - 10) / 2;
        let mid_y = 10 + 24;
        let i = (mid_y as usize * 200 + mid_x as usize) * 3;
        assert_eq!(&d.px[i..i + 3], &theme::BG, "tofu 应为空心方框");
    }

    #[test]
    fn ppm_header_and_size_are_correct() {
        let c = Canvas::new(8, 6);
        let ppm = c.to_ppm();
        assert!(ppm.starts_with(b"P6\n8 6\n255\n"));
        assert_eq!(ppm.len(), b"P6\n8 6\n255\n".len() + 8 * 6 * 3);
    }
}
