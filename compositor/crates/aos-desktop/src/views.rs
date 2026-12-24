//! AOS v2.2 "WORLD" 桌面渲染：点阵世界地图背景（`world.rs`）+ 全球知识粒子流（`streams.rs`）
//! + 3D 莫比斯粒子环（`mobius.rs`）+ 居中面板（Result / Knowledge）+ 左上品牌（六边形 + AOS + 2.1.0）
//! + 右上模型/时钟 + 底部输入行 + `:help` 浮层。
//!
//! 没有顶栏页签、没有右坞卡、没有平铺面板：环是唯一常驻背景，面板浮在环心上方。
//! 布局以 2560×1600 为基准，`k = h / 1600`，另按 `s = min(h/1600, w/2560)` 缩放环半径
//! （2560×1600 → 832px，1024×768 → 333px）；字号按屏幕高度选两档（见 [`pick_faces`]）：
//!   h >= 1400（真机 2560×1600 14 寸 OLED ≈2x 缩放）→ label 18 / body 26 / hero 40
//!   h <  1400（1024×768 等）                       → label 14 / body 18 / hero 26
//! 纯 ASCII 英文大写标签（无 CJK 字形，中文回执按 `state::ascii_reply` 折叠为 `.`）。

use crate::canvas::Canvas;
use crate::font::{truncate_to_width, wrap_text, FontSet};
use crate::mobius;
use crate::state::{fmt_hms, AgentState, ChatMsg, ChatRole, Data, Lease, UiState, View};
use crate::streams;
use crate::theme::{self, Rgb};
use crate::world;

