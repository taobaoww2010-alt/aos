//! 内嵌点阵字形图集解析 + 文本度量/折行。
//!
//! 图集格式见 `build/real-machine/gen-desktop-font-atlas.py` 头部注释：
//!   magic "AOSFNT01" | u32 n_faces | face* | u32 blob_len | blob
//!   face   = u32 px, i32 ascent, i32 descent, i32 line_height, u32 first_cp, u32 glyph_count, glyph*
//!   glyph  = u32 cp, i32 w, i32 h, i32 advance, i32 bearing_x, i32 bearing_y, u32 offset, u32 length
//!
//! 解析对畸形数据返回 Err（不 panic）；运行期只读编译期内嵌的 `assets/atlas.bin`，
//! 不读系统字体文件、不引入字体引擎。

use std::sync::OnceLock;

pub const MAGIC: &[u8; 8] = b"AOSFNT01";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub cp: u32,
    pub w: i32,
    pub h: i32,
    pub advance: i32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub offset: usize,
    pub len: usize,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Face {
    pub px: u32,
    pub ascent: i32,
    pub descent: i32,
    pub line_height: i32,
    pub first_cp: u32,
    pub glyphs: Vec<Glyph>,
}

pub struct FontSet {
    pub faces: Vec<Face>,
    blob: &'static [u8],
}

