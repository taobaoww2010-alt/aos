//! READER 阅读视图的数据模型与版面几何（包 H1）：`aos-net read` 输出 → 标题/正文 → 按列宽折行 → 分页。
//!
//! 约定：
//! * 正文为 UTF-8 原文，**不折叠 ASCII**、不折叠中文；控制字符在入口剔除（保留 `\n`，其余 → 空格）。
//! * 折行按「列」：cp ≥ 0x2E80 的宽字符占 2 列、其余占 1 列；列宽 = 18px 档 `M` 的 advance；
//!   `\n` 强制换行；空行保留。
//! * 每页行数 = READER 面板正文可视行数（按 18px 档 line_height 算，至少 4 行）。
//! * 版面几何 [`ReaderGeom`] 是 views.rs 绘制与 state.rs 分页的唯一来源。

use crate::font::{char_columns, FontSet};

/// READER 面板版面几何（屏幕坐标，像素）
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)] // lh_title / lh_small 等字段供测试与后续扩展读取
pub struct ReaderGeom {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub pad: i32,
    pub inner_x: i32,
    pub inner_w: i32,
    pub title_y: i32,
    pub host_y: i32,
    pub content_x: i32,
    pub content_y: i32,
    pub content_w: i32,
    pub content_h: i32,
    pub hint_y: i32,
    pub bar_y: i32,
    pub bar_h: i32,
    pub lh_title: i32,
    pub lh_small: i32,
    pub lh_body: i32,
    pub title_face: usize,
    pub small_face: usize,
    pub body_face: usize,
    /// 每行最多字符列数（宽字符 2 列）
    pub max_cols: usize,
    /// 1 列像素宽（18px 档 `M` 的 advance）
    pub col_px: i32,
    /// 每页正文行数（≥4）
    pub lines_per_page: usize,
}

/// 计算 READER 面板几何：宽 round(0.68*w)、高 round(0.72*h)、居中
pub fn geom(w: usize, h: usize, font: &FontSet) -> ReaderGeom {
    let w = w.max(320) as i32;
    let h = h.max(240) as i32;
    let k = h as f32 / 1600.0;
    let pw = ((w as f32) * 0.68).round().max(200.0) as i32;
    let pw = pw.min(w - 16).max(120);
    let ph = ((h as f32) * 0.72).round().max(120.0) as i32;
    let ph = ph.min(h - 8).max(80);
    let x = (w - pw) / 2;
    let y = (h - ph) / 2;
    let pad = ((24.0 * k).round() as i32).max(8);
    let inner_x = x + pad;
    let inner_w = (pw - 2 * pad).max(24);
    let title_face = font.face_index_of_px(26);
    let small_face = font.face_index_of_px(14);
    let body_face = font.face_index_of_px(18);
    let lh_title = font.line_height(title_face).max(1) as i32;
    let lh_small = font.line_height(small_face).max(1) as i32;
    let lh_body = font.line_height(body_face).max(1) as i32;
    let gap = (pad / 2).max(4);
    let title_y = y + pad;
    let host_y = title_y + lh_title + gap;
    let content_y = host_y + lh_small + gap + 2;
    let hint_y = y + ph - pad - lh_small;
    let bar_h = ((3.0 * k).round() as i32).max(2);
    let bar_y = hint_y - gap - bar_h;
    let content_bottom = bar_y - gap;
    let content_h = (content_bottom - content_y).max(lh_body * 4);
    let col_px = font.advance(body_face, 'M').max(6) as i32;
    let max_cols = ((inner_w / col_px).max(8)) as usize;
    let lines_per_page = ((content_h / lh_body).max(4)) as usize;
    ReaderGeom {
        x,
        y,
        w: pw,
        h: ph,
        pad,
        inner_x,
        inner_w,
        title_y,
        host_y,
        content_x: inner_x,
        content_y,
        content_w: inner_w,
        content_h,
        hint_y,
        bar_y,
        bar_h,
        lh_title,
        lh_small,
        lh_body,
        title_face,
        small_face,
        body_face,
        max_cols,
        col_px,
        lines_per_page,
    }
}

