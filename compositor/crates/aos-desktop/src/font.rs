//! 内嵌点阵字形图集解析 + 文本度量/折行（图集格式 v2，包 H1 起含 CJK；包 H15 起 CJK 覆盖 GB2312 全部 7,445 字）。
//!
//! 图集格式见 `build/real-machine/gen-desktop-font-atlas.py` 头部注释：
//!   magic "AOSFNT02" | u32 n_faces | face* | u32 blob_len | blob
//!   face   = u32 px, u32 bpp, i32 ascent, i32 descent, i32 line_height, u32 first_cp, u32 glyph_count, glyph*
//!   glyph  = u32 cp, i32 w, i32 h, i32 advance, i32 bearing_x, i32 bearing_y, u32 offset, u32 length
//!
//! * glyphs 按 `cp` 升序（不要求连续）→ 二分查找。
//! * bpp=8：位图 `w*h` 字节（ASCII 4 档）；bpp=4：位图 `ceil(w*h/2)` 字节，高 4 bit 在前，
//!   像素值 v∈0..15 映射到 `v*17`（CJK 18/26 两档）。
//! * 同 px 的 face 可多于一个（18/26 档 = ASCII face + CJK face）；`face_index_of_px` 返回
//!   首个（ASCII）face，`glyph()` 在该 face 未命中时回退到同 px 的其它 face。
//! * 缺字（含 14/40 档的 CJK）：`missing_advance` 给 tofu 宽度（宽字符 → 可用档 CJK 全宽，
//!   无 CJK 档回退 `?` 的 advance）；渲染层画空心方框 tofu，不再画 `?`。
//!
//! 解析对畸形数据返回 Err（不 panic）；运行期只读编译期内嵌的 `assets/atlas.bin`，
//! 不读系统字体文件、不引入字体引擎。

use std::sync::OnceLock;

pub const MAGIC: &[u8; 8] = b"AOSFNT02";