fn rd_u32(data: &[u8], pos: &mut usize) -> Option<u32> {
    let end = pos.checked_add(4)?;
    let bytes = data.get(*pos..end)?;
    *pos = end;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn rd_i32(data: &[u8], pos: &mut usize) -> Option<i32> {
    rd_u32(data, pos).map(|v| v as i32)
}

impl FontSet {
    /// 解析图集二进制。所有偏移/长度都做边界校验，畸形数据返回 Err。
    pub fn parse(data: &'static [u8]) -> Result<FontSet, String> {
        if data.len() < 12 || &data[0..8] != MAGIC {
            return Err("atlas: bad magic".to_string());
        }
        let mut pos = 8usize;
        let n_faces = rd_u32(data, &mut pos).ok_or("atlas: truncated n_faces")? as usize;
        if n_faces == 0 || n_faces > 16 {
            return Err(format!("atlas: bad n_faces {n_faces}"));
        }
        let mut faces = Vec::with_capacity(n_faces);
        for _ in 0..n_faces {
            let px = rd_u32(data, &mut pos).ok_or("atlas: truncated face")?;
            let ascent = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let descent = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let line_height = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let first_cp = rd_u32(data, &mut pos).ok_or("atlas: truncated face")?;
            let count = rd_u32(data, &mut pos).ok_or("atlas: truncated face")? as usize;
            if count > 512 {
                return Err(format!("atlas: bad glyph count {count}"));
            }
            let mut glyphs = Vec::with_capacity(count);
            for _ in 0..count {
                let cp = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let w = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let h = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let advance = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let bearing_x = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let bearing_y = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let offset = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")? as usize;
                let len = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")? as usize;
                glyphs.push(Glyph {
                    cp,
                    w,
                    h,
                    advance,
                    bearing_x,
                    bearing_y,
                    offset,
                    len,
                });
            }
            faces.push(Face {
                px,
                ascent,
                descent,
                line_height: line_height.max(1),
                first_cp,
                glyphs,
            });
        }
        let blob_len = rd_u32(data, &mut pos).ok_or("atlas: truncated blob_len")? as usize;
        let blob = data
            .get(pos..pos.saturating_add(blob_len))
            .ok_or("atlas: truncated blob")?;
        // 校验每个字形的位图区间落在 blob 内
        for face in &faces {
            for glyph in &face.glyphs {
                let need = (glyph.w.max(0) as usize).saturating_mul(glyph.h.max(0) as usize);
                let end = glyph.offset.saturating_add(need);
                if end > blob.len() || glyph.len < need {
                    return Err(format!("atlas: glyph cp={} out of blob", glyph.cp));
                }
            }
        }
        Ok(FontSet { faces, blob })
    }

    /// 编译期内嵌图集（只解析一次）
    pub fn embedded() -> &'static FontSet {
        static CELL: OnceLock<Result<FontSet, String>> = OnceLock::new();
        let parsed = CELL.get_or_init(|| FontSet::parse(crate::atlas::ATLAS_BIN));
        match parsed {
            Ok(set) => set,
            Err(_) => {
                // 图集损坏属于构建事故：用一个空的兜底集保证不 panic（文字不显示但界面仍绘制）
                static EMPTY: OnceLock<FontSet> = OnceLock::new();
                EMPTY.get_or_init(|| FontSet {
                    faces: Vec::new(),
                    blob: &[],
                })
            }
        }
    }

    #[allow(dead_code)]
    pub fn face(&self, index: usize) -> Option<&Face> {
        self.faces.get(index)
    }

    pub fn face_index_of_px(&self, px: u32) -> usize {
        self.faces
            .iter()
            .position(|f| f.px == px)
            .unwrap_or_else(|| {
                // 取最接近的一档
                self.faces
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, f)| (f.px as i64 - px as i64).abs())
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            })
    }

    pub fn line_height(&self, face: usize) -> usize {
        self.faces
            .get(face)
            .map(|f| f.line_height.max(1) as usize)
            .unwrap_or(16)
    }

    pub fn glyph(&self, face: usize, ch: char) -> Option<&Glyph> {
        let face = self.faces.get(face)?;
        let cp = ch as u32;
        if cp < face.first_cp {
            return None;
        }
        let idx = (cp - face.first_cp) as usize;
        let glyph = face.glyphs.get(idx)?;
        if glyph.cp != cp {
            // 非连续表：线性兜底
            return face.glyphs.iter().find(|g| g.cp == cp);
        }
        Some(glyph)
    }

    /// 字形位图（w*h alpha 字节）；无位图（空格/缺失）返回空切片
    pub fn bitmap(&self, glyph: &Glyph) -> &[u8] {
        if glyph.w <= 0 || glyph.h <= 0 || glyph.len == 0 {
            return &[];
        }
        let end = glyph.offset.saturating_add(glyph.len);
        self.blob.get(glyph.offset..end).unwrap_or(&[])
    }

    /// 文本像素宽度（缺失字形回退 `?` 的 advance，再不行用半格）
    pub fn measure(&self, face: usize, text: &str) -> usize {
        let mut width = 0i64;
        for ch in text.chars() {
            let advance = self
                .glyph(face, ch)
                .or_else(|| self.glyph(face, '?'))
                .map(|g| g.advance as i64)
                .unwrap_or(8);
            width += advance.max(0);
        }
        width.max(0) as usize
    }

    /// 单字符 advance（用于光标定位）
    pub fn advance(&self, face: usize, ch: char) -> usize {
        self.glyph(face, ch)
            .or_else(|| self.glyph(face, '?'))
            .map(|g| g.advance.max(0) as usize)
            .unwrap_or(8)
    }
}