/// 清洗 READER 文本：保留 UTF-8 可打印字符（含中文与 `\n`），其余控制字符（含 `\t`/`\r`/NUL）→ 空格
pub fn clean_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == '\n' {
            out.push('\n');
        } else if ch == '\t' || ch.is_control() {
            out.push(' ');
        } else if ch == '\u{FEFF}' {
            // 去 BOM
        } else {
            out.push(ch);
        }
    }
    out
}

/// 按列宽折行：宽字符 2 列、其余 1 列；`\n` 强制换行；空行保留
pub fn wrap_columns(text: &str, max_cols: usize) -> Vec<String> {
    let max_cols = max_cols.max(2);
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut cols = 0usize;
        for ch in para.chars() {
            let cw = char_columns(ch);
            if cols + cw > max_cols && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                cols = 0;
            }
            line.push(ch);
            cols += cw;
        }
        lines.push(line);
    }
    // 去掉尾部纯空行（正文末尾换行不占一页）
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines
}

/// READER 文档：标题 + 正文 + 折行缓存 + 分页（page 1-based；空文档 page=0, pages=1）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReaderDoc {
    pub title: String,
    pub body: String,
    pub host: String,
    pub lines: Vec<String>,
    pub lines_per_page: usize,
    pub pages: usize,
    pub page: usize,
    pub chars: usize,
    /// 文档级缺字数（包 H15）：title 按 title_face、host 按 small_face、body 按 body_face 统计
    /// 非空白字符中 `font.glyph(face, ch).is_none()` 的个数；`empty()` 为 0
    pub missing: usize,
}

impl ReaderDoc {
    pub fn empty() -> Self {
        ReaderDoc {
            pages: 1,
            page: 0,
            ..Default::default()
        }
    }

    /// 从 `aos-net read` 的输出（`<title>\n\n<body>` 或仅 `<body>`）构造文档
    pub fn from_raw(raw: &str, host: &str, w: usize, h: usize, font: &FontSet) -> Self {
        let cleaned = clean_text(raw);
        let (title, body) = split_title_body(&cleaned);
        let g = geom(w, h, font);
        let lines = wrap_columns(&body, g.max_cols);
        let chars = body.chars().count();
        let lpp = g.lines_per_page.max(1);
        let pages = if lines.is_empty() {
            1
        } else {
            (lines.len() + lpp - 1) / lpp
        };
        let page = if lines.is_empty() { 0 } else { 1 };
        // 文档级缺字数：仅统计非空白字符（排版/折行不变）
        let count_missing = |face: usize, text: &str| -> usize {
            text.chars()
                .filter(|c| !c.is_whitespace() && font.glyph(face, *c).is_none())
                .count()
        };
        let missing = count_missing(g.title_face, &title)
            + count_missing(g.small_face, host)
            + count_missing(g.body_face, &body);
        ReaderDoc {
            title,
            body,
            host: host.to_string(),
            lines,
            lines_per_page: lpp,
            pages: pages.max(1),
            page,
            chars,
            missing,
        }
    }