/// 宽字符判据（与 reader 分页同口径）：cp ≥ 0x2E80 视为全宽（CJK 部首/汉字/全角标点等）
pub const WIDE_CP_MIN: u32 = 0x2E80;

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
    /// 位图每像素位数：8（ASCII 档）或 4（CJK 档）
    pub bpp: u8,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Face {
    pub px: u32,
    /// 位图每像素位数：8 或 4
    pub bpp: u8,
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

/// 位图字节数：bpp=8 → w*h；bpp=4 → ceil(w*h/2)
fn bitmap_bytes(bpp: u8, w: i32, h: i32) -> usize {
    let px = (w.max(0) as usize).saturating_mul(h.max(0) as usize);
    if bpp == 4 {
        (px + 1) / 2
    } else {
        px
    }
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
            let bpp_u = rd_u32(data, &mut pos).ok_or("atlas: truncated face")?;
            if bpp_u != 4 && bpp_u != 8 {
                return Err(format!("atlas: bad bpp {bpp_u}"));
            }
            let bpp = bpp_u as u8;
            let ascent = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let descent = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let line_height = rd_i32(data, &mut pos).ok_or("atlas: truncated face")?;
            let first_cp = rd_u32(data, &mut pos).ok_or("atlas: truncated face")?;
            let count = rd_u32(data, &mut pos).ok_or("atlas: truncated face")? as usize;
            if count > 8192 {
                return Err(format!("atlas: bad glyph count {count}"));
            }
            let mut glyphs = Vec::with_capacity(count);
            let mut prev_cp: Option<u32> = None;
            for _ in 0..count {
                let cp = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let w = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let h = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let advance = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let bearing_x = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let bearing_y = rd_i32(data, &mut pos).ok_or("atlas: truncated glyph")?;
                let offset = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")? as usize;
                let len = rd_u32(data, &mut pos).ok_or("atlas: truncated glyph")? as usize;
                if let Some(p) = prev_cp {
                    if cp <= p {
                        return Err("atlas: glyphs not sorted by cp".to_string());
                    }
                }
                prev_cp = Some(cp);
                glyphs.push(Glyph {
                    cp,
                    w,
                    h,
                    advance,
                    bearing_x,
                    bearing_y,
                    offset,
                    len,
                    bpp,
                });
            }
            faces.push(Face {
                px,
                bpp,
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
                let need = bitmap_bytes(glyph.bpp, glyph.w, glyph.h);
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

    /// 按 px 选档：返回首个同 px 的 face（ASCII 档；同 px 的 CJK 档由 `glyph` 回退命中）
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

    /// 在一个 face 内二分查找 cp
    fn find_in(face: &Face, cp: u32) -> Option<&Glyph> {
        match face.glyphs.binary_search_by(|g| g.cp.cmp(&cp)) {
            Ok(i) => face.glyphs.get(i),
            Err(_) => None,
        }
    }

    /// 查字形：先在指定 face 二分，未命中则回退到同 px 的其它 face（CJK 档）
    pub fn glyph(&self, face: usize, ch: char) -> Option<&Glyph> {
        let f = self.faces.get(face)?;
        let cp = ch as u32;
        if let Some(g) = Self::find_in(f, cp) {
            return Some(g);
        }
        for (i, other) in self.faces.iter().enumerate() {
            if i == face || other.px != f.px {
                continue;
            }
            if let Some(g) = Self::find_in(other, cp) {
                return Some(g);
            }
        }
        None
    }

    #[allow(dead_code)]
    pub fn has_glyph(&self, face: usize, ch: char) -> bool {
        self.glyph(face, ch).is_some()
    }

    /// 字形位图原始字节（bpp=8 为 w*h alpha；bpp=4 为打包半字节；空/缺失返回空切片）
    /// 原始位图字节（8bpp=每像素 1 字节 alpha；4bpp=每字节 2 像素，高半字节在前）
    #[allow(dead_code)]
    pub fn bitmap(&self, glyph: &Glyph) -> &[u8] {
        if glyph.w <= 0 || glyph.h <= 0 || glyph.len == 0 {
            return &[];
        }
        let end = glyph.offset.saturating_add(glyph.len);
        self.blob.get(glyph.offset..end).unwrap_or(&[])
    }

    /// 第 idx 个像素（行优先）的 alpha（0..=255）；bpp=4 时 v∈0..15 → v*17
    pub fn bitmap_alpha(&self, glyph: &Glyph, idx: usize) -> u8 {
        if glyph.w <= 0 || glyph.h <= 0 {
            return 0;
        }
        let total = (glyph.w as usize).saturating_mul(glyph.h as usize);
        if idx >= total {
            return 0;
        }
        if glyph.bpp == 4 {
            let byte_idx = idx / 2;
            let b = match self.blob.get(glyph.offset + byte_idx) {
                Some(v) => *v,
                None => return 0,
            };
            let v = if idx % 2 == 0 { b >> 4 } else { b & 0x0F };
            v.saturating_mul(17)
        } else {
            self.blob.get(glyph.offset + idx).copied().unwrap_or(0)
        }
    }

    /// 该 face 可用档的 CJK 全宽 advance（同 px 有 CJK face 时取其中的宽字形 advance）
    pub fn cjk_advance(&self, face: usize) -> Option<usize> {
        let f = self.faces.get(face)?;
        for (i, other) in self.faces.iter().enumerate() {
            if other.px != f.px {
                continue;
            }
            // 找该 face 中第一个宽字形（cp ≥ WIDE_CP_MIN）
            let idx = other
                .glyphs
                .partition_point(|g| g.cp < WIDE_CP_MIN);
            if i == face {
                // 同 face 自带宽字形（单 face 兼容形态）
                if let Some(g) = other.glyphs.get(idx) {
                    return Some(g.advance.max(0) as usize);
                }
            } else if let Some(g) = other.glyphs.get(idx) {
                return Some(g.advance.max(0) as usize);
            }
        }
        None
    }

    /// 缺字时的 advance：宽字符（≥0x2E80）→ 可用档 CJK 全宽（无 CJK 档回退 `?`）；其余 → `?`
    pub fn missing_advance(&self, face: usize, ch: char) -> usize {
        if (ch as u32) >= WIDE_CP_MIN {
            if let Some(w) = self.cjk_advance(face) {
                if w > 0 {
                    return w;
                }
            }
        }
        self.glyph(face, '?')
            .map(|g| g.advance.max(0) as usize)
            .unwrap_or(8)
    }

    /// 文本像素宽度（缺失字形用 [`FontSet::missing_advance`]）
    pub fn measure(&self, face: usize, text: &str) -> usize {
        let mut width = 0i64;
        for ch in text.chars() {
            let advance = match self.glyph(face, ch) {
                Some(g) => g.advance as i64,
                None => self.missing_advance(face, ch) as i64,
            };
            width += advance.max(0);
        }
        width.max(0) as usize
    }

    /// 单字符 advance（用于光标定位/折行）
    pub fn advance(&self, face: usize, ch: char) -> usize {
        match self.glyph(face, ch) {
            Some(g) => g.advance.max(0) as usize,
            None => self.missing_advance(face, ch),
        }
    }
}

/// 字符显示宽度（列）：宽字符 2 列、其余 1 列（控制符由调用方剔除）
pub fn char_columns(ch: char) -> usize {
    if (ch as u32) >= WIDE_CP_MIN {
        2
    } else {
        1
    }
}

/// 按像素宽度折行（保留显式换行；超长单词按字符断开；空行保留）。
/// 宽字符按全宽 advance 折行；单个宽字符超宽时仍单独占一行（不丢弃）。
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
    fn embedded_atlas_parses_v2_with_six_faces() {
        let font = FontSet::embedded();
        // 顺序：14 ASCII、18 ASCII、18 CJK、26 ASCII、26 CJK、40 ASCII
        assert_eq!(font.faces.len(), 6, "4 档 ASCII + 18/26 两档 CJK");
        let px: Vec<u32> = font.faces.iter().map(|f| f.px).collect();
        assert_eq!(px, vec![14, 18, 18, 26, 26, 40]);
        let bpp: Vec<u8> = font.faces.iter().map(|f| f.bpp).collect();
        assert_eq!(bpp, vec![8, 8, 4, 8, 4, 8]);
        for face in &font.faces {
            assert!(face.line_height >= face.px as i32 || face.bpp == 8);
            if face.bpp == 8 {
                assert_eq!(face.first_cp, 32);
                assert_eq!(face.glyphs.len(), 95, "ASCII 32..=126 共 95 个字形");
                assert_eq!(face.glyphs[0].cp, 32);
                assert_eq!(face.glyphs[94].cp, 126);
            } else {
                assert_eq!(face.glyphs.len(), 7445, "GB2312 符号区 682 + 一级汉字 3755 + 二级汉字 3008（包 H15 v3）");
                // 升序
                for w in face.glyphs.windows(2) {
                    assert!(w[0].cp < w[1].cp);
                }
            }
        }
        // 按屏幕高度选档的映射（views::pick_faces）：1600p 档 40/26/18；窄档 26/18/14
        assert_eq!(font.faces[font.face_index_of_px(40)].px, 40);
        assert_eq!(font.faces[font.face_index_of_px(26)].px, 26);
        assert_eq!(font.faces[font.face_index_of_px(26)].bpp, 8, "face_index_of_px 命中 ASCII 档");
        assert_eq!(font.faces[font.face_index_of_px(18)].px, 18);
        assert_eq!(font.faces[font.face_index_of_px(18)].bpp, 8);
        assert_eq!(font.faces[font.face_index_of_px(14)].px, 14);
    }

    #[test]
    fn atlas_size_within_budget() {
        let n = crate::atlas::ATLAS_BIN.len();
        assert!(n > 1_000_000, "图集应含 CJK 位图: {n}");
        assert!(n <= 4_600_000, "图集应 ≤4.6MB（v3 7445 CJK）: {n}");
    }

    #[test]
    fn glyphs_have_pixels_for_visible_chars_and_none_for_space() {
        let font = FontSet::embedded();
        for (face, f) in font.faces.iter().enumerate() {
            if f.bpp != 8 {
                continue;
            }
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
    fn cjk_lookup_hits_via_same_px_face_and_is_binary_search() {
        let font = FontSet::embedded();
        for px in [18u32, 26u32] {
            let face = font.face_index_of_px(px);
            assert_eq!(font.faces[face].bpp, 8);
            // 图集覆盖 GB2312 符号区 + 一级 + 二级汉字（B0A1..F7FE）：含首末边界 啊(B0A1) / 座(D7F9) 与二级字 渲、染（包 H15 v3）
            for ch in ['中', '文', '。', '，', '国', '啊', '座', '渲', '染'] {
                let g = font.glyph(face, ch).unwrap_or_else(|| panic!("{px}px 缺 {ch}"));
                assert_eq!(g.bpp, 4, "CJK 字形应为 4bpp: {ch}");
                assert!(g.w > 0 && g.h > 0, "{ch} 应有位图");
                assert_eq!(g.advance as u32, px, "CJK advance 应为全宽 px");
                assert!(font.has_glyph(face, ch));
            }
            assert_eq!(font.advance(face, '中'), px as usize);
            assert_eq!(font.measure(face, "中文"), (px * 2) as usize);
            // 非 GB2312 的繁体「體」仍缺字（tofu），18/26 两档一致
            assert!(font.glyph(face, '體').is_none(), "{px}px 「體」不应在 GB2312 图集内（应缺字）");
        }
        // 14/40 档没有 CJK 字形
        for px in [14u32, 40u32] {
            let face = font.face_index_of_px(px);
            assert!(font.glyph(face, '中').is_none(), "{px}px 不应有 CJK 字形");
            assert!(font.cjk_advance(face).is_none());
        }
    }

    #[test]
    fn four_bpp_bitmap_unpacks_high_nibble_first_times_17() {
        let font = FontSet::embedded();
        let face = font.face_index_of_px(18);
        let g = font.glyph(face, '中').expect("中");
        assert_eq!(g.bpp, 4);
        let bits = font.bitmap(g);
        let px = (g.w * g.h) as usize;
        assert_eq!(bits.len(), (px + 1) / 2, "4bpp 位图字节数 = ceil(w*h/2)");
        let mut solid = 0usize;
        for idx in 0..px {
            let a = font.bitmap_alpha(g, idx);
            assert_eq!(a % 17, 0, "4bpp 解包值必须是 17 的倍数");
            let b = bits[idx / 2];
            let v = if idx % 2 == 0 { b >> 4 } else { b & 0x0F };
            assert_eq!(a, v * 17, "高 4 bit 在前");
            if a > 128 {
                solid += 1;
            }
        }
        assert!(solid > px / 10, "中 应有可观的实心像素: {solid}/{px}");
        // 8bpp face 保持不变
        let f8 = font.face_index_of_px(26);
        let a = font.glyph(f8, 'A').expect("A");
        assert_eq!(a.bpp, 8);
        let mut any = false;
        for idx in 0..(a.w * a.h) as usize {
            if font.bitmap_alpha(a, idx) == font.bitmap(a)[idx] && font.bitmap_alpha(a, idx) > 0 {
                any = true;
            }
        }
        assert!(any);
    }

    #[test]
    fn missing_cjk_uses_tofu_advance_and_wrap_handles_wide_chars() {
        let font = FontSet::embedded();
        // 18px：中 有字形；14px：无 CJK → 宽字符 tofu advance 回退 `?`；未知 ASCII 外字符 → `?`
        let f18 = font.face_index_of_px(18);
        let f14 = font.face_index_of_px(14);
        assert_eq!(font.missing_advance(f18, '中'), 18, "宽字符 tofu 宽度 = CJK 全宽");
        assert_eq!(font.missing_advance(f18, '龘'), 18, "超出 GB2312 的汉字也用全宽 tofu");
        let q14 = font.advance(f14, '?');
        assert_eq!(font.missing_advance(f14, '中'), q14, "14px 无 CJK 档 → 回退 ? 的 advance");
        assert_eq!(font.missing_advance(f18, 'é' as char), font.advance(f18, '?'), "非宽字符缺字回退 ?");
        // 中文折行：宽字符按全宽 advance；每行不超过 max_w
        let text = "中文折行测试：一二三四五六七八九十。ABC 混合 mixed 内容。";
        let lines = wrap_text(font, f18, text, 120);
        assert!(lines.len() >= 2, "长中文应折行");
        for ln in &lines {
            assert!(font.measure(f18, ln) <= 120, "折行后行宽不超限: {ln}");
            assert!(!ln.is_empty());
        }
        // 单个宽字符超宽时仍独占一行（不丢弃）
        let tiny = wrap_text(font, f18, "中", 5);
        assert_eq!(tiny, vec!["中".to_string()]);
        assert_eq!(char_columns('中'), 2);
        assert_eq!(char_columns('A'), 1);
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
        // 多字节中文截断不 panic、不越界
        let cn = truncate_to_width(font, face, "中文标题很长很长很长很长", 60);
        assert!(font.measure(face, &cn) <= 60);
        assert!(cn.ends_with(".."));
    }

    #[test]
    fn malformed_atlas_is_rejected_without_panic() {
        let bad: &'static [u8] = b"NOTMAGIC000000000000";
        assert!(FontSet::parse(bad).is_err());
        // 旧格式 v1（AOSFNT01）明确拒绝
        let v1: &'static [u8] = b"AOSFNT01\x01\x00\x00\x00\x0e";
        assert!(FontSet::parse(v1).is_err());
        let truncated: &'static [u8] = b"AOSFNT02\x01\x00\x00\x00\x0e";
        assert!(FontSet::parse(truncated).is_err());
    }
}