/// 按像素宽度折行（保留显式换行；超长单词按字符断开；空行保留）。
pub fn wrap_text(font: &FontSet, face: usize, text: &str, max_w: usize) -> Vec<String> {
    let max_w = max_w.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut width = 0usize;
        for ch in paragraph.chars() {
            let ch_w = font.advance(face, ch);
            if width + ch_w > max_w && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                width = 0;
            }
            line.push(ch);
            width += ch_w;
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// 截断到 max_w 像素内，超出时尾部加 `..`（用于卡片/单行列表，保证不越界）
pub fn truncate_to_width(font: &FontSet, face: usize, text: &str, max_w: usize) -> String {
    if font.measure(face, text) <= max_w {
        return text.to_string();
    }
    let ellipsis = "..";
    let ell_w = font.measure(face, ellipsis);
    if max_w <= ell_w {
        return String::new();
    }
    let budget = max_w - ell_w;
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let ch_w = font.advance(face, ch);
        if width + ch_w > budget {
            break;
        }
        out.push(ch);
        width += ch_w;
    }
    out.push_str(ellipsis);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_atlas_parses_with_four_faces() {
        let font = FontSet::embedded();
        assert_eq!(font.faces.len(), 4, "应有 14/18/26/40 四档字号");
        let px: Vec<u32> = font.faces.iter().map(|f| f.px).collect();
        assert_eq!(px, vec![14, 18, 26, 40]);
        for face in &font.faces {
            assert_eq!(face.first_cp, 32);
            assert_eq!(face.glyphs.len(), 95, "ASCII 32..=126 共 95 个字形");
            assert!(face.line_height >= face.px as i32);
        }
        // 按屏幕高度选档的映射（views::pick_faces）：1600p 档 40/26/18；窄档 26/18/14
        assert_eq!(font.faces[font.face_index_of_px(40)].px, 40);
        assert_eq!(font.faces[font.face_index_of_px(26)].px, 26);
        assert_eq!(font.faces[font.face_index_of_px(18)].px, 18);
        assert_eq!(font.faces[font.face_index_of_px(14)].px, 14);
    }

    #[test]
    fn glyphs_have_pixels_for_visible_chars_and_none_for_space() {
        let font = FontSet::embedded();
        for face in 0..font.faces.len() {
            let a = font.glyph(face, 'A').expect("A 字形");
            assert!(a.w > 0 && a.h > 0, "A 应有位图");
            let bits = font.bitmap(a);
            assert_eq!(bits.len(), (a.w * a.h) as usize);
            assert!(bits.iter().any(|&b| b > 128), "A 应含实心像素");
            let space = font.glyph(face, ' ').expect("空格字形");
            assert!(space.w == 0 && space.h == 0 && space.advance > 0);
            assert!(font.glyph(face, 'z').is_some());
        }
    }

    #[test]
    fn measure_and_wrap_respect_max_width() {
        let font = FontSet::embedded();
        let face = font.face_index_of_px(14);
        let w = font.measure(face, "HELLO");
        assert!(w > 20 && w < 80, "HELLO 宽度合理: {w}");
        let long = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 THE QUICK BROWN FOX";
        let lines = wrap_text(font, face, long, 120);
        assert!(lines.len() > 1, "长文本应折行");
        for line in &lines {
            assert!(font.measure(face, line) <= 120, "折行后行宽不超限: {line}");
        }
        // 显式换行保留空行
        let multi = wrap_text(font, face, "A\n\nB", 1000);
        assert_eq!(multi, vec!["A".to_string(), String::new(), "B".to_string()]);
        // 单词超宽按字符断开
        let hard = wrap_text(font, face, "ABCDEFGHIJKLMNOPQRSTUVWXYZ", 30);
        assert!(hard.len() >= 3);
        for line in &hard {
            assert!(font.measure(face, line) <= 30);
        }
    }

    #[test]
    fn truncate_appends_ellipsis_and_fits() {
        let font = FontSet::embedded();
        let face = font.face_index_of_px(14);
        let text = "CAP_LEASE cap=disk_free_mb rule=goal-disk-free-lt-200 actor=agent";
        let out = truncate_to_width(font, face, text, 120);
        assert!(out.ends_with(".."));
        assert!(font.measure(face, &out) <= 120);
        let short = truncate_to_width(font, face, "OK", 120);
        assert_eq!(short, "OK");
    }

    #[test]
    fn malformed_atlas_is_rejected_without_panic() {
        let bad: &'static [u8] = b"NOTMAGIC000000000000";
        assert!(FontSet::parse(bad).is_err());
        let truncated: &'static [u8] = b"AOSFNT01\x01\x00\x00\x00\x0e";
        assert!(FontSet::parse(truncated).is_err());
    }
}