    /// 从 `from_page`（含，1-based）向后逐页查找 `needle`（ASCII 大小写不敏感子串；
    /// 每页文本 = 该页可见行以 `\n` 连接）。返回首个命中页号；找不到/空 needle → None。
    /// 不回绕：只查 `from_page..=pages`。
    pub fn find_page(&self, needle: &str, from_page: usize) -> Option<usize> {
        if needle.is_empty() || self.pages == 0 {
            return None;
        }
        let needle = needle.to_ascii_lowercase();
        for p in from_page..=self.pages {
            if p == 0 {
                continue;
            }
            let start = (p - 1).saturating_mul(self.lines_per_page);
            if start >= self.lines.len() {
                continue;
            }
            let end = (start + self.lines_per_page).min(self.lines.len());
            let text = self.lines[start..end].join("\n").to_ascii_lowercase();
            if text.contains(&needle) {
                return Some(p);
            }
        }
        None
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.trim().is_empty()) && self.title.trim().is_empty()
    }

    pub fn prev_page(&mut self) {
        if self.page > 1 {
            self.page -= 1;
        }
    }

    pub fn next_page(&mut self) {
        if self.pages > 0 && self.page < self.pages {
            self.page += 1;
        }
    }

    pub fn first_page(&mut self) {
        if !self.lines.is_empty() {
            self.page = 1;
        }
    }

    pub fn last_page(&mut self) {
        if !self.lines.is_empty() {
            self.page = self.pages.max(1);
        }
    }

    /// 当前页的可见行（page 1-based；空文档返回空切片）
    pub fn page_lines(&self) -> &[String] {
        if self.page == 0 || self.lines_per_page == 0 {
            return &[];
        }
        let start = (self.page - 1).saturating_mul(self.lines_per_page);
        if start >= self.lines.len() {
            return &[];
        }
        let end = (start + self.lines_per_page).min(self.lines.len());
        &self.lines[start..end]
    }

    /// 已读比例 0.0..=1.0（按页）
    pub fn progress(&self) -> f32 {
        if self.pages <= 1 || self.page == 0 {
            return if self.page == 0 { 0.0 } else { 1.0 };
        }
        (self.page as f32 / self.pages as f32).clamp(0.0, 1.0)
    }
}