/// 左上品牌版本号（`AOS 2.1.0`）
pub const VERSION: &str = "2.1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    #[allow(dead_code)]
    pub fn inside_canvas(&self, w: usize, h: usize) -> bool {
        self.x >= 0 && self.y >= 0 && self.right() <= w as i32 && self.bottom() <= h as i32
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Faces {
    /// hero 字号：品牌 AOS、面板标题、idle hero、help 标题、大数字（1600p 档 40px / 窄档 26px）
    pub title: usize,
    /// 正文（1600p 档 26px / 窄档 18px）：结果正文、输入行、时钟
    pub body: usize,
    /// label 字号（1600p 档 18px / 窄档 14px）：YOU/RESULT 标签、模型行、明细、列表、提示
    pub small: usize,
    pub lh_title: usize,
    pub lh_body: usize,
    pub lh_small: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub k: f32,
    pub margin: i32,
    pub pad: i32,
    /// 顶部 chrome 区高度（品牌 / 模型时钟）
    pub chrome_h: i32,
    #[allow(dead_code)]
    pub input_h: i32,
    pub input: Rect,
    /// 居中面板（PANEL 实底 + 1px BORDER + 琥珀角标）
    pub panel: Rect,
    pub ring_cx: f32,
    pub ring_cy: f32,
    /// 环半径（环半径 R=1 对应的像素数）
    pub ring_r: f32,
    pub faces: Faces,
}

/// 按屏幕高度选字号档位：
///   h >= 1400 → hero 40 / body 26 / label 18
///   h <  1400 → hero 26 / body 18 / label 14
pub fn pick_faces(font: &FontSet, h: i32) -> Faces {
    let (hero_px, body_px, label_px) = if h >= 1400 {
        (40u32, 26u32, 18u32)
    } else {
        (26, 18, 14)
    };
    let title = font.face_index_of_px(hero_px);
    let body = font.face_index_of_px(body_px);
    let small = font.face_index_of_px(label_px);
    Faces {
        title,
        body,
        small,
        lh_title: font.line_height(title),
        lh_body: font.line_height(body),
        lh_small: font.line_height(small),
    }
}

pub fn compute_layout(w: usize, h: usize, font: &FontSet) -> Layout {
    let w = w.max(320) as i32;
    let h = h.max(240) as i32;
    let k = h as f32 / 1600.0;
    let faces = pick_faces(font, h);
    let margin = (32.0 * k).round().max(8.0) as i32;
    // 顶部 chrome 与底部输入行：比例高度 + 不低于字号行高 + 上下呼吸
    let chrome_h = ((64.0 * k).round() as i32)
        .max(faces.lh_title as i32 + (16.0 * k).round().max(8.0) as i32)
        .max(30);
    let input_h = ((72.0 * k).round() as i32)
        .max(faces.lh_body as i32 + (20.0 * k).round().max(8.0) as i32)
        .max(30);
    let pad = (24.0 * k).round().max(8.0) as i32;
    let input = Rect {
        x: 0,
        y: h - input_h,
        w,
        h: input_h,
    };

    // 莫比斯环：中心略偏上，半径按 min(h/1600, w/2560) 缩放
    let s = (h as f32 / 1600.0).min(w as f32 / 2560.0).clamp(0.15, 2.0);
    let ring_r = 832.0 * s;
    let ring_cx = w as f32 / 2.0;
    let ring_cy = h as f32 * 0.44;

    // 居中面板：夹在 chrome 与输入行之间，占宽 ~42%、高 ~50%
    let top = chrome_h + margin;
    let bottom = h - input_h - margin;
    let avail_h = (bottom - top).max(120);
    let max_pw = (w - 2 * margin).max(160);
    let pw = ((w as f32) * 0.42).round() as i32;
    let pw = pw.clamp(160.min(max_pw), max_pw);
    let ph = ((h as f32) * 0.50).round() as i32;
    let ph = ph.clamp(160.min(avail_h), avail_h);
    let px = (w - pw) / 2;
    let py = top + (avail_h - ph) / 2;
    let panel = Rect {
        x: px,
        y: py,
        w: pw,
        h: ph,
    };
    Layout {
        w,
        h,
        k,
        margin,
        pad,
        chrome_h,
        input_h,
        input,
        panel,
        ring_cx,
        ring_cy,
        ring_r,
        faces,
    }
}

fn line_h(l: &Layout, face: usize) -> i32 {
    if face == l.faces.title {
        l.faces.lh_title as i32
    } else if face == l.faces.body {
        l.faces.lh_body as i32
    } else {
        l.faces.lh_small as i32
    }
}

// ===== 顶部 chrome：左上品牌 + 右上模型/时钟 =====

/// 左上：六边形 AOS 标记 + `AOS`(amber) + `2.1.0`(muted)
fn draw_brand(c: &mut Canvas, font: &FontSet, l: &Layout) {
    let cy = l.chrome_h as f32 / 2.0;
    let r = ((l.chrome_h as f32) * 0.36).max(10.0);
    let cx = l.margin as f32 + r;
    let thick = if l.k >= 0.6 { 2 } else { 1 };
    let mut pts = [(0i32, 0i32); 6];
    for (i, p) in pts.iter_mut().enumerate() {
        let ang = (-90.0f32 + 60.0 * i as f32).to_radians();
        *p = (
            (cx + r * ang.cos()).round() as i32,
            (cy + r * ang.sin()).round() as i32,
        );
    }
    for i in 0..6 {
        let a = pts[i];
        let b = pts[(i + 1) % 6];
        mobius::draw_thick_line(c, a.0, a.1, b.0, b.1, thick, theme::ACCENT);
    }
    // 六边形中心 A
    let a_w = font.measure(l.faces.small, "A") as i32;
    let a_x = cx.round() as i32 - a_w / 2;
    let a_y = cy.round() as i32 - l.faces.lh_small as i32 / 2;
    c.text(font, l.faces.small, a_x, a_y, "A", theme::ACCENT_STRONG);
    // AOS + 版本号
    let tx = cx.round() as i32 + r.round() as i32 + (l.pad / 2).max(4);
    let ty = cy.round() as i32 - l.faces.lh_title as i32 / 2;
    let end = c.text(font, l.faces.title, tx, ty, "AOS", theme::ACCENT);
    let vx = end + (l.pad / 2).max(3);
    let vy = ty + l.faces.lh_title as i32 - l.faces.lh_small as i32;
    c.text(font, l.faces.small, vx, vy, VERSION, theme::MUTED);
}

/// 右上：`provider/model [state]`（state 用 `theme::state_color`）+ `HH:MM:SS`(fg)
fn draw_model_clock(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let xr = l.w - l.margin;
    let total_h = l.faces.lh_small as i32 + l.faces.lh_body as i32;
    let y0 = ((l.chrome_h - total_h) / 2).max(0);

    // 模型行（small）
    let avail_w = (l.w - 2 * l.margin).max(40);
    match &ui.model {
        Some(m) => {
            let mp = format!("{}/{}", m.provider, m.model);
            let st = if m.state.is_empty() {
                ui.agent_state.name().to_string()
            } else {
                m.state.to_lowercase()
            };
            let suffix = format!(" [{st}]");
            let st_w = font.measure(l.faces.small, &suffix) as i32;
            let mp_w = font.measure(l.faces.small, &mp) as i32;
            if mp_w + st_w <= avail_w {
                let sx = xr - st_w;
                c.text(font, l.faces.small, sx - mp_w, y0, &mp, theme::MUTED);
                c.text(font, l.faces.small, sx, y0, &suffix, theme::state_color(&st));
            } else {
                let full = format!("{mp}{suffix}");
                let fitted = truncate_to_width(font, l.faces.small, &full, avail_w as usize);
                let fw = font.measure(l.faces.small, &fitted) as i32;
                c.text(
                    font,
                    l.faces.small,
                    (xr - fw).max(l.margin),
                    y0,
                    &fitted,
                    theme::MUTED,
                );
            }
        }
        None => {
            c.text_right(font, l.faces.small, xr, y0, "MODEL N/A", theme::MUTED);
        }
    }

    // 时钟行（body，FG）
    let clock = fmt_hms(ui.now);
    c.text_right(
        font,
        l.faces.body,
        xr,
        y0 + l.faces.lh_small as i32,
        &clock,
        theme::FG,
    );
}

// ===== 居中面板：底 + 边框 + 角标 =====

fn draw_panel_frame(c: &mut Canvas, l: &Layout) -> Rect {
    let p = l.panel;
    c.fill_rect(p.x, p.y, p.w, p.h, theme::PANEL);
    c.rect(p.x, p.y, p.w, p.h, theme::BORDER);
    let cs = ((18.0 * l.k).round() as i32).max(8);
    c.corner_brackets(p.x, p.y, p.w, p.h, cs, theme::ACCENT);
    Rect {
        x: p.x + l.pad,
        y: p.y + l.pad,
        w: (p.w - 2 * l.pad).max(16),
        h: (p.h - 2 * l.pad).max(16),
    }
}

/// 按词折行（比 `wrap_text` 的逐字符断行更可读）：保留显式换行；贪心装词，词间一个空格；
/// 单个词超过 max_w 时退回逐字符断开。任何一行的像素宽都 ≤ max_w。
fn wrap_words(font: &FontSet, face: usize, text: &str, max_w: usize) -> Vec<String> {
    let max_w = max_w.max(1);
    let space_w = font.advance(face, ' ');
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let words: Vec<&str> = para.split_whitespace().collect();
        if words.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for word in words {
            let ww = font.measure(face, word);
            if !cur.is_empty() && cur_w + space_w + ww <= max_w {
                cur.push(' ');
                cur.push_str(word);
                cur_w += space_w + ww;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            if ww <= max_w {
                cur.push_str(word);
                cur_w = ww;
            } else {
                // 超长词：按字符断开，最后一段留在当前行
                let parts = wrap_text(font, face, word, max_w);
                let n = parts.len();
                for (i, p) in parts.into_iter().enumerate() {
                    if i + 1 == n {
                        cur_w = font.measure(face, &p);
                        cur = p;
                    } else {
                        lines.push(p);
                    }
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// 面板内一行：正文（左，可裁剪）+ 可选右对齐附注
struct RLine {
    face: usize,
    text: String,
    color: Rgb,
    right: Option<(String, Rgb)>,
}

impl RLine {
    fn simple(face: usize, text: impl Into<String>, color: Rgb) -> Self {
        RLine {
            face,
            text: text.into(),
            color,
            right: None,
        }
    }
    fn blank(face: usize) -> Self {
        RLine::simple(face, String::new(), theme::MUTED)
    }
}

fn draw_rline(c: &mut Canvas, font: &FontSet, l: &Layout, inner: &Rect, ln: &RLine, y: i32) {
    let lh = line_h(l, ln.face);
    if y < inner.y || y + lh > inner.y + inner.h {
        return;
    }
    let mut left_w = inner.w;
    if let Some((rtxt, rc)) = &ln.right {
        let rw = font.measure(ln.face, rtxt) as i32;
        let rx = (inner.x + inner.w - rw).max(inner.x);
        if rw <= inner.w {
            c.text(font, ln.face, rx, y, rtxt, *rc);
        } else {
            c.text_clipped(font, ln.face, inner.x, y, inner.w, rtxt, *rc);
        }
        left_w = (rx - inner.x - l.pad / 2).max(0);
    }
    if !ln.text.is_empty() && left_w > 0 {
        c.text_clipped(font, ln.face, inner.x, y, left_w, &ln.text, ln.color);
    }
}

// ===== Result 视图 =====

struct Round {
    you: Option<String>,
    results: Vec<String>,
}

/// 把 chat 切成轮次：`You` 开新轮；`Aos` 归入最后一轮（没有轮则建无 YOU 的轮）；`System` 丢弃。
fn build_rounds(chat: &[ChatMsg]) -> Vec<Round> {
    let mut rounds: Vec<Round> = Vec::new();
    for m in chat {
        match m.role {
            ChatRole::System => {}
            ChatRole::You => rounds.push(Round {
                you: Some(m.text.clone()),
                results: Vec::new(),
            }),
            ChatRole::Aos => {
                if let Some(last) = rounds.last_mut() {
                    last.results.push(m.text.clone());
                } else {
                    rounds.push(Round {
                        you: None,
                        results: vec![m.text.clone()],
                    });
                }
            }
        }
    }
    rounds
}

/// 结果流 → 渲染行（YOU 小字 + 输入最多 2 行 muted；每条结果带 `RESULT` 标签 + 折行正文 FG；
/// 最后一轮在 `thinking` 时右列显示 `WORKING`）。
fn build_result_lines(font: &FontSet, l: &Layout, ui: &UiState, inner_w: i32) -> Vec<RLine> {
    let rounds = build_rounds(&ui.chat);
    let mut out: Vec<RLine> = Vec::new();
    let thinking = ui.agent_state == AgentState::Thinking;
    let max_w = inner_w.max(40) as usize;
    let n_rounds = rounds.len();
    for (ri, r) in rounds.iter().enumerate() {
        let last = ri + 1 == n_rounds;
        if let Some(you) = &r.you {
            out.push(RLine::simple(l.faces.small, "YOU", theme::ACCENT_STRONG));
            let mut lines = wrap_words(font, l.faces.body, you.trim(), max_w);
            if lines.len() > 2 {
                let second = format!("{}...", lines[1].trim_end());
                lines.truncate(2);
                lines[1] = truncate_to_width(font, l.faces.body, &second, max_w);
            }
            for ln in lines {
                out.push(RLine::simple(l.faces.body, ln, theme::MUTED));
            }
            out.push(RLine::blank(l.faces.small));
        }
        for (k, res) in r.results.iter().enumerate() {
            let mut rl = RLine::simple(l.faces.small, "RESULT", theme::ACCENT);
            if last && thinking && k + 1 == r.results.len() {
                rl.right = Some(("WORKING".to_string(), theme::ACCENT_STRONG));
            }
            out.push(rl);
            for ln in wrap_words(font, l.faces.body, res.trim(), max_w) {
                out.push(RLine::simple(l.faces.body, ln, theme::FG));
            }
            out.push(RLine::blank(l.faces.small));
        }
        if last && thinking && r.results.is_empty() {
            let mut rl = RLine::simple(l.faces.small, "RESULT", theme::ACCENT);
            rl.right = Some(("WORKING".to_string(), theme::ACCENT_STRONG));
            out.push(rl);
        }
    }
    // 去掉尾部空白行（贴底更紧凑）
    while let Some(last) = out.last() {
        if last.text.is_empty() && last.right.is_none() {
            out.pop();
        } else {
            break;
        }
    }
    out
}

fn draw_idle_hero(c: &mut Canvas, font: &FontSet, l: &Layout, inner: &Rect) {
    let max_w = (inner.w - l.pad).max(40) as usize;
    const HERO: &str = "WHAT DO YOU WANT TO GET DONE?";
    const SUB: &str = "ASK FOR A RESULT. AOS HANDLES THE REST.";
    // 窄屏（1024×768）下 hero 降一档（26 → 18px）保持单行居中；副句随之降到 label，层级不变
    let hero_face = if font.measure(l.faces.title, HERO) <= max_w {
        l.faces.title
    } else {
        l.faces.body
    };
    let sub_face = if hero_face == l.faces.title {
        l.faces.body
    } else {
        l.faces.small
    };
    let hero = wrap_words(font, hero_face, HERO, max_w);
    let sub = wrap_words(font, sub_face, SUB, max_w);
    let gap = l.pad;
    let bar_h = ((3.0 * l.k).round() as i32).max(2);
    let hero_lh = line_h(l, hero_face);
    let sub_lh = line_h(l, sub_face);
    let total = hero.len() as i32 * hero_lh + gap + bar_h + gap + sub.len() as i32 * sub_lh;
    let mut y = inner.y + (inner.h - total).max(0) / 2;
    for ln in &hero {
        let w = font.measure(hero_face, ln) as i32;
        let x = inner.x + (inner.w - w).max(0) / 2;
        c.text(font, hero_face, x, y, ln, theme::ACCENT_STRONG);
        y += hero_lh;
    }
    y += gap;
    let bw = ((inner.w as f32) * 0.16).round().max(40.0) as i32;
    let bw = bw.min(inner.w);
    let bx = inner.x + (inner.w - bw) / 2;
    c.fill_rect(bx, y, bw, bar_h, theme::ACCENT);
    y += bar_h + gap;
    for ln in &sub {
        let w = font.measure(sub_face, ln) as i32;
        let x = inner.x + (inner.w - w).max(0) / 2;
        c.text(font, sub_face, x, y, ln, theme::MUTED);
        y += sub_lh;
    }
}

fn draw_result_view(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &mut UiState) {
    let inner = draw_panel_frame(c, l);
    let v = View::Result.index();
    let rounds = build_rounds(&ui.chat);
    if rounds.is_empty() {
        draw_idle_hero(c, font, l, &inner);
        ui.scroll[v] = 0;
        return;
    }
    let lines = build_result_lines(font, l, ui, inner.w);
    // 以「行」为单位从底部向上取可见窗：scroll = 距底部的行数
    let calc = |scroll: usize| -> (usize, usize) {
        let mut used = 0i32;
        let mut skip = scroll;
        let mut end = lines.len();
        let mut i = lines.len();
        while i > 0 {
            i -= 1;
            let h = line_h(l, lines[i].face);
            if skip > 0 {
                skip -= 1;
                end = i;
                continue;
            }
            if used + h > inner.h {
                i += 1;
                break;
            }
            used += h;
        }
        (i, end)
    };
    let max_scroll = calc(0).0;
    let s = ui.scroll[v].min(max_scroll);
    ui.scroll[v] = s;
    let (start, end) = calc(s);
    let mut y = inner.y;
    for ln in &lines[start..end] {
        draw_rline(c, font, l, &inner, ln, y);
        y += line_h(l, ln.face);
    }
    if s > 0 {
        let hint = format!("SCROLL +{s}  PGDN BACK TO LATEST");
        let hy = (l.panel.y - l.faces.lh_small as i32 - (l.pad / 2).max(2)).max(2);
        c.text_right(
            font,
            l.faces.small,
            l.panel.right() - l.pad,
            hy,
            &hint,
            theme::GHOST,
        );
    }
}

// ===== Knowledge 视图 =====

fn skill_status_color(status_lower: &str) -> Rgb {
    match status_lower {
        "active" => theme::SUCCESS,
        "draft" => theme::WARNING,
        "retired" => theme::DANGER,
        _ => theme::MUTED,
    }
}

fn cap_status(name: &str, available: bool, leases: &[Lease]) -> (&'static str, Rgb) {
    if !available {
        return ("UNAVAILABLE", theme::GHOST);
    }
    if leases.iter().any(|x| x.cap == name) {
        return ("LEASED", theme::ACCENT);
    }
    ("AVAILABLE", theme::SUCCESS)
}

/// 明细六项：(标签, 值文本)
fn knowledge_detail_pairs(d: &Data) -> [(&'static str, String); 6] {
    [
        ("EXPERIENCES", d.experiences.to_string()),
        (
            "SKILLS",
            format!("{} ({} APPROVED)", d.skills.len(), d.skills_approved),
        ),
        (
            "CAPABILITIES",
            format!("{}/{}", d.manifest_available, d.manifest_total),
        ),
        ("LEASES", d.leases.len().to_string()),
        ("GOALS", d.rules.len().to_string()),
        ("MEMORY", d.ledger_rows.to_string()),
    ]
}

fn is_all_empty(d: &Data) -> bool {
    d.experiences == 0
        && d.skills.is_empty()
        && d.manifest.is_empty()
        && d.leases.is_empty()
        && d.rules.is_empty()
        && d.ledger_rows == 0
}

/// 知识能力下半区列表：`SKILLS`（name + active/draft/retired）+ `CAPABILITIES`
/// （manifest name + AVAILABLE/LEASED/UNAVAILABLE）；空则 `:: none`。不打印任何原始 TSV/JSON。
fn build_knowledge_lines(l: &Layout, d: &Data) -> Vec<RLine> {
    let mut out: Vec<RLine> = Vec::new();
    if is_all_empty(d) {
        out.push(RLine::simple(l.faces.body, "NO DATA YET", theme::MUTED));
    }
    out.push(RLine::simple(
        l.faces.small,
        format!("SKILLS  ({})", d.skills.len()),
        theme::ACCENT,
    ));
    if d.skills.is_empty() {
        out.push(RLine::simple(l.faces.small, "  :: none", theme::MUTED));
    } else {
        for s in &d.skills {
            let st = if s.status.is_empty() {
                "unknown".to_string()
            } else {
                s.status.to_lowercase()
            };
            let mut rl = RLine::simple(l.faces.small, s.name.clone(), theme::FG);
            rl.right = Some((st.clone(), skill_status_color(&st)));
            out.push(rl);
        }
    }
    out.push(RLine::blank(l.faces.small));
    out.push(RLine::simple(
        l.faces.small,
        format!(
            "CAPABILITIES  ({}/{})",
            d.manifest_available, d.manifest_total
        ),
        theme::ACCENT,
    ));
    if d.manifest.is_empty() {
        out.push(RLine::simple(l.faces.small, "  :: none", theme::MUTED));
    } else {
        for m in &d.manifest {
            let (word, col) = cap_status(&m.name, m.available, &d.leases);
            let mut rl = RLine::simple(
                l.faces.small,
                m.name.clone(),
                if m.available { theme::FG } else { theme::MUTED },
            );
            rl.right = Some((word.to_string(), col));
            out.push(rl);
        }
    }
    out
}

fn draw_knowledge_view(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &mut UiState) {
    let inner = draw_panel_frame(c, l);
    let v = View::Knowledge.index();
    let new_scroll;
    {
        let d = &ui.data;
        let small = l.faces.small;
        let gap = l.pad;
        let half_gap = (gap / 2).max(4);
        let lh_s = l.faces.lh_small as i32;
        let mut y = inner.y;

        // 标题
        c.text_clipped(
            font,
            l.faces.title,
            inner.x,
            y,
            inner.w,
            "KNOWLEDGE & CAPABILITY",
            theme::ACCENT,
        );
        y += l.faces.lh_title as i32 + half_gap;

        // 大数字：KNOWLEDGE = experiences + skills_total；CAPABILITY = available/total
        let col_w = inner.w / 2;
        let lx = inner.x;
        let rx = inner.x + col_w;
        let know_txt = d.knowledge_total().to_string();
        let cap_txt = format!("{}/{}", d.manifest_available, d.manifest_total);
        c.text_clipped(font, small, lx, y, col_w - half_gap, "KNOWLEDGE", theme::MUTED);
        c.text_clipped(font, small, rx, y, inner.right() - rx, "CAPABILITY", theme::MUTED);
        y += lh_s;
        c.text_clipped(
            font,
            l.faces.title,
            lx,
            y,
            col_w - half_gap,
            &know_txt,
            theme::ACCENT_STRONG,
        );
        c.text_clipped(
            font,
            l.faces.title,
            rx,
            y,
            inner.right() - rx,
            &cap_txt,
            theme::ACCENT,
        );
        y += l.faces.lh_title as i32 + half_gap;

        // 分隔线
        if y + 1 <= inner.bottom() {
            c.fill_rect(inner.x, y, inner.w, 1, theme::LINE_HOT);
        }
        y += 1 + half_gap;

        // 明细六项：放得下两列（3 行×2 列），否则单列 6 行
        let pairs = knowledge_detail_pairs(d);
        let label_w = pairs
            .iter()
            .map(|(k, _)| font.measure(small, k) as i32)
            .max()
            .unwrap_or(0);
        let val_w = pairs
            .iter()
            .map(|(_, val)| font.measure(small, val) as i32)
            .max()
            .unwrap_or(0);
        let two_col = inner.w >= 2 * (label_w + gap + val_w);
        let rows_per_col = if two_col { 3 } else { 6 };
        for (i, (label, value)) in pairs.iter().enumerate() {
            let (col, row) = if two_col { (i / 3, i % 3) } else { (0, i) };
            let (x0, w_col) = if two_col && col == 1 {
                (rx, inner.right() - rx)
            } else if two_col {
                (lx, col_w)
            } else {
                (lx, inner.w)
            };
            let yy = y + row as i32 * lh_s;
            if yy + lh_s > inner.bottom() {
                continue;
            }
            c.text_clipped(
                font,
                small,
                x0,
                yy,
                (label_w + 2).min(w_col),
                label,
                theme::MUTED,
            );
            let vx = x0 + label_w + gap;
            c.text_clipped(font, small, vx, yy, (x0 + w_col - vx).max(0), value, theme::FG);
        }
        y += rows_per_col as i32 * lh_s + half_gap;

        // 列表（按 label 行高滚动）
        let avail_h = inner.bottom() - y;
        if avail_h < lh_s {
            new_scroll = 0;
        } else {
            let lines = build_knowledge_lines(l, d);
            let avail_rows = (avail_h / lh_s) as usize;
            let total = lines.len();
            let need_scroll = total > avail_rows;
            let vis_rows = if need_scroll {
                avail_rows.saturating_sub(1)
            } else {
                avail_rows
            }
            .max(1);
            let max_start = total.saturating_sub(vis_rows);
            let start = ui.scroll[v].min(max_start);
            let mut yy = y;
            for ln in lines.iter().skip(start).take(vis_rows) {
                if yy + lh_s > inner.bottom() {
                    break;
                }
                draw_rline(c, font, l, &inner, ln, yy);
                yy += lh_s;
            }
            if need_scroll {
                let ind = format!(
                    "{}-{}/{}  PGUP/PGDN",
                    start + 1,
                    (start + vis_rows).min(total),
                    total
                );
                c.text_right(
                    font,
                    small,
                    inner.right(),
                    inner.bottom() - lh_s,
                    &ind,
                    theme::GHOST,
                );
            }
            new_scroll = start;
        }
    }
    ui.scroll[v] = new_scroll;
}

// ===== 底部输入行 + note =====

/// 从尾部截取能在 max_w 内放下的文本（长输入时保留光标附近内容）
fn tail_fit(font: &FontSet, face: usize, text: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    if font.measure(face, text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut w = 0usize;
    for ch in chars.into_iter().rev() {
        let cw = font.advance(face, ch);
        if w + cw > max_w {
            break;
        }
        w += cw;
        out.insert(0, ch);
    }
    out
}

fn draw_note(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let Some(note) = &ui.note else { return };
    let small = l.faces.small;
    let lh = l.faces.lh_small as i32;
    let vp = ((8.0 * l.k).round() as i32).max(4);
    let nh = lh + 2 * vp;
    let max_bw = ((l.w as f32) * 0.8) as i32;
    let max_tw = (max_bw - l.pad * 2 - 6 - l.margin).max(40) as usize;
    let fitted = truncate_to_width(font, small, note, max_tw);
    let tw = font.measure(small, &fitted) as i32;
    let bw = (tw + l.pad * 2 + 6).clamp(60, max_bw);
    let ny = (l.input.y - nh - 4).max(l.chrome_h + 2);
    let nx = l.margin;
    c.fill_rect(nx, ny, bw, nh, theme::PANEL);
    c.rect(nx, ny, bw, nh, theme::BORDER);
    c.fill_rect(nx, ny, 3, nh, theme::ACCENT);
    c.text_clipped(
        font,
        small,
        nx + l.pad + 3,
        ny + (nh - lh) / 2,
        bw - l.pad - 6,
        &fitted,
        theme::WARNING,
    );
}

fn draw_input(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let r = l.input;
    c.fill_rect(r.x, r.y, r.w, r.h, theme::PANEL);
    c.fill_rect(r.x, r.y, r.w, 1, theme::BORDER);
    let body = l.faces.body;
    let small = l.faces.small;
    let lh = l.faces.lh_body as i32;
    let ty = r.y + (r.h - lh).max(0) / 2;

    // 右侧提示
    let hint = if ui.help_open {
        "ESC CLOSE HELP"
    } else {
        "ENTER SEND  F1 RESULT  F2 KNOWLEDGE  F10 QUIT"
    };
    let hint_w = font.measure(small, hint) as i32;
    let hint_x = r.right() - l.margin - hint_w;
    let hy = ty + (lh - l.faces.lh_small as i32) / 2;

    // 提示符 + 输入 + 光标
    let end = c.text(font, body, l.margin, ty, "aos>", theme::ACCENT);
    let gap_w = (font.measure(body, " ").max(4)) as i32;
    let x0 = end + gap_w;
    let input_right = (hint_x - l.pad).max(x0 + 4);
    let avail_w = (input_right - x0).max(0) as usize;
    let shown = tail_fit(font, body, &ui.input, avail_w);
    let end_x = c.text(font, body, x0, ty, &shown, theme::FG);
    let cw = (font.measure(body, "M") / 2).max(4) as i32;
    let ch = (lh - 4).max(4);
    let cls_x = end_x + 1;
    let cls_y = ty + 2;
    if cls_x + cw <= input_right.max(0) + l.pad {
        c.fill_rect(cls_x, cls_y, cw, ch, theme::ACCENT);
    }

    if hint_x > l.margin {
        // 输入为空或光标未顶到提示区时才绘制提示，避免重叠
        let cursor_end = (cls_x + cw).min(input_right + l.pad);
        if cursor_end + l.pad <= hint_x || ui.input.is_empty() {
            let hx = hint_x.max(l.margin);
            c.text_clipped(font, small, hx, hy, r.right() - l.margin - hx, hint, theme::GHOST);
        }
    }
}

// ===== :help 浮层 =====

pub fn help_rect(l: &Layout) -> Rect {
    let hw = ((l.w as f32) * 0.66).round() as i32;
    let hh = ((l.h as f32) * 0.70).round() as i32;
    Rect {
        x: (l.w - hw) / 2,
        y: (l.h - hh) / 2,
        w: hw,
        h: hh,
    }
}

fn draw_help(c: &mut Canvas, font: &FontSet, l: &Layout) {
    let hr = help_rect(l);
    c.fill_rect(hr.x, hr.y, hr.w, hr.h, theme::PANEL_RAISED);
    c.rect(hr.x, hr.y, hr.w, hr.h, theme::ACCENT);
    let cs = ((18.0 * l.k).round() as i32).max(8);
    c.corner_brackets(hr.x, hr.y, hr.w, hr.h, cs, theme::ACCENT);
    let pad = l.pad;
    let inner = Rect {
        x: hr.x + pad,
        y: hr.y + pad,
        w: hr.w - 2 * pad,
        h: hr.h - 2 * pad,
    };

    // (左列, 右列, 是否小节标题)
    let rows: Vec<(&str, &str, bool)> = vec![
        ("KEYS", "", true),
        ("F1", "RESULT", false),
        ("F2", "KNOWLEDGE & CAPABILITY", false),
        ("PGUP / PGDN", "SCROLL", false),
        ("UP / DOWN", "HISTORY", false),
        ("ENTER", "SEND", false),
        ("ESC", "CLOSE HELP / CLEAR INPUT", false),
        ("F10", "QUIT", false),
        ("", "", false),
        ("COMMANDS", "", true),
        (":knowledge  :caps  :mind", "OPEN KNOWLEDGE & CAPABILITY", false),
        (":result  :chat  :home", "BACK TO RESULTS", false),
        (":help  :h  :?", "THIS HELP", false),
        (":quit  :q", "QUIT", false),
        ("", "", false),
        ("", "ANY OTHER TEXT IS SENT TO AOS AS A PROMPT.", false),
    ];

    // 标题
    c.text_clipped(
        font,
        l.faces.title,
        inner.x,
        inner.y,
        inner.w,
        "COMMANDS & KEYS",
        theme::ACCENT,
    );
    let start_y = inner.y + l.faces.lh_title as i32 + (l.pad / 2).max(4);
    let avail_h = (inner.bottom() - start_y).max(0);

    // body 放不下则降档 label
    let lh_body = l.faces.lh_body as i32;
    let lh_small = l.faces.lh_small as i32;
    let face = if rows.len() as i32 * lh_body <= avail_h {
        l.faces.body
    } else {
        l.faces.small
    };
    let lh = if face == l.faces.body { lh_body } else { lh_small };

    // 列宽实测（只统计右列非空的行）
    let left_w = rows
        .iter()
        .filter(|(_, r, _)| !r.is_empty())
        .map(|(k, _, _)| font.measure(face, k) as i32)
        .max()
        .unwrap_or(0);
    let gap = l.pad;
    let right_x = inner.x + left_w + gap;
    let right_w = (inner.right() - right_x).max(0);

    let mut y = start_y;
    for (left, right, is_header) in &rows {
        if y + lh > inner.bottom() {
            break;
        }
        if *is_header {
            c.text_clipped(font, face, inner.x, y, inner.w, left, theme::ACCENT_STRONG);
        } else {
            if !left.is_empty() {
                let col = if right.is_empty() { theme::FG } else { theme::ACCENT };
                c.text_clipped(font, face, inner.x, y, left_w + 2, left, col);
            }
            if !right.is_empty() {
                if left.is_empty() {
                    // 整行说明（无左列）：占满内部宽度，避免被 key 列挤压截断
                    c.text_clipped(font, face, inner.x, y, inner.w, right, theme::MUTED);
                } else {
                    c.text_clipped(font, face, right_x, y, right_w, right, theme::FG);
                }
            }
        }
        y += lh;
    }
}

// ===== 入口 =====

pub fn render(ui: &mut UiState, font: &FontSet) -> Canvas {
    let mut c = Canvas::new(ui.w, ui.h);
    let l = compute_layout(ui.w, ui.h, font);

    let n = mobius::node_count(
        ui.data.experiences,
        ui.data.skills.len(),
        ui.data.manifest_available,
    );
    let nodes = mobius::node_kinds(n, ui.data.manifest_available);
    let yaw = ui.rot_yaw;

    // 0) G3 世界地图点阵背景（暗尘；中央面板附近挖空；不含 amber 像素）
    world::draw_background(
        &mut c,
        ui.anim_t,
        Some((l.panel.x, l.panel.y, l.panel.w, l.panel.h)),
    );

    // 1) 全球知识粒子流（地图之上、环之下）+ 3D 莫比斯粒子环与节点 + 到达瞬间微光
    let field = streams::Field {
        w: ui.w,
        h: ui.h,
        ring_cx: l.ring_cx,
        ring_cy: l.ring_cy,
        ring_r: l.ring_r,
        yaw,
        nodes: &nodes,
        experiences: ui.data.experiences,
        skills: ui.data.skills.len(),
        manifest_available: ui.data.manifest_available,
        anim_t: ui.anim_t,
        panel: (l.panel.x, l.panel.y, l.panel.w, l.panel.h),
    };
    streams::draw_streams(&mut c, &field);
    mobius::draw_ring(&mut c, l.ring_cx, l.ring_cy, l.ring_r, yaw, &nodes);
    streams::draw_arrivals(&mut c, &field);

    // 2) 居中面板
    match ui.view {
        View::Result => draw_result_view(&mut c, font, &l, ui),
        View::Knowledge => draw_knowledge_view(&mut c, font, &l, ui),
    }

    // 3) chrome
    draw_brand(&mut c, font, &l);
    draw_model_clock(&mut c, font, &l, ui);
    draw_note(&mut c, font, &l, ui);
    draw_input(&mut c, font, &l, ui);

    // 4) help 浮层（最上层）
    if ui.help_open {
        draw_help(&mut c, font, &l);
    }
    c
}

/// 渲染并更新 `ui.frame` 统计，返回画布
pub fn render_and_measure(ui: &mut UiState, font: &FontSet) -> Canvas {
    let c = render(ui, font);
    ui.frame = c.stats();
    c
}

// ===== 测试辅助与单测 =====

/// 演示数据：非零，覆盖 Result 通知与 Knowledge 列表/大数字的全部路径
#[cfg(test)]
pub fn demo_data() -> Data {
    use crate::state::{GoalRule, GrantRow, ManifestCap, Notification, SkillDraft};
    let manifest_src = [
        ("disk_free_mb", true),
        ("mem_avail_mb", true),
        ("disk_used_mb", true),
        ("body_temp_c", true),
        ("cpu_load_1m", true),
        ("uptime_s", true),
        ("notify_lan", true),
        ("gpio_relay", false),
        ("sd_write_sectors", false),
    ];
    let manifest: Vec<ManifestCap> = manifest_src
        .iter()
        .map(|(name, avail)| ManifestCap {
            name: name.to_string(),
            available: *avail,
        })
        .collect();
    let manifest_total = manifest.len();
    let manifest_available = manifest.iter().filter(|m| m.available).count();
    let skills = vec![
        SkillDraft {
            name: "aos-fix-goal-exec-qemu-fix".to_string(),
            status: "active".to_string(),
            gate: "qemu".to_string(),
            success: Some(4),
            failure: Some(0),
        },
        SkillDraft {
            name: "aos-restart-and-verify".to_string(),
            status: "draft".to_string(),
            gate: "manual".to_string(),
            success: Some(2),
            failure: Some(0),
        },
        SkillDraft {
            name: "aos-theme-switch".to_string(),
            status: "draft".to_string(),
            gate: "manual".to_string(),
            success: Some(1),
            failure: Some(1),
        },
    ];
    let skills_approved = skills.iter().filter(|s| s.status == "active").count();
    Data {
        goal_dir: "/var/lib/aos/goal".to_string(),
        state_dir: "/var/lib/aos".to_string(),
        notifications: vec![
            Notification {
                id: "ntf-1".to_string(),
                sensor: "disk_free_mb".to_string(),
                op: "<".to_string(),
                value: Some(180),
                threshold: Some(200),
                action: "notify".to_string(),
                message: "disk free below 200MB - clean up".to_string(),
                channel: "lan".to_string(),
                ts: 1_766_500_120,
            },
            Notification {
                id: "ntf-2".to_string(),
                sensor: "body_temp_c".to_string(),
                op: ">".to_string(),
                value: Some(71),
                threshold: Some(70),
                action: "notify".to_string(),
                message: "aos-goald self-check fired".to_string(),
                channel: "lan".to_string(),
                ts: 1_766_500_240,
            },
        ],
        rules: vec![
            GoalRule {
                id: "rule-disk".to_string(),
                sensor: "disk_free_mb".to_string(),
                op: "<".to_string(),
                threshold: Some(200),
                action: "notify".to_string(),
                enabled: Some(true),
                ..Default::default()
            },
            GoalRule {
                id: "rule-temp".to_string(),
                sensor: "body_temp_c".to_string(),
                op: ">".to_string(),
                threshold: Some(70),
                action: "notify".to_string(),
                enabled: Some(true),
                ..Default::default()
            },
        ],
        leases: vec![
            Lease {
                cap: "disk_free_mb".to_string(),
                rule: "rule-disk".to_string(),
                actor: "aos-goald".to_string(),
                granted: 1_766_500_100,
            },
            Lease {
                cap: "body_temp_c".to_string(),
                rule: "rule-temp".to_string(),
                actor: "aos-goald".to_string(),
                granted: 1_766_500_110,
            },
        ],
        grants: vec![
            GrantRow {
                seq: 1,
                ts: 1_766_500_100,
                op: "grant".to_string(),
                cap: "disk_free_mb".to_string(),
                rule: "rule-disk".to_string(),
                actor: "aos-tui".to_string(),
                reason: "rule needs sensor".to_string(),
            },
            GrantRow {
                seq: 2,
                ts: 1_766_500_110,
                op: "grant".to_string(),
                cap: "body_temp_c".to_string(),
                rule: "rule-temp".to_string(),
                actor: "aos-tui".to_string(),
                reason: "rule needs sensor".to_string(),
            },
        ],
        manifest_total,
        manifest_available,
        manifest,
        experiences: 14,
        skills,
        skills_approved,
        ledger_rows: 42,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Key;
    use crate::state::{Action, ChatMsg, ManifestCap, ModelIdentity, VIEW_COUNT};

    const NOW: i64 = 1_766_500_300;

    fn font() -> &'static FontSet {
        FontSet::embedded()
    }

    fn demo_ui(w: usize, h: usize) -> UiState {
        let mut ui = UiState::new(w, h, demo_data(), NOW);
        ui.model = Some(ModelIdentity {
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            state: "ready".to_string(),
        });
        ui.agent_state = AgentState::Ready;
        ui
    }

    fn push_chat(ui: &mut UiState) {
        ui.chat.push(ChatMsg {
            role: ChatRole::You,
            text: "what is the disk space?".to_string(),
            time: "10:00:01".to_string(),
        });
        ui.chat.push(ChatMsg {
            role: ChatRole::Aos,
            text: "disk_free_mb=180 below threshold 200. clean up /var/lib/aos first.".to_string(),
            time: "10:00:02".to_string(),
        });
        ui.chat.push(ChatMsg {
            role: ChatRole::You,
            text: ":nope".to_string(),
            time: "10:00:03".to_string(),
        });
        ui.chat.push(ChatMsg {
            role: ChatRole::Aos,
            text: "NOTIFY: disk free below 200MB - clean up [disk_free_mb=180 < 200]".to_string(),
            time: "10:00:04".to_string(),
        });
    }

    #[test]
    fn layout_fits_both_reference_sizes_without_overflow() {
        let font = font();
        for (w, h) in [
            (2560usize, 1600usize),
            (1024, 768),
            (1920, 1080),
            (1280, 800),
            (800, 600),
            (640, 480),
        ] {
            let l = compute_layout(w, h, font);
            assert_eq!((l.w, l.h), (w as i32, h as i32));
            assert!(l.input.inside_canvas(w, h), "{w}x{h} input 不越界");
            assert!(l.panel.inside_canvas(w, h), "{w}x{h} panel 不越界");
            assert_eq!(l.input.y, h as i32 - l.input_h);
            assert!(l.chrome_h >= l.faces.lh_title as i32, "{w}x{h} chrome 容得下标题");
            assert!(l.input_h >= l.faces.lh_body as i32, "{w}x{h} 输入行容得下正文");
            assert!(l.panel.y >= l.chrome_h, "{w}x{h} panel 不压 top chrome");
            assert!(l.panel.bottom() <= l.input.y, "{w}x{h} panel 不压输入行");
            assert!(l.panel.x >= l.margin && l.panel.right() <= w as i32 - l.margin);
            assert!(l.ring_r >= 8.0);
            assert!(l.ring_cx > 0.0 && l.ring_cx < w as f32);
            assert!(l.ring_cy > 0.0 && l.ring_cy < h as f32);
        }
        // 字号两档
        let wide = compute_layout(2560, 1600, font);
        assert_eq!(font.face(wide.faces.title).unwrap().px, 40);
        assert_eq!(font.face(wide.faces.body).unwrap().px, 26);
        assert_eq!(font.face(wide.faces.small).unwrap().px, 18);
        let narrow = compute_layout(1024, 768, font);
        assert_eq!(font.face(narrow.faces.title).unwrap().px, 26);
        assert_eq!(font.face(narrow.faces.body).unwrap().px, 18);
        assert_eq!(font.face(narrow.faces.small).unwrap().px, 14);
        // 2560×1600：面板居中、环半径 832
        assert!((wide.ring_r - 832.0).abs() < 0.01);
        assert_eq!(wide.panel.x, (2560 - wide.panel.w) / 2);
        assert!((wide.ring_cy - 1600.0 * 0.44).abs() < 0.01);
        // 1024×768：环按 min(h/1600, w/2560) 缩放且不超出屏宽
        assert!((narrow.ring_r - 332.8).abs() < 0.1);
        assert!(narrow.ring_cx - narrow.ring_r * 1.3 > 0.0);
    }

    #[test]
    fn mobius_render_is_deterministic_and_yaw_changes_pixels() {
        let font = font();
        for (w, h) in [(1024usize, 768usize), (2560, 1600)] {
            let mut a = demo_ui(w, h);
            a.rot_yaw = 0.0;
            let mut b = demo_ui(w, h);
            b.rot_yaw = 0.0;
            let ca = render(&mut a, font);
            let cb = render(&mut b, font);
            assert_eq!(ca.px, cb.px, "{w}x{h} 相同 rot_yaw 应逐像素一致");
            let mut c90 = demo_ui(w, h);
            c90.rot_yaw = 90.0_f32.to_radians();
            let cc = render(&mut c90, font);
            let diff = ca.px.iter().zip(cc.px.iter()).filter(|(x, y)| x != y).count();
            assert!(diff > 800, "{w}x{h} yaw 0 vs 90° 应显著不同（差异字节 {diff}）");
        }
    }

    #[test]
    fn render_both_sizes_has_ink_and_amber() {
        let font = font();
        for (w, h) in [(2560usize, 1600usize), (1024, 768)] {
            let mut ui = demo_ui(w, h);
            push_chat(&mut ui);
            let c = render_and_measure(&mut ui, font);
            assert_eq!(ui.frame.total_px, (w * h) as u64);
            assert!(
                ui.frame.nonblack_pct >= 1,
                "{w}x{h} nonblack_pct={}",
                ui.frame.nonblack_pct
            );
            assert!(ui.frame.amber_px >= 1, "{w}x{h} amber_px={}", ui.frame.amber_px);
            // 知识节点（cyan SUCCESS）应出现在环上
            let cyan_like = c
                .px
                .chunks_exact(3)
                .filter(|p| p[0] < 120 && p[1] > 150 && p[2] > 150)
                .count();
            assert!(cyan_like > 20, "{w}x{h} 应绘制知识节点/青色像素（{cyan_like}）");
        }
    }

    #[test]
    fn result_and_knowledge_render_without_panic_and_differ() {
        let font = font();
        for (w, h) in [(2560usize, 1600usize), (1024, 768)] {
            let mut ui = demo_ui(w, h);
            push_chat(&mut ui);
            assert_eq!(ui.view, View::Result);
            let cr = render(&mut ui, font);
            assert!(cr.stats().nonblack_pct >= 1);
            ui.set_view(View::Knowledge);
            let ck = render(&mut ui, font);
            assert!(ck.stats().nonblack_pct >= 1);
            let diff = cr.px.iter().zip(ck.px.iter()).filter(|(x, y)| x != y).count();
            assert!(diff > 2000, "{w}x{h} Result 与 Knowledge 画面应不同（差异 {diff}）");
            // 两个视图之间只有面板区域（含其上方滚动提示）变化
            let l = compute_layout(w, h, font);
            let (px, py, pw, ph) = (l.panel.x, l.panel.y, l.panel.w, l.panel.h);
            let top_limit = py - l.faces.lh_small as i32 - l.pad;
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    if cr.px[i..i + 3] != ck.px[i..i + 3] {
                        let (xi, yi) = (x as i32, y as i32);
                        let inside = xi >= px
                            && xi < px + pw
                            && yi >= top_limit.max(0)
                            && yi <= py + ph;
                        assert!(inside, "{w}x{h} 视图差异出现在面板之外 ({x},{y})");
                    }
                }
            }
        }
    }

    #[test]
    fn empty_data_renders_placeholders_without_panic() {
        let font = font();
        let data = Data::default();
        let l = compute_layout(1024, 768, font);
        let lines = build_knowledge_lines(&l, &data);
        let texts: Vec<&str> = lines.iter().map(|ln| ln.text.as_str()).collect();
        assert!(
            texts.iter().any(|t| *t == "NO DATA YET"),
            "空数据应有 NO DATA YET：{texts:?}"
        );
        assert!(
            texts.iter().filter(|t| **t == "  :: none").count() >= 2,
            "SKILLS/CAPABILITIES 均应为 :: none：{texts:?}"
        );
        for (w, h) in [(1024usize, 768usize), (2560, 1600)] {
            let mut ui = UiState::new(w, h, Data::default(), NOW);
            assert_eq!(ui.view, View::Result);
            let cr = render_and_measure(&mut ui, font);
            assert!(cr.stats().nonblack_pct >= 1, "{w}x{h} idle hero 应有内容");
            ui.set_view(View::Knowledge);
            let ck = render_and_measure(&mut ui, font);
            assert!(ck.stats().nonblack_pct >= 1);
            assert!(ui.frame.amber_px >= 1, "{w}x{h} 空数据 Knowledge 仍应有 amber（标题/环/光标）");
            assert_eq!(ui.frame, ck.stats());
            // 空数据无节点（环仍画）
            assert_eq!(mobius::node_count(0, 0, 0), 0);
        }
    }

    #[test]
    fn long_text_wraps_within_panel_and_scroll_clamps() {
        let font = font();
        let long_word = "x".repeat(180);
        let mut ui = demo_ui(1024, 768);
        ui.chat.push(ChatMsg {
            role: ChatRole::You,
            text: format!("please explain {long_word} and more"),
            time: "10:00:01".to_string(),
        });
        ui.chat.push(ChatMsg {
            role: ChatRole::Aos,
            text: (0..40)
                .map(|i| format!("line {i:02} {long_word}"))
                .collect::<Vec<_>>()
                .join("\n"),
            time: "10:00:02".to_string(),
        });
        for (w, h) in [(1024usize, 768usize), (2560, 1600)] {
            let l = compute_layout(w, h, font);
            let inner_w = l.panel.w - 2 * l.pad;
            let lines = build_result_lines(font, &l, &ui, inner_w);
            assert!(lines.len() > 20);
            for ln in &lines {
                let tw = font.measure(ln.face, &ln.text) as i32;
                assert!(
                    tw <= inner_w,
                    "{w}x{h} 行超出面板宽：{tw} > {inner_w} ({:?})",
                    ln.text
                );
            }
            // YOU 输入最多 2 行（YOU + ≤2 行 + 空行）
            let you_block = lines.iter().take_while(|ln| ln.text != "RESULT").count();
            assert!(you_block <= 4, "YOU 区应 ≤ YOU + 2 行 + 空行，实际 {you_block}");
        }
        // 滚动夹紧：贴底默认 0 → PgUp 增大 → 超大值被夹紧 → PgDn 回到 0
        let mut ui = demo_ui(1024, 768);
        let l = compute_layout(1024, 768, font);
        let inner_w = l.panel.w - 2 * l.pad;
        ui.chat.push(ChatMsg {
            role: ChatRole::Aos,
            text: (0..60)
                .map(|i| format!("row {i} THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789"))
                .collect::<Vec<_>>()
                .join("\n"),
            time: "10:00:00".to_string(),
        });
        assert_eq!(ui.scroll[View::Result.index()], 0);
        ui.handle_key(Key::PgUp);
        let s1 = ui.scroll[View::Result.index()];
        assert_eq!(s1, 8);
        render(&mut ui, font);
        let s_after_pgup = ui.scroll[View::Result.index()];
        assert!(s_after_pgup > 0 && s_after_pgup <= s1);
        ui.scroll[View::Result.index()] = 100_000;
        render(&mut ui, font);
        let clamped = ui.scroll[View::Result.index()];
        let total_rows = build_result_lines(font, &l, &ui, inner_w).len();
        assert!(clamped <= total_rows, "scroll 应被夹紧：{clamped} <= {total_rows}");
        for _ in 0..1000 {
            ui.handle_key(Key::PgDn);
        }
        render(&mut ui, font);
        assert_eq!(ui.scroll[View::Result.index()], 0, "PgDn 到底后回贴底");
    }

    #[test]
    fn result_view_marks_working_when_thinking_and_hides_system_notes() {
        let font = font();
        let l = compute_layout(1024, 768, font);
        let inner_w = l.panel.w - 2 * l.pad;
        let mut ui = demo_ui(1024, 768);
        ui.chat.push(ChatMsg {
            role: ChatRole::You,
            text: "status?".to_string(),
            time: "10:00:00".to_string(),
        });
        ui.agent_state = AgentState::Thinking;
        let lines = build_result_lines(font, &l, &ui, inner_w);
        assert!(
            lines
                .iter()
                .any(|ln| ln.right.as_ref().map(|(t, _)| t == "WORKING").unwrap_or(false)),
            "thinking 时应显示 WORKING"
        );
        // 非 thinking 时不显示 WORKING
        ui.agent_state = AgentState::Ready;
        let lines = build_result_lines(font, &l, &ui, inner_w);
        assert!(!lines.iter().any(|ln| ln.right.is_some()));
        // System 消息不进结果流，只进 note
        ui.input = ":zz".to_string();
        let act = ui.submit_input();
        assert_eq!(act, Action::None);
        assert!(ui.note.as_ref().unwrap().contains("UNKNOWN COMMAND :zz"));
        let lines = build_result_lines(font, &l, &ui, inner_w);
        assert!(
            !lines.iter().any(|ln| ln.text.contains("UNKNOWN COMMAND")),
            "System 不应出现在结果流"
        );
        assert!(!lines.iter().any(|ln| ln.text == ":zz"));
        // 渲染无 panic
        let c = render(&mut ui, font);
        assert!(c.stats().nonblack_pct >= 1);
    }

    #[test]
    fn help_overlay_stays_within_its_rect_at_all_tiers() {
        let font = font();
        for (w, h) in [(1024usize, 768usize), (2560, 1600), (1920, 1080), (800, 600)] {
            let l = compute_layout(w, h, font);
            let hr = help_rect(&l);
            assert!(hr.inside_canvas(w, h), "{w}x{h} help 浮层应在画布内: {hr:?}");
            assert!(hr.w <= w as i32 && hr.h <= h as i32);
            let mut ui = demo_ui(w, h);
            push_chat(&mut ui);
            let closed = render(&mut ui, font);
            ui.help_open = true;
            let open = render(&mut ui, font);
            let diff = closed.px.iter().zip(open.px.iter()).filter(|(x, y)| x != y).count();
            assert!(diff > 500, "{w}x{h} help 浮层应可见（差异 {diff}）");
            let inp = l.input;
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    if closed.px[i..i + 3] != open.px[i..i + 3] {
                        let (xi, yi) = (x as i32, y as i32);
                        let in_help = xi >= hr.x
                            && xi < hr.right()
                            && yi >= hr.y
                            && yi < hr.bottom();
                        let in_input = yi >= inp.y && yi < inp.bottom();
                        assert!(in_help || in_input, "{w}x{h} help 变化出现在浮层外 ({x},{y})");
                    }
                }
            }
        }
    }

    #[test]
    fn anim_t_changes_render_and_world_streams_visible_outside_panel() {
        let font = font();
        let (w, h) = (1280usize, 800usize);
        let mut ui = demo_ui(w, h);
        push_chat(&mut ui);
        ui.msgs = 2;
        ui.rot_yaw = 40.0_f32.to_radians();
        ui.anim_t = 0.0;
        let c0 = render_and_measure(&mut ui, font);
        let c0b = render_and_measure(&mut ui, font);
        assert_eq!(c0.px, c0b.px, "同 anim_t 渲染应逐像素一致");
        ui.anim_t = 2.0;
        let c2 = render_and_measure(&mut ui, font);
        let diff = c0.px.iter().zip(c2.px.iter()).filter(|(a, b)| a != b).count();
        assert!(diff > 500, "anim_t=0 与 2.0 渲染应显著不同（差异字节 {diff}）");
        // 中央面板外能看到知识粒子流（cyan）与世界地图暗点
        let l = compute_layout(w, h, font);
        let in_panel = |x: usize, y: usize| {
            let (xi, yi) = (x as i32, y as i32);
            xi >= l.panel.x && xi < l.panel.right() && yi >= l.panel.y && yi < l.panel.bottom()
        };
        let mut cyan_out = 0usize;
        let mut dark_out = 0usize;
        let bg = theme::BG;
        for y in 0..h {
            for x in 0..w {
                if in_panel(x, y) {
                    continue;
                }
                let i = (y * w + x) * 3;
                let (r, g, b) = (c2.px[i], c2.px[i + 1], c2.px[i + 2]);
                if g > 110 && b > 110 && (g as i32 - r as i32) > 30 {
                    cyan_out += 1;
                }
                if r <= 104 && g <= 124 && b <= 140 && [r, g, b] != bg {
                    dark_out += 1;
                }
            }
        }
        assert!(cyan_out > 50, "面板外应可见知识粒子流/知识节点 cyan 像素（{cyan_out}）");
        assert!(dark_out > 500, "面板外应可见世界地图暗点（{dark_out}）");
        // Knowledge 视图同样有世界背景与粒子流，anim_t 变化也改变画面
        ui.set_view(View::Knowledge);
        ui.anim_t = 2.0;
        let k2 = render_and_measure(&mut ui, font);
        ui.anim_t = 3.1;
        let k3 = render_and_measure(&mut ui, font);
        assert_ne!(k2.px, k3.px, "Knowledge 视图 anim_t 变化也应改变画面");
        let dark: usize = k2
            .px
            .chunks_exact(3)
            .filter(|p| p[0] <= 104 && p[1] <= 124 && p[2] <= 140 && *p != bg)
            .count();
        assert!(dark > 200, "Knowledge 视图应有世界地图暗点（{dark}）");
    }

    /// 生成预览 PPM（默认 ignored）：
    ///   cargo test -p aos-desktop preview_ppms -- --ignored --nocapture
    /// 输出 `/tmp/aos-mobius-preview/world-*.ppm`（G3 世界地图 + 知识粒子流 + 粒子莫比斯环）
    #[test]
    #[ignore]
    fn preview_ppms() {
        let font = font();
        let dir = std::path::PathBuf::from("/tmp/aos-mobius-preview");
        std::fs::create_dir_all(&dir).unwrap();
        for (w, h) in [(2560usize, 1600usize), (1280, 800), (1024, 768)] {
            let sz = format!("{w}x{h}");
            // idle：demo 数据、无对话、模型空闲、rot=0 t=0
            let mut idle = demo_ui(w, h);
            idle.model = Some(ModelIdentity {
                provider: "deepseek".to_string(),
                model: "deepseek-chat".to_string(),
                state: "idle".to_string(),
            });
            idle.agent_state = AgentState::Idle;
            let c = render_and_measure(&mut idle, font);
            crate::canvas::write_atomic(&dir.join(format!("world-idle-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-idle-{sz}.ppm nonblack_pct={} amber_px={} nodes={}", idle.frame.nonblack_pct, idle.frame.amber_px, mobius::node_count(idle.data.experiences, idle.data.skills.len(), idle.data.manifest_available));

            // result：两轮对话，rot=40° t=2.0（与 lead 要求的预览命令一致）
            let mut ui = demo_ui(w, h);
            push_chat(&mut ui);
            ui.msgs = 2;
            ui.rot_yaw = 40.0_f32.to_radians();
            ui.anim_t = 2.0;
            let c = render_and_measure(&mut ui, font);
            crate::canvas::write_atomic(&dir.join(format!("world-result-rot40-t2-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-result-rot40-t2-{sz}.ppm nonblack_pct={} amber_px={}", ui.frame.nonblack_pct, ui.frame.amber_px);
            // 同一 rot、不同 t（t=5.0）：粒子流相位/位置/到达微光变化
            ui.anim_t = 5.0;
            let c = render_and_measure(&mut ui, font);
            crate::canvas::write_atomic(&dir.join(format!("world-result-rot40-t5-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-result-rot40-t5-{sz}.ppm nonblack_pct={} amber_px={}", ui.frame.nonblack_pct, ui.frame.amber_px);
            // working 态
            ui.anim_t = 2.0;
            ui.agent_state = AgentState::Thinking;
            ui.chat.push(ChatMsg {
                role: ChatRole::You,
                text: "scan the balcony sensor and report the trend".to_string(),
                time: "10:00:05".to_string(),
            });
            let c = render_and_measure(&mut ui, font);
            crate::canvas::write_atomic(&dir.join(format!("world-result-working-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-result-working-{sz}.ppm nonblack_pct={} amber_px={}", ui.frame.nonblack_pct, ui.frame.amber_px);
            ui.agent_state = AgentState::Ready;
            // Knowledge 视图（另一自转角/时刻）
            ui.rot_yaw = 220.0_f32.to_radians();
            ui.anim_t = 6.3;
            ui.set_view(View::Knowledge);
            let c = render_and_measure(&mut ui, font);
            crate::canvas::write_atomic(&dir.join(format!("world-knowledge-rot220-t6-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-knowledge-rot220-t6-{sz}.ppm nonblack_pct={} amber_px={}", ui.frame.nonblack_pct, ui.frame.amber_px);
            // help 浮层
            ui.help_open = true;
            let c = render_and_measure(&mut ui, font);
            crate::canvas::write_atomic(&dir.join(format!("world-help-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-help-{sz}.ppm nonblack_pct={} amber_px={}", ui.frame.nonblack_pct, ui.frame.amber_px);
            ui.help_open = false;
            // 空数据 idle hero（无节点、无数据：环只有星尘 + 基础知识粒子流）
            let mut empty = UiState::new(w, h, Data::default(), NOW);
            empty.model = Some(ModelIdentity {
                provider: "deepseek".to_string(),
                model: "deepseek-chat".to_string(),
                state: "idle".to_string(),
            });
            empty.agent_state = AgentState::Idle;
            empty.anim_t = 1.5;
            let c = render_and_measure(&mut empty, font);
            crate::canvas::write_atomic(&dir.join(format!("world-idle-empty-{sz}.ppm")), &c.to_ppm()).unwrap();
            println!("PREVIEW world-idle-empty-{sz}.ppm nonblack_pct={} amber_px={}", empty.frame.nonblack_pct, empty.frame.amber_px);
        }
    }

    #[test]
    fn demo_data_matches_v2_expectations() {
        let d = demo_data();
        assert_eq!(d.experiences, 14);
        assert_eq!(d.skills.len(), 3);
        assert_eq!(d.skills_approved, 1);
        assert_eq!(d.skills.iter().filter(|s| s.status == "active").count(), 1);
        assert_eq!(d.manifest.len(), 9);
        assert_eq!(d.manifest_total, 9);
        assert_eq!(d.manifest_available, 7);
        assert_eq!(d.manifest.iter().filter(|m| m.available).count(), 7);
        assert_eq!(d.leases.len(), 2);
        assert_eq!(d.rules.len(), 2);
        assert_eq!(d.grants.len(), 2);
        assert_eq!(d.ledger_rows, 42);
        assert_eq!(d.notifications.len(), 2);
        assert_eq!(d.knowledge_total(), 17);
        // 节点数：min(64, 14 + 3 + 7) = 24
        assert_eq!(
            mobius::node_count(d.experiences, d.skills.len(), d.manifest_available),
            24
        );
        let pairs = knowledge_detail_pairs(&d);
        assert_eq!(pairs[0], ("EXPERIENCES", "14".to_string()));
        assert_eq!(pairs[1], ("SKILLS", "3 (1 APPROVED)".to_string()));
        assert_eq!(pairs[2], ("CAPABILITIES", "7/9".to_string()));
        assert_eq!(pairs[3], ("LEASES", "2".to_string()));
        assert_eq!(pairs[4], ("GOALS", "2".to_string()));
        assert_eq!(pairs[5], ("MEMORY", "42".to_string()));
        assert!(!is_all_empty(&d));
        assert!(is_all_empty(&Data::default()));
    }

    #[test]
    fn knowledge_lines_list_skills_and_capabilities_without_raw_data() {
        let font = font();
        let l = compute_layout(1024, 768, font);
        let d = demo_data();
        let lines = build_knowledge_lines(&l, &d);
        let find = |name: &str| -> &RLine {
            lines.iter().find(|ln| ln.text == name).unwrap_or_else(|| {
                panic!(
                    "缺少行 {name}: {:?}",
                    lines.iter().map(|l| &l.text).collect::<Vec<_>>()
                )
            })
        };
        // SKILLS：name + active/draft/retired
        let s1 = find("aos-fix-goal-exec-qemu-fix");
        assert_eq!(s1.right.as_ref().map(|(t, _)| t.as_str()), Some("active"));
        assert_eq!(s1.right.as_ref().unwrap().1, theme::SUCCESS);
        let s2 = find("aos-restart-and-verify");
        assert_eq!(s2.right.as_ref().map(|(t, _)| t.as_str()), Some("draft"));
        assert_eq!(s2.right.as_ref().unwrap().1, theme::WARNING);
        // CAPABILITIES：AVAILABLE / LEASED / UNAVAILABLE
        let c_avail = find("mem_avail_mb");
        assert_eq!(c_avail.right.as_ref().map(|(t, _)| t.as_str()), Some("AVAILABLE"));
        assert_eq!(c_avail.right.as_ref().unwrap().1, theme::SUCCESS);
        let c_leased = find("disk_free_mb");
        assert_eq!(c_leased.right.as_ref().map(|(t, _)| t.as_str()), Some("LEASED"));
        assert_eq!(c_leased.right.as_ref().unwrap().1, theme::ACCENT);
        let c_unavail = find("gpio_relay");
        assert_eq!(
            c_unavail.right.as_ref().map(|(t, _)| t.as_str()),
            Some("UNAVAILABLE")
        );
        assert_eq!(c_unavail.right.as_ref().unwrap().1, theme::GHOST);
        // 标题行
        assert!(lines.iter().any(|ln| ln.text == "SKILLS  (3)"));
        assert!(lines.iter().any(|ln| ln.text == "CAPABILITIES  (7/9)"));
        // 不打印任何原始 JSON/TSV
        for ln in &lines {
            for bad in ['{', '}', '\t', '"'] {
                assert!(
                    !ln.text.contains(bad),
                    "列表不应含原始数据字符 {bad:?}: {:?}",
                    ln.text
                );
            }
            if let Some((r, _)) = &ln.right {
                assert!(
                    !r.contains('{') && !r.contains('\t'),
                    "右列不应含原始数据: {r:?}"
                );
            }
        }
        // 右列宽度 + gap 不超过 1024 面板内容宽（列表在窄屏不被裁掉状态词）
        let inner_w = l.panel.w - 2 * l.pad;
        let name_w = lines
            .iter()
            .filter(|ln| ln.right.is_some())
            .map(|ln| font.measure(l.faces.small, &ln.text) as i32)
            .max()
            .unwrap_or(0);
        let status_w = lines
            .iter()
            .filter_map(|ln| ln.right.as_ref())
            .map(|(t, _)| font.measure(l.faces.small, t) as i32)
            .max()
            .unwrap_or(0);
        assert!(
            name_w + status_w + l.pad / 2 <= inner_w,
            "窄屏下列表 name({name_w}) + status({status_w}) 应放得进 {inner_w}"
        );
        // 渲染 Knowledge 无 panic
        let mut ui = UiState::new(1024, 768, d, NOW);
        ui.set_view(View::Knowledge);
        let c = render(&mut ui, font);
        assert!(c.stats().nonblack_pct >= 1);
        // 空列表占位（只有能力、技能为空 → 只出现一次 :: none）
        let mut only_caps = Data::default();
        only_caps.manifest = vec![ManifestCap {
            name: "disk_free_mb".to_string(),
            available: true,
        }];
        only_caps.manifest_total = 1;
        only_caps.manifest_available = 1;
        let lines = build_knowledge_lines(&l, &only_caps);
        let none_rows = lines.iter().filter(|ln| ln.text == "  :: none").count();
        assert_eq!(none_rows, 1, "SKILLS 空应显示 :: none");
    }

    #[test]
    fn view_switching_changes_pixels_and_views_are_two() {
        assert_eq!(VIEW_COUNT, 2);
        assert_eq!(View::ALL.len(), 2);
        let font = font();
        let mut ui = demo_ui(1024, 768);
        push_chat(&mut ui);
        let r0 = render(&mut ui, font);
        // F2 → Knowledge
        ui.handle_key(Key::F(2));
        assert_eq!(ui.view, View::Knowledge);
        let k = render(&mut ui, font);
        assert_ne!(r0.px, k.px);
        // F1 → Result
        ui.handle_key(Key::F(1));
        assert_eq!(ui.view, View::Result);
        let r1 = render(&mut ui, font);
        assert_eq!(r0.px, r1.px, "切回 Result 应还原同一画面");
        // :knowledge / :caps / :result
        ui.input = ":knowledge".to_string();
        assert_eq!(ui.submit_input(), Action::None);
        assert_eq!(ui.view, View::Knowledge);
        ui.input = ":caps".to_string();
        ui.submit_input();
        assert_eq!(ui.view, View::Knowledge);
        ui.input = ":result".to_string();
        ui.submit_input();
        assert_eq!(ui.view, View::Result);
        assert!(!ui.help_open);
    }
}