/// 把 `aos-net read` 原始输出拆成 (title, body)：
/// 首个 `\n\n` 之前若是「单行非空且 ≤200 字节」则视为标题（与 aos-net 输出约定一致），否则无标题。
pub fn split_title_body(cleaned: &str) -> (String, String) {
    if let Some((first, rest)) = cleaned.split_once("\n\n") {
        let t = first.trim();
        if !t.is_empty() && !t.contains('\n') && t.len() <= 200 && !rest.trim().is_empty() {
            return (t.to_string(), rest.trim_start_matches('\n').to_string());
        }
    }
    (String::new(), cleaned.trim_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> &'static FontSet {
        FontSet::embedded()
    }

    const SAMPLE: &str = "中文标题 & 测试\n\n你好，世界\n\n第一段 & 实体 中文 解码。\n\n尾段";

    #[test]
    fn geom_fits_inside_screen_and_reserves_lines() {
        for (w, h) in [(2560usize, 1600usize), (1024, 768), (1280, 800), (640, 480)] {
            let g = geom(w, h, font());
            assert_eq!(g.w, ((w as f32) * 0.68).round() as i32, "面板宽 round(0.68*w)");
            assert_eq!(g.h, ((h as f32) * 0.72).round() as i32, "面板高 round(0.72*h)");
            assert_eq!(g.x, (w as i32 - g.w) / 2, "水平居中");
            assert_eq!(g.y, (h as i32 - g.h) / 2, "垂直居中");
            assert!(g.x >= 0 && g.y >= 0 && g.x + g.w <= w as i32 && g.y + g.h <= h as i32);
            assert!(g.lines_per_page >= 4, "{w}x{h} 每页至少 4 行: {}", g.lines_per_page);
            assert!(g.content_y > g.host_y && g.host_y > g.title_y);
            assert!(g.content_y + g.lh_body * g.lines_per_page as i32 <= g.bar_y, "正文不压进度条");
            assert!(g.max_cols >= 8);
            assert_eq!(g.body_face, font().face_index_of_px(18));
        }
        let narrow = geom(1024, 768, font());
        assert_eq!(narrow.lines_per_page, 19, "1024x768 每页 19 行（content_h 435 / lh 22）");
        assert_eq!(narrow.max_cols, 61);
        let wide = geom(2560, 1600, font());
        assert_eq!(wide.lines_per_page, 44);
    }

    #[test]
    fn from_raw_splits_title_body_and_paginates() {
        let raw = SAMPLE.repeat(30);
        let doc = ReaderDoc::from_raw(&raw, "127.0.0.1", 1024, 768, font());
        assert_eq!(doc.title, "中文标题 & 测试");
        assert!(doc.body.starts_with("你好，世界"));
        assert!(doc.host == "127.0.0.1");
        assert_eq!(doc.chars, doc.body.chars().count());
        assert_eq!(doc.lines_per_page, 19);
        assert!(doc.lines.len() > 19, "正文应超过一页: {}", doc.lines.len());
        assert!(doc.pages > 1, "应多页: {}", doc.pages);
        assert_eq!(doc.page, 1);
        assert_eq!(doc.page, 1);
        assert_eq!(doc.page_lines().len(), 19.min(doc.lines.len()));
        // 折行保宽：每行 ≤ max_cols 列（宽字符 2 列）
        let g = geom(1024, 768, font());
        for ln in &doc.lines {
            let cols: usize = ln.chars().map(char_columns).sum();
            assert!(cols <= g.max_cols, "行超宽 {cols} > {}: {ln}", g.max_cols);
        }
        // 翻页夹紧
        let mut d = doc.clone();
        d.next_page();
        assert_eq!(d.page, 2);
        d.prev_page();
        assert_eq!(d.page, 1);
        d.prev_page();
        assert_eq!(d.page, 1, "首页再 PgUp 不越界");
        d.last_page();
        assert_eq!(d.page, doc.pages);
        d.next_page();
        assert_eq!(d.page, doc.pages, "末页再 PgDn 不越界");
        d.first_page();
        assert_eq!(d.page, 1);
        assert!(doc.progress() > 0.0 && doc.progress() <= 1.0);
    }

    #[test]
    fn cjk_chars_take_two_columns_and_ascii_one() {
        let lines = wrap_columns("中中中中ABC", 5);
        // 中=2 列：中中(4)，第 3 个中放不下(6>5) → 行1 "中中"；行2 中中(4)+A(1)=5 满 → "中中A"；行3 "BC"
        assert_eq!(lines, vec!["中中".to_string(), "中中A".to_string(), "BC".to_string()]);
        let lines = wrap_columns("aaaa\n\n中", 10);
        assert_eq!(lines, vec!["aaaa".to_string(), String::new(), "中".to_string()]);
        let long = wrap_columns(&"汉字".repeat(80), 20);
        assert!(long.len() >= 10);
        for ln in &long {
            let cols: usize = ln.chars().map(char_columns).sum();
            assert!(cols <= 20, "{ln} cols={cols}");
        }
    }

    #[test]
    fn empty_or_title_only_docs_are_marked_empty() {
        let doc = ReaderDoc::empty();
        assert!(doc.is_empty());
        assert_eq!(doc.page, 0);
        assert_eq!(doc.pages, 1);
        assert!(doc.page_lines().is_empty());
        assert_eq!(doc.progress(), 0.0);
        let only_text = ReaderDoc::from_raw("纯正文一段\n\n第二段", "127.0.0.1", 1024, 768, font());
        // 首段单行 ≤200B 且后有内容 → 按约定视为标题；无空行的纯正文则无标题
        assert_eq!(only_text.title, "纯正文一段");
        let no_blank = ReaderDoc::from_raw("只有正文没有空行", "h", 1024, 768, font());
        assert_eq!(no_blank.title, "");
        assert_eq!(no_blank.body, "只有正文没有空行");
        assert_eq!(no_blank.chars, 8);
        let blank = ReaderDoc::from_raw("\n\n", "h", 1024, 768, font());
        assert!(blank.is_empty());
    }

    #[test]
    fn control_chars_are_stripped_and_newlines_kept() {
        let s = clean_text("a\u{0}b\tc\r\nd\u{1b}e\nf");
        assert_eq!(s, "a b c \nd e\nf");
        let doc = ReaderDoc::from_raw("标题\n\n正文\u{0}\u{7}内容", "h", 1024, 768, font());
        assert!(!doc.body.contains('\u{0}'));
        assert!(doc.body.contains("正文"));
        assert!(doc.body.contains("内容"));
    }

    #[test]
    fn missing_counts_glyphless_non_whitespace_chars_per_face() {
        // clean GBK 文档（含二级字「渲染」）：三处均无缺字 → missing == 0
        let clean = ReaderDoc::from_raw("渲染测试标题\n\n渲染 中文 正文内容。", "127.0.0.1", 1024, 768, font());
        assert_eq!(clean.title, "渲染测试标题");
        assert!(clean.body.contains("渲染"));
        assert_eq!(clean.missing, 0, "GB2312 二级字「渲染」在 v3 图集中有字形");
        // 含「體」（非 GB2312）→ 缺字 ≥1；空白不计
        let with_missing = ReaderDoc::from_raw("标题\n\n體 字", "127.0.0.1", 1024, 768, font());
        assert!(with_missing.missing >= 1, "「體」缺字应计入 missing: {}", with_missing.missing);
        assert_eq!(with_missing.missing, 1, "仅 1 个非空白缺字（空格不计）");
        // title/host/body 三处分别统计（host 的 14px 档无 CJK 字形 → 计入）
        let host_missing = ReaderDoc::from_raw("abc\n\n正文", "主机", 1024, 768, font());
        assert_eq!(host_missing.missing, 2, "host 的 2 个汉字在 small_face 缺字");
        let title_missing = ReaderDoc::from_raw("體龘\n\nok", "127.0.0.1", 1024, 768, font());
        assert_eq!(title_missing.missing, 2, "title 的 2 个非 GB2312 字（體/龘）缺字");
        assert_eq!(ReaderDoc::empty().missing, 0, "empty() 的 missing 为 0");
    }

    #[test]
    fn find_page_scans_forward_ascii_case_insensitive_without_wrap() {
        let font = font();
        let lpp = geom(1024, 768, font).lines_per_page;
        assert_eq!(lpp, 19, "1024x768 每页 19 行");
        // 3 页文档：每行 `rowNNN TAG-NNN marker`
        let mut parts: Vec<String> = Vec::new();
        for i in 1..=(lpp * 3) {
            parts.push(format!("row{i:03} TAG-{i:03} marker"));
        }
        let raw = parts.join("\n");
        let mut doc = ReaderDoc::from_raw(&raw, "127.0.0.1", 1024, 768, font);
        assert_eq!(doc.lines.len(), lpp * 3);
        assert_eq!(doc.pages, 3, "应 3 页");
        // 第 1 页命中（大小写不敏感）
        assert_eq!(doc.find_page("tag-001", 1), Some(1));
        assert_eq!(doc.find_page("TAG-001", 1), Some(1));
        // 第 2 页命中：TAG-020 在行 20（第 2 页首行）
        assert_eq!(doc.find_page("tag-020", 1), Some(2));
        // from_page 之后；不回绕（从第 3 页找 TAG-001 → None）
        assert_eq!(doc.find_page("tag-001", 3), None, "不回绕到前面的页");
        assert_eq!(doc.find_page("tag-039", 3), Some(3), "末页自身可命中");
        // 跨行：同页内相邻行以 \n 连接可作为子串匹配
        assert_eq!(doc.find_page("marker\nrow002", 1), Some(1), "页内行以 \n 连接");
        // 未命中 / 空 needle / from_page 越界
        assert_eq!(doc.find_page("no-such-text", 1), None);
        assert_eq!(doc.find_page("", 1), None);
        assert_eq!(doc.find_page("tag-001", doc.pages + 1), None);
        // 从当前页继续向后找
        doc.page = 2;
        assert_eq!(doc.find_page("tag-025", doc.page), Some(2));
    }
}
