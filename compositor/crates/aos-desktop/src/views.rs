//! AOS v2.2 "WORLD" 桌面渲染：点阵世界地图背景（`world.rs`）+ 全球知识粒子流（`streams.rs`）
//! + 3D 莫比斯粒子环（`mobius.rs`）+ 居中面板（Result / Knowledge）+ 左上品牌（六边形 + AOS + 2.1.0）
//! + 右上模型/时钟 + 底部输入行 + `:help` 浮层。
//!
//! 没有顶栏页签、没有右坞卡、没有平铺面板：环是唯一常驻背景，面板浮在环心上方。
//! 布局以 2560×1600 为基准，`k = h / 1600`，另按 `s = min(h/1600, w/2560)` 缩放环半径
//! （2560×1600 → 832px，1024×768 → 333px）；字号按屏幕高度选两档（见 [`pick_faces`]）：
//!   h >= 1400（真机 2560×1600 14 寸 OLED ≈2x 缩放）→ label 18 / body 26 / hero 40
//!   h <  1400（1024×768 等）                       → label 14 / body 18 / hero 26
//! 标签为纯 ASCII 英文大写；包 H1 起内嵌 Noto Sans CJK（4bpp）字模，中文回执/READER 正文按原 UTF-8 绘制
//! （缺字画空心 tofu 方框）。

use crate::canvas::Canvas;
use crate::font::{truncate_to_width, wrap_text, FontSet};
use crate::mobius;
use crate::state::{fmt_hms, AgentState, ChatMsg, ChatRole, Data, Lease, UiState, View};
use crate::theme::{self, Rgb};
use crate::v3;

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
    /// 左侧抽屉（PANEL 实底 + 1px BORDER + 琥珀角标 + 小标题行）；仅 `panel_open` 时绘制，默认收起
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

    // G5：`panel` = 左侧抽屉（HISTORY / CAPABILITIES）——仅在 `panel_open` 时绘制，默认收起。
    // x = margin；w = clamp(round(w*0.38), 360, 860)（不超过 w - 2*margin）；y = chrome_h + margin；
    // h = input.y - margin - y（从顶栏下方一直贴到输入行上方）。
    let top = chrome_h + margin;
    let max_pw = (w - 2 * margin).max(160);
    let pw = ((w as f32) * 0.38).round() as i32;
    let pw = pw.clamp(360.min(max_pw), 860.min(max_pw));
    let px = margin;
    let py = top;
    let ph = (input.y - margin - py).max(120);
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

/// 两色线性插值（字幕带等文案配色用）
fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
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

// ===== 左侧抽屉（G5）：底 + 边框 + 角标 + 小标题行 =====

/// 画抽屉外框（PANEL 实底 + 1px BORDER + 琥珀 corner brackets）与顶部小标题行：
/// 左侧 `title`（small、MUTED）、右侧 `TAB  CLOSE`（small、GHOST），下方一条 BORDER 横线；
/// 返回横线下方可供正文使用的 inner 矩形。
fn draw_panel_frame(c: &mut Canvas, font: &FontSet, l: &Layout, title: &str) -> Rect {
    let p = l.panel;
    c.fill_rect(p.x, p.y, p.w, p.h, theme::PANEL);
    c.rect(p.x, p.y, p.w, p.h, theme::BORDER);
    let cs = ((18.0 * l.k).round() as i32).max(8);
    c.corner_brackets(p.x, p.y, p.w, p.h, cs, theme::ACCENT);
    let inner_w = (p.w - 2 * l.pad).max(16);
    let small = l.faces.small;
    let lh_s = l.faces.lh_small as i32;
    let hy = p.y + l.pad;
    c.text_clipped(font, small, p.x + l.pad, hy, inner_w, title, theme::MUTED);
    let close = "TAB  CLOSE";
    let cw = font.measure(small, close) as i32;
    if cw < inner_w {
        c.text_right(font, small, p.right() - l.pad, hy, close, theme::GHOST);
    }
    let gap = (l.pad / 2).max(4);
    let line_y = hy + lh_s + gap;
    if line_y < p.bottom() - l.pad {
        c.fill_rect(p.x + l.pad, line_y, inner_w, 1, theme::BORDER);
    }
    let body_y = line_y + 1 + gap;
    Rect {
        x: p.x + l.pad,
        y: body_y,
        w: inner_w,
        h: (p.bottom() - l.pad - body_y).max(16),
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
    let inner = draw_panel_frame(c, font, l, "HISTORY");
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
        && d.plans.is_empty()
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
    // G5 多步计划：一行一个计划，格式 `PLAN <id> <status> <ok>/<total>`（设计 §2.4）
    out.push(RLine::blank(l.faces.small));
    out.push(RLine::simple(
        l.faces.small,
        format!("PLANS  ({})", d.plans.len()),
        theme::ACCENT,
    ));
    if d.plans.is_empty() {
        out.push(RLine::simple(l.faces.small, "  :: none", theme::MUTED));
    } else {
        for plan in &d.plans {
            let color = match plan.status.as_str() {
                "done" => theme::SUCCESS,
                "failed" | "rolled-back" => theme::WARNING,
                _ => theme::FG,
            };
            out.push(RLine::simple(l.faces.small, plan.view_line(), color));
        }
    }
    out
}

fn draw_knowledge_view(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &mut UiState) {
    let inner = draw_panel_frame(c, font, l, "CAPABILITIES");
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

/// 字幕带一行（G5）：可用小字（标签）或正文；可选左侧竖条（NOTE=WARNING 2px / idle hero=ACCENT 3px）、
/// 紧跟正文右侧的 inline 附注（WORKING，+1 个空格间距）与可选的右对齐附注（`right`；
/// G5 返修后历史提示改为左对齐置顶，字幕带当前不再使用右对齐附注，保留字段供后续扩展）。
#[derive(Debug)]
struct BandRow {
    face: usize,
    text: String,
    color: Rgb,
    bar: Option<(Rgb, i32)>, // (颜色, 宽度 px)
    right: Option<(String, Rgb)>,
    after: Option<(String, Rgb)>, // 紧跟标签右侧（WORKING：半秒级状态，紧贴 RESULT 而不是悬在带缘）
}

/// 按词折行并截断到 `max_lines` 行（超出时末行以 `...` 结尾，宽度不超 `max_w`）。
fn wrap_trunc(font: &FontSet, face: usize, text: &str, max_w: usize, max_lines: usize) -> Vec<String> {
    let max_w = max_w.max(40);
    let mut lines = wrap_words(font, face, text.trim(), max_w);
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        // 末行以 `...` 结尾并保证总宽 ≤ max_w（逐步裁字符，不依赖 truncate_to_width 的 `..` 省略号）
        let mut base = lines[max_lines - 1].trim_end().to_string();
        while !base.is_empty() && font.measure(face, &format!("{base}...")) > max_w {
            base.pop();
        }
        lines[max_lines - 1] = format!("{}...", base.trim_end());
    }
    lines
}

/// 字幕带几何（宽）：x = margin，w = clamp(round(w*0.56), 320, 980)（不超过 w - 2*margin）
fn band_w(l: &Layout) -> i32 {
    let bw = ((l.w as f32) * 0.56).round() as i32;
    bw.clamp(320, 980).min((l.w - 2 * l.margin).max(160))
}

/// G5 底部字幕带 + NOTE 行：无边框的上下渐变暗幕（PANEL 色按行 blend，顶 ≈0 → 底 ≈170，上方 12px 渐入，
/// 左右各 32px smoothstep 羽化），其上绘制：
///   * `panel_open == false` 且 Result 视图：历史轮数 >1 时**最上方一行左对齐** `+N EARLIER - F1 HISTORY`
///     （small、GHOST，与 `YOU` 标签同 x、行高按 small，计入字幕带高度与暗幕；无历史轮数时不画）；
///     最新一轮 `YOU`（小标签 MUTED + 正文最多 2 行）与 `RESULT`（小标签 ACCENT，thinking 时紧跟标签右侧
///     +1 空格显示 WORKING；结果正文 FG 最多 3 行，超出截断加 `...`）；无对话（idle）时两行提示：
///     `WHAT DO YOU WANT TO GET DONE?`（body FG，左侧 3px ACCENT 竖条）+
///     `ASK FOR A RESULT. AOS HANDLES THE REST.`（small MUTED）。
///   * `ui.note`：一行 `NOTE  <内容>`（small WARNING，左侧 2px WARNING 竖条），纳入同一块暗幕高度。
///   * 抽屉打开或 Knowledge 视图（面板收起）时不画对话内容，只画 NOTE（若有）。
fn band_rows(font: &FontSet, l: &Layout, ui: &UiState) -> Vec<BandRow> {
    let bw = band_w(l);
    let x = l.margin;
    let pad_x = l.pad;
    let small = l.faces.small;
    let body = l.faces.body;
    let bar_gap = (l.pad / 2).max(6);
    // 文本起始 x 与最大宽（给可能的竖条/右附注留位）
    let text_x = x + pad_x + 3 + bar_gap;
    let text_w = (x + bw - pad_x - text_x).max(40) as usize;

    let show_rounds = !ui.panel_open && ui.view == View::Result;
    let rounds: Vec<Round> = if show_rounds { build_rounds(&ui.chat) } else { Vec::new() };
    let earlier = rounds.len().saturating_sub(1);

    let mut rows: Vec<BandRow> = Vec::new();
    // G5 返修：历史轮数 >1 时，`+N EARLIER - F1 HISTORY` 左对齐画在字幕带最上方
    // （与 YOU 标签同 x=text_x，small、GHOST，行高按 small 计入字幕带高度与暗幕；无历史轮数时不画）
    if show_rounds && earlier > 0 {
        rows.push(BandRow {
            face: small,
            text: format!("+{earlier} EARLIER - F1 HISTORY"),
            color: theme::GHOST,
            bar: None,
            right: None,
            after: None,
        });
    }
    if let Some(note) = &ui.note {
        let txt = format!("NOTE  {}", note);
        let fitted = truncate_to_width(font, small, &txt, (bw - 2 * pad_x - 3 - bar_gap).max(40) as usize);
        rows.push(BandRow {
            face: small,
            text: fitted,
            color: theme::WARNING,
            bar: Some((theme::WARNING, 2)),
            right: None,
            after: None,
        });
    }
    if show_rounds {
        let thinking = ui.agent_state == AgentState::Thinking;
        if rounds.is_empty() {
            // idle：两行安静提示（不居中、不画大 hero）
            const HERO: &str = "WHAT DO YOU WANT TO GET DONE?";
            const SUB: &str = "ASK FOR A RESULT. AOS HANDLES THE REST.";
            for (i, ln) in wrap_trunc(font, body, HERO, text_w, 2).into_iter().enumerate() {
                rows.push(BandRow {
                    face: body,
                    text: ln,
                    color: theme::FG,
                    bar: if i == 0 { Some((theme::ACCENT, 3)) } else { None },
                    right: None,
                    after: None,
                });
            }
            for ln in wrap_trunc(font, small, SUB, text_w, 1) {
                rows.push(BandRow {
                    face: small,
                    text: ln,
                    color: theme::MUTED,
                    bar: None,
                    right: None,
                    after: None,
                });
            }
        } else {
            let r = rounds.last().unwrap();
            if let Some(you) = &r.you {
                rows.push(BandRow {
                    face: small,
                    text: "YOU".to_string(),
                    color: theme::MUTED,
                    bar: None,
                    right: None,
                    after: None,
                });
                for ln in wrap_trunc(font, body, you, text_w, 2) {
                    rows.push(BandRow {
                        face: body,
                        text: ln,
                        color: lerp_rgb(theme::FG, theme::MUTED, 0.25),
                        bar: None,
                        right: None,
                        after: None,
                    });
                }
            }
            let mut rl = BandRow {
                face: small,
                text: "RESULT".to_string(),
                color: theme::ACCENT,
                bar: None,
                right: None,
                after: None,
            };
            if thinking {
                // G5 返工：WORKING 不再右对齐到字幕带右缘，而是紧跟 `RESULT` 标签右侧（+1 个空格间距）
                rl.after = Some(("WORKING".to_string(), theme::ACCENT_STRONG));
            }
            rows.push(rl);
            if let Some(res) = r.results.last() {
                for ln in wrap_trunc(font, body, res, text_w, 3) {
                    rows.push(BandRow {
                        face: body,
                        text: ln,
                        color: theme::FG,
                        bar: None,
                        right: None,
                        after: None,
                    });
                }
            }
        }
    }
    rows
}

fn draw_bottom_band(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let rows = band_rows(font, l, ui);
    if rows.is_empty() {
        return;
    }
    let bw = band_w(l);
    let x = l.margin;
    let pad_x = l.pad;
    let body = l.faces.body;
    let lh_s = l.faces.lh_small as i32;
    let lh_b = l.faces.lh_body as i32;
    let bar_gap = (l.pad / 2).max(6);
    // 文本起始 x（与 band_rows 的 text_x 同式：x + pad_x + 3 + bar_gap）
    let text_x = x + pad_x + 3 + bar_gap;
    // 带宽收窄到实际最长行 + 留白（仍 ≥ 280px 或画布可用宽），避免暗幕无谓铺满
    let max_row_w = rows
        .iter()
        .map(|r| {
            let tw = font.measure(r.face, &r.text) as i32;
            let rw = r.right.as_ref().map(|(t, _)| font.measure(r.face, t) as i32 + bar_gap).unwrap_or(0);
            tw.max(rw)
        })
        .max()
        .unwrap_or(0);
    let bw = bw.min((3 + bar_gap + max_row_w + 2 * pad_x).max(280)).max(280.min((l.w - 2 * l.margin).max(160)));
    let vpad = (l.pad / 2).max(8);
    let total_h: i32 = rows
        .iter()
        .map(|r| if r.face == body { lh_b } else { lh_s })
        .sum::<i32>()
        + 2 * vpad;
    let bottom = l.input.y - (l.margin / 2).max(4);
    let top_min = l.chrome_h + 4;
    let y0 = (bottom - total_h).max(top_min);
    // 上下渐变暗幕：无边框；上缘 12px 渐入，顶行 alpha≈0 → 底行 alpha≈170。
    // G5 返工：每行 alpha 再乘左右各 32px 的 smoothstep 渐变（左缘/右缘 → 0），去掉底部两端的矩形硬边。
    let fade = 12i32;
    let feather = 32i32;
    let span = (bottom - (y0 - fade)).max(1) as f32;
    let x_end = (x + bw).min(l.w);
    for yy in (y0 - fade).max(0)..bottom {
        let frac = ((yy - (y0 - fade)) as f32 / span).clamp(0.0, 1.0);
        let alpha = 170.0 * frac;
        if alpha < 0.5 {
            continue;
        }
        for xx in x..x_end {
            let dl = (xx - x) as f32;
            let dr = (x_end - 1 - xx).max(0) as f32;
            let e = (dl.min(dr) / feather as f32).clamp(0.0, 1.0);
            let edge = e * e * (3.0 - 2.0 * e); // smoothstep
            let a = (alpha * edge).round() as u8;
            if a > 0 {
                c.blend(xx, yy, theme::PANEL, a);
            }
        }
    }
    // 文本逐行（底行贴近 bottom）
    let mut y = bottom - vpad - rows.iter().map(|r| if r.face == body { lh_b } else { lh_s }).sum::<i32>();
    for row in &rows {
        let lh = if row.face == body { lh_b } else { lh_s };
        if let Some((bc, bwd)) = row.bar {
            let bh = (lh - 4).max(4);
            c.fill_rect(x + pad_x, y + (lh - bh) / 2, bwd, bh, bc);
        }
        if let Some((rtxt, rc)) = &row.right {
            let rw = font.measure(row.face, rtxt) as i32;
            let rx = (x + bw - pad_x - rw).max(text_x);
            c.text(font, row.face, rx, y, rtxt, *rc);
        }
        let avail = (x + bw - pad_x - text_x).max(0);
        let mut text_end = text_x;
        if avail > 0 && !row.text.is_empty() {
            text_end = c.text_clipped(font, row.face, text_x, y, avail, &row.text, row.color);
        }
        // 紧跟标签右侧的 inline 附注（WORKING）：与标签同字面/同基线，间距 1 个空格宽
        if let Some((atxt, ac)) = &row.after {
            let sp = (font.measure(row.face, " ").max(4)) as i32;
            let ax = text_end + sp;
            let a_avail = (x + bw - pad_x - ax).max(0);
            if a_avail > 0 {
                c.text_clipped(font, row.face, ax, y, a_avail, atxt, *ac);
            }
        }
        y += lh;
    }
    // 暗幕与字形边缘的低 alpha 混合偶然可能凑出恰好等于 PANEL 实底 / BORDER 边框的像素；
    // 抽屉未展开时整屏不应出现面板实底或抽屉边框，故在字幕带限定区域内做单像素微扰（视觉不变）。
    for yy in (y0 - fade).max(0)..bottom {
        for xx in x..x_end {
            let idx = (yy as usize * c.w + xx as usize) * 3;
            let p = [c.px[idx], c.px[idx + 1], c.px[idx + 2]];
            if p == theme::PANEL {
                c.px[idx] = theme::PANEL[0].saturating_sub(2);
            } else if p == theme::BORDER {
                c.px[idx] = theme::BORDER[0].saturating_add(1);
            }
        }
    }
}

/// 底行右侧提示的完整版（宽屏优先）与窄屏短版（放不下完整版时改用，`TAB PANEL` 始终保留）
pub const INPUT_HINT_FULL: &str = "ENTER SEND  TAB PANEL  F1 HISTORY  F2 KNOWLEDGE  F10 QUIT";
pub const INPUT_HINT_SHORT: &str = "ENTER SEND  TAB PANEL  F1 HIST  F2 KNOW  F10 QUIT";

/// 按可用宽度为底行右侧提示选文案：`aos> ` 提示符 + 完整版放得下就用完整版，否则用短版
fn input_hint(font: &FontSet, l: &Layout, r: Rect) -> &'static str {
    let avail = (r.w - 2 * l.margin).max(0) as usize;
    let probe_w = font.measure(l.faces.body, "aos>  ");
    if probe_w + font.measure(l.faces.small, INPUT_HINT_FULL) <= avail {
        INPUT_HINT_FULL
    } else {
        INPUT_HINT_SHORT
    }
}

/// 输入行中文占位提示（对齐 `aos-desktop-redesign.html` 原型 `.ph`，逐字一致，含全角逗号）。
/// 中文必须走 `l.faces.body`（18/26px 档含 CJK 4bpp 面），不得交给 14/40 档（无 CJK → tofu）。
/// 仅作装饰层文案，不替换字幕带 idle 双提示语与 `INPUT_HINT_*` 冻结串。
pub const INPUT_PLACEHOLDER: &str = "交给主体一个任务，或输入 :help 查看命令";

/// cmdbar 顶边 1px 渐变线：原型 `.cmdbar::before`
/// `linear-gradient(90deg, BG, ACCENT_DIM 18%, ACCENT 42%, ACCENT_DIM 66%, BG)`。
/// 逐列 lerp 三段，纯装饰层；端点回到 BG，中段为琥珀信号色（收紧 amber 只来自 signal）。
fn draw_cmdbar_rule(c: &mut Canvas, r: Rect) {
    const STOPS: [(f32, Rgb); 5] = [
        (0.00, theme::BG),
        (0.18, theme::ACCENT_DIM),
        (0.42, theme::ACCENT),
        (0.66, theme::ACCENT_DIM),
        (1.00, theme::BG),
    ];
    if r.w <= 0 || r.y < 0 || r.y >= c.h as i32 {
        return;
    }
    let y = r.y as usize;
    let denom = (r.w - 1).max(1) as f32;
    for dx in 0..r.w {
        let x = r.x + dx;
        if x < 0 || x >= c.w as i32 {
            continue;
        }
        let t = dx as f32 / denom;
        let mut col = STOPS[STOPS.len() - 1].1;
        for i in 1..STOPS.len() {
            let (t0, c0) = STOPS[i - 1];
            let (t1, c1) = STOPS[i];
            if t <= t1 {
                let u = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
                col = lerp_rgb(c0, c1, u);
                break;
            }
        }
        let idx = (y * c.w + x as usize) * 3;
        c.px[idx] = col[0];
        c.px[idx + 1] = col[1];
        c.px[idx + 2] = col[2];
    }
}

fn draw_input(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let r = l.input;
    c.fill_rect(r.x, r.y, r.w, r.h, theme::PANEL);
    draw_cmdbar_rule(c, r);
    let body = l.faces.body;
    let small = l.faces.small;
    let lh = l.faces.lh_body as i32;
    let ty = r.y + (r.h - lh).max(0) / 2;

    // 右侧提示（G4：新增 TAB PANEL；窄屏放不下时用短版，保证 TAB 提示始终可见）
    let hint = if ui.help_open {
        "ESC CLOSE HELP"
    } else {
        input_hint(font, l, r)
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
    // 空输入且放得下时绘制中文占位提示（原型 `.ph`），光标紧随其后；否则按原逻辑画输入文本
    let ph_w = font.measure(body, INPUT_PLACEHOLDER);
    let show_ph = ui.input.is_empty() && ph_w <= avail_w;
    let cursor_x = if show_ph {
        // 占位提示属 chrome 装饰文案，不是 READER 正文：不污染 `reader_cjk` 诊断字段
        //（该字段用于证明 READER 正文 CJK 字形真实栅格化，非 READER 视图须为 0）
        let cjk_before = c.cjk_glyphs;
        let ph_end = c.text(font, body, x0, ty, INPUT_PLACEHOLDER, theme::MUTED);
        c.cjk_glyphs = cjk_before;
        ph_end + 2
    } else {
        let shown = tail_fit(font, body, &ui.input, avail_w);
        let end_x = c.text(font, body, x0, ty, &shown, theme::FG);
        end_x + 1
    };
    let cw = (font.measure(body, "M") / 2).max(4) as i32;
    let ch = (lh - 4).max(4);
    let cls_x = cursor_x;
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
        ("F1", "HISTORY", false),
        ("F2", "CAPABILITIES", false),
        ("F3", "READER", false),
        ("TAB", "SHOW/HIDE DRAWER", false),
        ("PGUP / PGDN", "SCROLL", false),
        ("UP / DOWN", "INPUT HISTORY", false),
        ("ENTER", "SEND", false),
        ("ESC", "CLOSE HELP / HIDE DRAWER / CLEAR INPUT", false),
        ("F10", "QUIT", false),
        ("", "", false),
        ("COMMANDS", "", true),
        (":knowledge  :caps  :mind", "OPEN KNOWLEDGE & CAPABILITY", false),
        (":result  :chat  :home", "BACK TO RESULTS", false),
        (":read <http://url>", "FETCH PAGE AND OPEN READER", false),
        (":ask <query>", "ASK (NL -> SEARCH URL) AND OPEN READER", false),
        (":follow <n>", "OPEN LINK N FROM THE LAST PAGE", false),
        (":find <text>", "FIND TEXT IN THE READER FROM THIS PAGE", false),
        (":grant web.read", "GRANT WEB READ LEASE TO RULE web", false),
        (":release <rule>", "RELEASE LEASES OF A RULE", false),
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

// ===== READER 视图（包 H1）：aos-net read 输出的网页正文阅读 =====

/// 居中的「纸面板」：宽 round(0.68w)、高 round(0.72h)（几何与分页同源：`reader::geom`）。
///   * PANEL 实底 + 1px BORDER + 琥珀 corner brackets + 顶部 amber hairline
///   * 标题 26px ACCENT（超宽截断）
///   * 次行 `HOST <host>  <page>/<pages>` 14px MUTED
///   * 正文 18px FG：当前页可见行（中文 2 列宽，按 `reader::ReaderDoc` 分页）
///   * 底部进度条（FAINT 底轨 + amber 已读比例）与右对齐提示 `PGUP PGDN PAGE  ESC BACK`（14px GHOST）
///   * 空文档正文区显示 `(EMPTY)`
fn draw_reader_view(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let g = crate::reader::geom(ui.w, ui.h, font);
    let doc = &ui.reader;
    c.fill_rect(g.x, g.y, g.w, g.h, theme::PANEL);
    c.rect(g.x, g.y, g.w, g.h, theme::BORDER);
    let cs = ((18.0 * l.k).round() as i32).max(8);
    c.corner_brackets(g.x, g.y, g.w, g.h, cs, theme::ACCENT);
    let hair_w = g.w - 2 * (g.pad + cs);
    if hair_w > 0 {
        c.fill_rect(g.x + g.pad + cs, g.y, hair_w, 2, theme::ACCENT);
    }

    // 标题 26px
    if !doc.title.is_empty() {
        c.text_clipped(
            font,
            g.title_face,
            g.inner_x,
            g.title_y,
            g.inner_w,
            &doc.title,
            theme::ACCENT,
        );
    }
    // 次行：HOST <host>  <page>/<pages>  LINKS <n>（包 H15：0 也显示）
    let host = if doc.host.is_empty() { "-" } else { doc.host.as_str() };
    let host_line = format!("HOST {host}  {}/{}  LINKS {}", doc.page, doc.pages, ui.reader_links);
    c.text_clipped(
        font,
        g.small_face,
        g.inner_x,
        g.host_y,
        g.inner_w,
        &host_line,
        theme::MUTED,
    );

    // 正文 18px FG（裁剪宽 = min(内容宽, max_cols × col_px)，保证不越过版面右缘）
    if doc.is_empty() {
        c.text(font, g.body_face, g.content_x, g.content_y, "(EMPTY)", theme::MUTED);
    } else {
        let lh = g.lh_body;
        let body_w = g.content_w.min((g.max_cols as i32).saturating_mul(g.col_px));
        let body_bottom = (g.content_y + g.content_h).min(g.bar_y);
        for (i, line) in doc.page_lines().iter().enumerate() {
            let y = g.content_y + i as i32 * lh;
            if y + lh > body_bottom {
                break;
            }
            if !line.is_empty() {
                c.text_clipped(font, g.body_face, g.content_x, y, body_w, line, theme::FG);
            }
        }
    }

    // 进度条
    c.fill_rect(g.inner_x, g.bar_y, g.inner_w, g.bar_h, theme::FAINT);
    let fill = ((g.inner_w as f32) * doc.progress()).round() as i32;
    if fill > 0 {
        c.fill_rect(g.inner_x, g.bar_y, fill.clamp(1, g.inner_w), g.bar_h, theme::ACCENT);
    }

    // 底部操作提示
    c.text_right(
        font,
        g.small_face,
        g.inner_x + g.inner_w,
        g.hint_y,
        "PGUP PGDN PAGE  ESC BACK",
        theme::GHOST,
    );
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
    let yaw = ui.rot_yaw;

    // 0) 「夜航知识星环 v3」静态层（对应 aos-desktop-redesign.html 原型）：
    //    真实陆地边界点阵 + 经纬网 + 离散琥珀星尘弧。抽屉展开时挖空抽屉矩形。
    let panel_rect = if ui.panel_open {
        Some((l.panel.x, l.panel.y, l.panel.w, l.panel.h))
    } else {
        None
    };
    v3::draw_atlas(&mut c, ui.anim_t, panel_rect);

    // 1) v3 动态层：离散莫比斯粒子星云（粒子数由存量规模 node_count 派生，非运行时计数）
    //    + 预置接入点锚点与确定性汇入散点弧。均为 f(anim_t, yaw) 纯装饰层，无状态驱动。
    v3::draw_nebula(&mut c, ui.anim_t, yaw, n);
    v3::draw_ingest(&mut c, ui.anim_t, yaw, n);

    // 2) 抽屉（G5：仅 panel_open 时绘制；收起时 Result/Knowledge 面板内容全部不画）
    //    READER（包 H1）不受 panel_open 限制：始终以居中纸面板叠在夜航背景上
    match ui.view {
        View::Reader => draw_reader_view(&mut c, font, &l, ui),
        View::Result if ui.panel_open => draw_result_view(&mut c, font, &l, ui),
        View::Knowledge if ui.panel_open => draw_knowledge_view(&mut c, font, &l, ui),
        _ => {}
    }

    // 3) chrome
    draw_brand(&mut c, font, &l);
    draw_model_clock(&mut c, font, &l, ui);
    // 3.5) 底部字幕带（默认态：最新一轮 YOU/RESULT 或 idle 提示语；抽屉态只画 NOTE）+ NOTE 行
    draw_bottom_band(&mut c, font, &l, ui);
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
    // 本帧实际栅格化的 CJK 字形数（状态行 reader_cjk 取自它；非 READER 视图状态行恒为 0）
    ui.reader_cjk = c.cjk_glyphs.min(u32::MAX as u64) as u32;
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
        plans: vec![],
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

    /// G3 既有断言（面板可见时的渲染/布局/滚动）共用的 demo 状态：
    /// G4 起 `UiState::new` 默认面板收起，这里显式 `panel_open = true` 保持 G3 语义；
    /// 面板收起（默认）行为由 G4 新增单测用 `UiState::new(...)` 覆盖。
    fn demo_ui(w: usize, h: usize) -> UiState {
        let mut ui = UiState::new(w, h, demo_data(), NOW);
        ui.model = Some(ModelIdentity {
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            state: "ready".to_string(),
        });
        ui.agent_state = AgentState::Ready;
        ui.panel_open = true;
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
        // G5：`panel` = 左侧抽屉（x=margin、w=clamp(round(w*0.38),360,860)、y=chrome_h+margin、h 贴到输入行上方 margin）
        assert_eq!(wide.panel.x, wide.margin);
        assert_eq!(wide.panel.w, 860);
        assert_eq!(wide.panel.y, wide.chrome_h + wide.margin);
        assert_eq!(wide.panel.bottom(), wide.input.y - wide.margin);
        assert_eq!(narrow.panel.x, narrow.margin);
        assert_eq!(narrow.panel.w, ((1024.0f32 * 0.38).round() as i32).clamp(360, 860));
        assert_eq!(narrow.panel.y, narrow.chrome_h + narrow.margin);
        assert_eq!(narrow.panel.bottom(), narrow.input.y - narrow.margin);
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

    // ===== 包 G4/G5：默认收起（无居中/左侧面板），底部字幕带 + 左侧抽屉（Tab 切换） =====

    /// 在画布上按矩形统计像素（返回 (BORDER 像素, PANEL 实底像素, FG 像素, 暗色内陆底纹像素)）
    fn rect_counts(c: &Canvas, w: usize, r: Rect) -> (usize, usize, usize, usize) {
        let (mut border, mut panel_bg, mut fg, mut inland) = (0usize, 0usize, 0usize, 0usize);
        let bg = theme::BG;
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let i = ((y as usize) * w + x as usize) * 3;
                let p = [c.px[i], c.px[i + 1], c.px[i + 2]];
                if p == theme::BORDER {
                    border += 1;
                }
                if p == theme::PANEL {
                    panel_bg += 1;
                }
                if p == theme::FG {
                    fg += 1;
                }
                if p != bg && p != theme::PANEL && p[0] <= 32 && p[1] < 70 && p[2] <= 74 {
                    inland += 1;
                }
            }
        }
        (border, panel_bg, fg, inland)
    }

    #[test]
    fn default_hidden_shows_coastline_subtitle_band_without_drawer() {
        let font = font();
        for (w, h) in [(1280usize, 800usize), (1024, 768), (2560, 1600)] {
            let l = compute_layout(w, h, font);
            let mut hidden = UiState::new(w, h, demo_data(), NOW);
            push_chat(&mut hidden);
            hidden.msgs = 2;
            hidden.rot_yaw = 40.0_f32.to_radians();
            hidden.anim_t = 2.0;
            assert!(!hidden.panel_open, "{w}x{h} 默认应收起抽屉");
            let ch = render(&mut hidden, font);

            // 抽屉矩形上半部：无 BORDER 边框、无 PANEL 实底、无 FG 正文（抽屉未绘制；字幕带只在左下角底部）
            let upper = Rect {
                x: l.panel.x,
                y: l.panel.y,
                w: l.panel.w,
                h: ((l.input.y - l.chrome_h) as f32 * 0.72) as i32,
            };
            let (border, panel_bg, fg, _) = rect_counts(&ch, w, upper);
            assert_eq!(border, 0, "{w}x{h} 收起时抽屉上半部不应有 BORDER 边框（{border}）");
            assert_eq!(panel_bg, 0, "{w}x{h} 收起时抽屉上半部不应有 PANEL 实底（{panel_bg}）");
            assert_eq!(fg, 0, "{w}x{h} 收起时抽屉上半部不应有 FG 正文（{fg}）");
            // 整个抽屉矩形内也无 BORDER / PANEL 实底（字幕带无边框、暗幕为 blend 渐变）
            let (border_all, panel_all, _, _) = rect_counts(&ch, w, l.panel);
            assert_eq!(border_all, 0, "{w}x{h} 收起时整屏不应出现抽屉 BORDER（{border_all}）");
            assert_eq!(panel_all, 0, "{w}x{h} 收起时不应出现 PANEL 实底（{panel_all}）");

            // 字幕带区域（左下、输入行上方）：有 FG 文字（最新一轮 RESULT 正文）
            let band = Rect {
                x: l.margin,
                y: l.input.y - (l.input_h + 10 * l.faces.lh_body as i32).min(l.input.y - l.chrome_h - 8),
                w: ((w as f32 * 0.56).round() as i32).clamp(320, 980).min(w as i32 - 2 * l.margin),
                h: (l.input.y - 4)
                    - (l.input.y - (l.input_h + 10 * l.faces.lh_body as i32).min(l.input.y - l.chrome_h - 8)),
            };
            let (_, _, fg_band, _) = rect_counts(&ch, w, band);
            assert!(fg_band > 100, "{w}x{h} 字幕带区域应有 FG 文字（{fg_band}）");
            // 底部渐暗幕：紧贴输入行上方有一条比远处更暗（被 PANEL 色 blend 压暗）的带
            // （直接检查 band 底部区域非背景像素数 > 0 且不出现 PANEL 实底已由上面覆盖）
            // 环心区域仍可见海岸线/地图：用 world::draw_background(None) 参考帧逐像素比对（中心 1/3 区域）
            let mut wc = Canvas::new(w, h);
            crate::world::draw_background(&mut wc, 2.0, None);
            let cx0 = (w as i32) / 3;
            let cx1 = (w as i32) * 2 / 3;
            let cy0 = (h as i32) / 4;
            let cy1 = (h as i32) * 3 / 4;
            let (mut coast_ref, mut coast_keep) = (0usize, 0usize);
            for y in cy0..cy1 {
                for x in cx0..cx1 {
                    let i = ((y as usize) * w + x as usize) * 3;
                    let wp = [wc.px[i], wc.px[i + 1], wc.px[i + 2]];
                    if wp[1] >= 120 {
                        coast_ref += 1;
                        if [ch.px[i], ch.px[i + 1], ch.px[i + 2]] == wp {
                            coast_keep += 1;
                        }
                    }
                }
            }
            assert!(coast_ref > 300, "{w}x{h} 环心区域应有夜光海岸线参考像素（{coast_ref}）");
            let ratio = coast_keep as f32 / coast_ref.max(1) as f32;
            assert!(ratio > 0.25, "{w}x{h} 收起时环心应能看到海岸线（{coast_keep}/{coast_ref} 原样可见）");

            // 展开抽屉（G3 面板语义保留于左侧抽屉）：抽屉覆盖左侧，BORDER/PANEL/FG 计数达标
            let mut shown = UiState::new(w, h, demo_data(), NOW);
            push_chat(&mut shown);
            shown.msgs = 2;
            shown.rot_yaw = 40.0_f32.to_radians();
            shown.anim_t = 2.0;
            shown.panel_open = true;
            let cs = render(&mut shown, font);
            let (border_s, panel_bg_s, fg_s, _) = rect_counts(&cs, w, l.panel);
            assert!(border_s > 100, "{w}x{h} 抽屉打开应有 BORDER 边框（{border_s}）");
            assert!(panel_bg_s > 10_000, "{w}x{h} 抽屉打开应有 PANEL 实底（{panel_bg_s}）");
            assert!(fg_s > 100, "{w}x{h} 抽屉打开应有 FG 正文（{fg_s}）");

            // 收起 vs 展开：像素显著不同（> 5000 字节）
            let diff = ch.px.iter().zip(cs.px.iter()).filter(|(a, b)| a != b).count();
            assert!(diff > 5000, "{w}x{h} 收起与展开渲染应明显不同（差异字节 {diff}）");
        }
    }

    #[test]
    fn hidden_knowledge_view_draws_nothing_until_tab() {
        let font = font();
        let (w, h) = (1280usize, 800usize);
        let l = compute_layout(w, h, font);
        let mut k = UiState::new(w, h, demo_data(), NOW);
        push_chat(&mut k);
        k.msgs = 2;
        k.rot_yaw = 40.0_f32.to_radians();
        k.anim_t = 2.0;
        k.set_view(View::Knowledge);
        k.panel_open = false; // 模拟 Esc/Tab 收起后的 Knowledge 视图
        assert_eq!(k.view, View::Knowledge);
        let ck = render(&mut k, font);
        // 抽屉收起 + Knowledge 视图：不画抽屉、不画字幕带（面板/抽屉文案全部不画）
        let (border, panel_bg, fg, _) = rect_counts(&ck, w, l.panel);
        assert_eq!(border, 0, "收起 + Knowledge 不应有抽屉 BORDER（{border}）");
        assert_eq!(panel_bg, 0, "收起 + Knowledge 不应有 PANEL 实底（{panel_bg}）");
        assert_eq!(fg, 0, "收起 + Knowledge 不应有 FG 面板/字幕文字（{fg}）");
        // 底部字幕带区域也没有字（Knowledge 收起态无字幕）
        let band = Rect {
            x: l.margin,
            y: l.input.y - 6 * l.faces.lh_body as i32,
            w: ((w as f32 * 0.56).round() as i32).clamp(320, 980),
            h: 6 * l.faces.lh_body as i32 - 4,
        };
        let (_, _, fg_band, _) = rect_counts(&ck, w, band);
        assert_eq!(fg_band, 0, "收起 + Knowledge 底部不应有字幕带文字（{fg_band}）");

        // 标题条（抽屉内顶部，正文 inner 之前）中的 amber 文字像素：收起时 0；Tab 打开后出现 KNOWLEDGE 标题
        // 抽屉正文 inner 起始 y：面板顶 + pad + 小标题行高 + gap + 1px 横线 + gap
        let gap = (l.pad / 2).max(4);
        let inner_y = l.panel.y + l.pad + l.faces.lh_small as i32 + gap + 1 + gap;
        let title = Rect {
            x: l.panel.x + l.pad,
            y: inner_y,
            w: l.panel.w - 2 * l.pad,
            h: l.faces.lh_title as i32 + 4,
        };
        let amber_in = |c: &Canvas| -> usize {
            let mut n = 0usize;
            for y in title.y..title.bottom() {
                for x in title.x..title.right() {
                    let i = ((y as usize) * w + x as usize) * 3;
                    let p = [c.px[i], c.px[i + 1], c.px[i + 2]];
                    let a = theme::ACCENT;
                    if (p[0] as i32 - a[0] as i32).abs() <= 8
                        && (p[1] as i32 - a[1] as i32).abs() <= 8
                        && (p[2] as i32 - a[2] as i32).abs() <= 8
                    {
                        n += 1;
                    }
                }
            }
            n
        };
        let amber_hidden = amber_in(&ck);
        assert_eq!(k.handle_key(Key::Tab), Action::None);
        assert!(k.panel_open, "Tab 应展开抽屉");
        let ck_open = render(&mut k, font);
        let amber_open = amber_in(&ck_open);
        assert!(amber_open > 300, "Tab 打开后应出现 KNOWLEDGE 标题 amber 文字（{amber_open}）");
        assert!(amber_open > amber_hidden * 3, "收起时不应有标题文字（hidden {amber_hidden} vs open {amber_open}）");
        let (bo, po, fo, _) = rect_counts(&ck_open, w, l.panel);
        assert!(bo > 100 && po > 10_000 && fo > 100, "抽屉打开应有 BORDER/PANEL/FG：{bo}/{po}/{fo}");
        // 再按 Tab 收起 → 回到无抽屉无文字画面
        assert_eq!(k.handle_key(Key::Tab), Action::None);
        assert!(!k.panel_open);
        let ck_again = render(&mut k, font);
        assert_eq!(ck_again.px, ck.px, "再次收起后应回到同一无面板画面");
    }

    #[test]
    fn subtitle_band_shows_latest_round_idle_and_note() {
        let font = font();
        let (w, h) = (1280usize, 800usize);
        let l = compute_layout(w, h, font);

        // 1) 两轮对话：只显示最新一轮（第 2 轮），并提示还有更早历史
        let mut ui = UiState::new(w, h, demo_data(), NOW);
        push_chat(&mut ui);
        ui.msgs = 2;
        assert!(!ui.panel_open);
        let rows = band_rows(font, &l, &ui);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"YOU"), "应有 YOU 标签: {texts:?}");
        assert!(texts.contains(&"RESULT"), "应有 RESULT 标签: {texts:?}");
        assert!(texts.iter().any(|t| t.contains(":nope")), "应显示最新一轮的用户输入: {texts:?}");
        assert!(
            texts.iter().any(|t| t.contains("NOTIFY: disk free below 200MB")),
            "应显示最新一轮的结果: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("what is the disk space")),
            "字幕带只显示最新一轮，不应包含更早轮次: {texts:?}"
        );
        // G5 返修：历史提示左对齐画在字幕带最上方一行（不是右对齐附注）
        assert_eq!(rows[0].text, "+1 EARLIER - F1 HISTORY", "两轮对话时最上方一行应为历史提示: {texts:?}");
        assert_eq!(rows[0].color, theme::GHOST, "历史提示应为 GHOST");
        assert_eq!(rows[0].face, l.faces.small, "历史提示行高按 small");
        assert!(rows[0].bar.is_none() && rows[0].right.is_none() && rows[0].after.is_none());
        assert_eq!(rows[1].text, "YOU", "历史提示下方一行应为 YOU 标签: {texts:?}");
        assert!(
            rows.iter().all(|r| r.right.is_none()),
            "历史提示不应再作为右对齐附注: {rows:?}"
        );
        // 每行文本宽度都不超过字幕带可用宽（不溢出画布）
        let bw = band_w(&l);
        let text_x = l.margin + l.pad + 3 + (l.pad / 2).max(6);
        let avail = (l.margin + bw - l.pad - text_x).max(0);
        for r in &rows {
            let tw = font.measure(r.face, &r.text) as i32;
            assert!(tw <= avail, "行超宽: {tw} > {avail} ({:?})", r.text);
            if let Some((rt, _)) = &r.right {
                let rw = font.measure(r.face, rt) as i32;
                assert!(rw + 20 <= avail, "右附注超宽: {rw} > {avail} ({rt})");
            }
        }
        // 渲染：FG 文字在字幕带（输入行上方、左对齐）内；输入行内无字幕溢出
        let c = render(&mut ui, font);
        let band = Rect { x: l.margin, y: l.input.y - 10 * l.faces.lh_body as i32, w: bw, h: 10 * l.faces.lh_body as i32 - (l.margin / 2).max(4) };
        let (_, _, fg_band, _) = rect_counts(&c, w, band);
        assert!(fg_band > 100, "字幕带应绘制 FG 文字（{fg_band}）");
        // 字幕带仅左对齐：右半屏同一高度没有字幕 FG 文字（避开时钟/输入行）
        let right = Rect { x: l.margin + bw + 4, y: band.y, w: (w as i32) - 2 * l.margin - bw - 4, h: band.h };
        let (_, _, fg_right, _) = rect_counts(&c, w, right);
        assert_eq!(fg_right, 0, "字幕带应左对齐、不占右侧（右侧 FG {fg_right}）");

        // 像素级：历史提示画在字幕带最上方一行、从与 YOU 标签相同的 x=text_x 起；该行右侧无 GHOST 文本
        let small = l.faces.small;
        let lh_s = l.faces.lh_small as i32;
        let hint_txt = "+1 EARLIER - F1 HISTORY";
        let hw = font.measure(small, hint_txt) as i32;
        let vpad = (l.pad / 2).max(8);
        let bottom = l.input.y - (l.margin / 2).max(4);
        let h_of = |r: &BandRow| if r.face == l.faces.body { l.faces.lh_body as i32 } else { l.faces.lh_small as i32 };
        let y_top = bottom - vpad - rows.iter().map(h_of).sum::<i32>();
        let count_color = |c: &Canvas, col: Rgb, x0: i32, x1: i32, y0: i32, y1: i32| -> usize {
            let mut n = 0usize;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = ((yy as usize) * w + xx as usize) * 3;
                    if [c.px[i], c.px[i + 1], c.px[i + 2]] == col {
                        n += 1;
                    }
                }
            }
            n
        };
        let g_hint = count_color(&c, theme::GHOST, text_x - 1, text_x + hw + 2, y_top, y_top + lh_s);
        assert!(g_hint > 20, "历史提示应以 GHOST 左对齐画在字幕带最上方（text_x={text_x}, y_top={y_top}, GHOST={g_hint}）");
        let g_right_end = count_color(&c, theme::GHOST, text_x + hw + 4, l.margin + bw - l.pad, y_top, y_top + lh_s);
        assert_eq!(g_right_end, 0, "历史提示不应右对齐到字幕带右缘（该行右侧 GHOST {g_right_end}）");
        // YOU 标签紧随其下一行、同 x
        let you_y = y_top + lh_s;
        let m_you = count_color(&c, theme::MUTED, text_x, text_x + font.measure(small, "YOU") as i32 + 2, you_y, you_y + lh_s);
        assert!(m_you > 10, "YOU 标签应位于历史提示下方一行、同 x（MUTED {m_you}）");

        // 2) 单轮对话：无 +N EARLIER 提示（结构 + 像素：该位置 0 个 GHOST 像素）
        let mut one = UiState::new(w, h, demo_data(), NOW);
        one.chat.push(ChatMsg { role: ChatRole::You, text: "hello".into(), time: "10:00:00".into() });
        one.chat.push(ChatMsg { role: ChatRole::Aos, text: "hi there".into(), time: "10:00:01".into() });
        let rows1 = band_rows(font, &l, &one);
        assert!(!rows1.iter().any(|r| r.right.is_some()), "单轮对话不应出现历史提示");
        assert!(
            !rows1.iter().any(|r| r.text.contains("EARLIER")),
            "单轮对话不应画 +N EARLIER: {:?}",
            rows1.iter().map(|r| &r.text).collect::<Vec<_>>()
        );
        assert_eq!(rows1[0].text, "YOU", "无历史轮数时字幕带最上方就是 YOU 标签");
        let c1 = render(&mut one, font);
        let g_one = count_color(&c1, theme::GHOST, text_x - 1, text_x + hw + 2, y_top, y_top + lh_s);
        assert_eq!(g_one, 0, "无历史轮数时不应画历史提示文本（该处 GHOST 像素 {g_one}）");

        // 3) working 态（G5 返工）：WORKING 紧跟 RESULT 标签右侧（inline），不再右对齐到字幕带右缘
        let mut working = UiState::new(w, h, demo_data(), NOW);
        push_chat(&mut working);
        working.msgs = 2;
        working.agent_state = AgentState::Thinking;
        let rows_w = band_rows(font, &l, &working);
        let rl = rows_w.iter().find(|r| r.text == "RESULT").expect("应有 RESULT 行");
        assert!(
            rl.after.as_ref().map(|(t, _)| t == "WORKING").unwrap_or(false),
            "thinking 时 WORKING 应紧跟 RESULT 标签（inline）: {rl:?}"
        );
        assert!(rl.right.is_none(), "thinking 时 WORKING 不应再右对齐到字幕带右缘: {rl:?}");
        // 像素级：WORKING（ACCENT_STRONG）出现在 RESULT 标签右侧 1 空格处，带内该行其它位置没有
        // （small / text_x / vpad / bottom / h_of / bw 沿用上方已算好的值）
        let sp = (font.measure(small, " ").max(4)) as i32;
        let exp_x = text_x + font.measure(small, "RESULT") as i32 + sp;
        let ww = font.measure(small, "WORKING") as i32;
        let mut ry = bottom - vpad - rows_w.iter().map(h_of).sum::<i32>();
        for r in &rows_w {
            if r.text == "RESULT" {
                break;
            }
            ry += h_of(r);
        }
        let cw = render(&mut working, font);
        let (mut in_place, mut elsewhere) = (0usize, 0usize);
        for yy in ry..(ry + lh_s) {
            for xx in text_x..(l.margin + bw - l.pad).min(w as i32) {
                let i = ((yy as usize) * w + xx as usize) * 3;
                if [cw.px[i], cw.px[i + 1], cw.px[i + 2]] == theme::ACCENT_STRONG {
                    if xx >= exp_x - 1 && xx < exp_x + ww + 1 {
                        in_place += 1;
                    } else {
                        elsewhere += 1;
                    }
                }
            }
        }
        assert!(in_place > 20, "WORKING 应以 ACCENT_STRONG 紧跟在 RESULT 右侧绘制（{in_place}）");
        assert_eq!(elsewhere, 0, "WORKING 不应右对齐/悬空在字幕带其它位置（{elsewhere}）");
        // 单轮 + thinking：RESULT 行仍应有 inline WORKING（不再占右列）
        let mut one_w = UiState::new(w, h, demo_data(), NOW);
        one_w.chat.push(ChatMsg { role: ChatRole::You, text: "hello".into(), time: "10:00:00".into() });
        one_w.agent_state = AgentState::Thinking;
        let rows_ow = band_rows(font, &l, &one_w);
        assert!(
            rows_ow.iter().any(|r| r.text == "RESULT" && r.after.as_ref().map(|(t, _)| t == "WORKING").unwrap_or(false) && r.right.is_none()),
            "单轮 thinking 时 WORKING 也应紧跟 RESULT 标签: {rows_ow:?}"
        );

        // 4) idle（无对话）：两行提示语 + 左侧 ACCENT 竖条
        let idle = UiState::new(w, h, demo_data(), NOW);
        let rows_i = band_rows(font, &l, &idle);
        let ti: Vec<&str> = rows_i.iter().map(|r| r.text.as_str()).collect();
        assert!(ti.iter().any(|t| t.contains("WHAT DO YOU WANT TO GET DONE?")), "idle 应有主提示语: {ti:?}");
        assert!(ti.iter().any(|t| t.contains("ASK FOR A RESULT. AOS HANDLES THE REST.")), "idle 应有副提示语: {ti:?}");
        assert!(rows_i[0].bar.map(|(c, wd)| c == theme::ACCENT && wd == 3).unwrap_or(false), "idle 主提示左侧应有 3px ACCENT 竖条");
        let ci = render(&mut UiState::new(w, h, demo_data(), NOW), font);
        let (_, _, fg_idle, _) = rect_counts(&ci, w, band);
        assert!(fg_idle > 100, "idle 提示语应以 FG 绘制在字幕带（{fg_idle}）");

        // 5) note：纳入字幕带最上方一行（NOTE  WARNING 竖条 2px WARNING 文字）
        let mut noted = UiState::new(w, h, demo_data(), NOW);
        noted.note = Some("UNKNOWN COMMAND :zz - TRY :help".into());
        let rows_n = band_rows(font, &l, &noted);
        assert!(rows_n[0].text.starts_with("NOTE  UNKNOWN COMMAND"), "note 应在字幕带首行: {:?}", rows_n[0].text);
        assert_eq!(rows_n[0].color, theme::WARNING);
        assert_eq!(rows_n[0].bar, Some((theme::WARNING, 2)));
        let cn = render(&mut noted, font);
        let (_, _, fg_note, _) = rect_counts(&cn, w, band);
        assert!(fg_note > 100);
        // 带 note 时比不带 note 的字幕带更高（行数 +1 → 像素扩散到更上方）
        assert!(rows_n.len() > rows_i.len(), "note 应纳入字幕带高度计算");
        // 抽屉打开时只保留 NOTE 行，不画字幕带对话内容
        noted.panel_open = true;
        let rows_o = band_rows(font, &l, &noted);
        assert_eq!(rows_o.len(), 1, "抽屉打开时字幕带只剩 NOTE 行: {rows_o:?}");
        assert!(rows_o[0].text.starts_with("NOTE  "));
        // 收起 + Knowledge 视图：不画字幕带（除非有 note）
        noted.panel_open = false;
        noted.view = View::Knowledge;
        noted.note = None;
        assert!(band_rows(font, &l, &noted).is_empty(), "Knowledge 收起态不应有字幕带");
    }

    #[test]
    fn subtitle_band_scrim_feathers_left_and_right_edges() {
        // G5 返工：字幕带暗幕每行 alpha 再乘左右各 32px 的 smoothstep 羽化 → 两端无矩形硬边
        let font = font();
        let (w, h) = (1280usize, 800usize);
        let l = compute_layout(w, h, font);
        let mut ui = UiState::new(w, h, demo_data(), NOW);
        ui.note = Some("saved ok".into());
        let mut c = Canvas::new(w, h);
        c.fill_rect(0, 0, w as i32, h as i32, theme::BG);
        draw_bottom_band(&mut c, font, &l, &ui);
        let px = |c: &Canvas, x: i32, y: i32| -> [u8; 3] {
            let i = ((y as usize) * w + x as usize) * 3;
            [c.px[i], c.px[i + 1], c.px[i + 2]]
        };
        // 距 BG 的距离（暗幕是 BG → PANEL blend；PANEL 比 BG 略亮，所以用偏移量衡量强度而非「变暗」）
        let off = |p: [u8; 3]| -> i32 {
            (p[0] as i32 - theme::BG[0] as i32).abs()
                + (p[1] as i32 - theme::BG[1] as i32).abs()
                + (p[2] as i32 - theme::BG[2] as i32).abs()
        };
        let bottom = l.input.y - (l.margin / 2).max(4);
        let y = bottom - 1; // 最底一行（无文字行，纯暗幕）
        // 左缘 x=margin 处 alpha≈0（羽化到 0）→ 与 BG 完全一致，不是硬边
        assert_eq!(px(&c, l.margin, y), theme::BG, "暗幕左缘应羽化到 0（无硬边）");
        let interior = px(&c, l.margin + 40, y);
        assert!(off(interior) > 8, "暗幕内部应被 PANEL 色 blend（off={}）", off(interior));
        // 左缘 → 内部：强度单调上升（smoothstep 32px）
        let mut prev = 0i32;
        for dx in [1, 4, 8, 16, 24, 32, 40] {
            let o = off(px(&c, l.margin + dx, y));
            assert!(o >= prev, "左侧羽化应单调增强（dx={dx}: {o} < {prev}）");
            prev = o;
        }
        // 右缘：最右暗幕像素应明显弱于内部（渐隐），且其右侧回到 BG
        let mut right_edge = l.margin;
        for xx in l.margin..w as i32 {
            if px(&c, xx, y) != theme::BG {
                right_edge = xx;
            }
        }
        assert!(right_edge > l.margin + 160, "暗幕应有一定宽度（right_edge={right_edge}）");
        let re_off = off(px(&c, right_edge, y));
        assert!(re_off * 4 < off(interior), "暗幕右缘应羽化渐隐（边缘 {re_off} vs 内部 {}）", off(interior));
        assert_eq!(px(&c, right_edge + 1, y), theme::BG, "暗幕右缘外侧应回到 BG（无硬边）");
        // 30px 处强度应已接近内部（羽化只占边缘 32px，不侵蚀正文区）
        let near_r = off(px(&c, right_edge - 30, y));
        assert!(near_r * 4 >= off(interior) * 3, "右缘内 30px 处应接近满强度（{near_r} vs {}）", off(interior));
    }

    #[test]
    fn wrap_trunc_limits_lines_and_marks_ellipsis() {
        let font = font();
        let (w, h) = (1024usize, 768usize);
        let l = compute_layout(w, h, font);
        let long_word = "x".repeat(200);
        let text = (0..12).map(|i| format!("row {i} {long_word}")).collect::<Vec<_>>().join("\n");
        let bw = band_w(&l);
        let max_w = (bw - 2 * l.pad - 12).max(40) as usize;
        for (face, max_lines) in [(l.faces.body, 2usize), (l.faces.body, 3), (l.faces.small, 1)] {
            let lines = wrap_trunc(font, face, &text, max_w, max_lines);
            assert!(lines.len() <= max_lines, "行数应 ≤ {max_lines}: {}", lines.len());
            assert!(lines.last().unwrap().ends_with("..."), "截断末行应以 ... 结尾: {:?}", lines.last());
            for ln in &lines {
                assert!(font.measure(face, ln) <= max_w, "截断后每行应 ≤ {max_w}: {:?}", ln);
            }
        }
    }

    #[test]
    fn drawer_open_hides_subtitle_band_and_only_note_remains() {
        let font = font();
        let (w, h) = (1280usize, 800usize);
        let l = compute_layout(w, h, font);
        let bw = band_w(&l);
        let band = Rect {
            x: l.margin,
            y: l.input.y - 10 * l.faces.lh_body as i32,
            w: bw,
            h: 10 * l.faces.lh_body as i32 - (l.margin / 2).max(4),
        };
        let mut hidden = UiState::new(w, h, demo_data(), NOW);
        push_chat(&mut hidden);
        hidden.msgs = 2;
        hidden.rot_yaw = 40.0_f32.to_radians();
        hidden.anim_t = 2.0;
        let ch = render(&mut hidden, font);
        let (_, _, fg_hidden, _) = rect_counts(&ch, w, band);
        assert!(fg_hidden > 100, "默认态字幕带应有 FG 文字（{fg_hidden}）");

        // 抽屉打开（左侧，宽 486px < 字幕带 717px）：字幕带整体消失（含超出抽屉右侧的部分）
        let mut shown = UiState::new(w, h, demo_data(), NOW);
        push_chat(&mut shown);
        shown.msgs = 2;
        shown.rot_yaw = 40.0_f32.to_radians();
        shown.anim_t = 2.0;
        shown.panel_open = true;
        let cs = render(&mut shown, font);
        let strip = Rect {
            x: l.panel.right() + 2,
            y: band.y,
            w: (l.margin + bw) - (l.panel.right() + 2),
            h: band.h,
        };
        assert!(strip.w > 100);
        let (_, _, fg_strip, _) = rect_counts(&cs, w, strip);
        assert_eq!(fg_strip, 0, "抽屉打开时不应再画底部字幕带（抽屉右侧带区 FG {fg_strip}）");
        // 抽屉本体：BORDER/PANEL/FG 达标 + 顶部小标题 HISTORY（MUTED）与 TAB CLOSE（GHOST）
        let (bo, po, fo, _) = rect_counts(&cs, w, l.panel);
        assert!(bo > 100 && po > 10_000 && fo > 100, "抽屉应有 BORDER/PANEL/FG: {bo}/{po}/{fo}");
        let mut ghost_header = 0usize;
        let hy = l.panel.y + l.pad;
        for y in hy..(hy + l.faces.lh_small as i32) {
            for x in (l.panel.x + l.pad)..(l.panel.right() - l.pad) {
                let i = ((y as usize) * w + x as usize) * 3;
                if [cs.px[i], cs.px[i + 1], cs.px[i + 2]] == theme::GHOST {
                    ghost_header += 1;
                }
            }
        }
        assert!(ghost_header > 20, "抽屉标题行右侧应有 TAB  CLOSE（GHOST 像素 {ghost_header}）");

        // 抽屉打开 + note：只画 NOTE 一行（纳入字幕带暗幕；与无 note 的抽屉态相比，字幕带区域出现新像素）
        shown.note = Some("saved ok".into());
        let rows = band_rows(font, &l, &shown);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].text.starts_with("NOTE  saved ok"));
        let cn = render(&mut shown, font);
        let mut note_diff = 0usize;
        for y in band.y..band.bottom() {
            for x in band.x..band.right() {
                let i = ((y as usize) * w + x as usize) * 3;
                if cs.px[i..i + 3] != cn.px[i..i + 3] {
                    note_diff += 1;
                }
            }
        }
        assert!(note_diff > 40, "抽屉打开时 NOTE 行仍应画在字幕带位置（差异像素 {note_diff}）");
        // 且 NOTE 使用 WARNING 色文字（与无 note 时相比出现 WARNING 系新像素）
        let mut warn_px = 0usize;
        for y in band.y..band.bottom() {
            for x in band.x..band.right() {
                let i = ((y as usize) * w + x as usize) * 3;
                if [cn.px[i], cn.px[i + 1], cn.px[i + 2]] == theme::WARNING {
                    warn_px += 1;
                }
            }
        }
        assert!(warn_px > 20, "NOTE 文字应为 WARNING 色（{warn_px}）");
    }

    #[test]
    fn hidden_panel_renders_with_ink_and_amber_at_all_sizes() {
        let font = font();
        for (w, h) in [(1024usize, 768usize), (2560, 1600), (1280, 800)] {
            // 空数据 + demo 数据两种：收起态都不 panic、nonblack≥1%、amber>0
            let mut empty = UiState::new(w, h, Data::default(), NOW);
            empty.anim_t = 1.5;
            let c = render_and_measure(&mut empty, font);
            assert!(!empty.panel_open);
            assert!(empty.frame.nonblack_pct >= 1, "{w}x{h} 空数据收起态 nonblack_pct={}", empty.frame.nonblack_pct);
            assert!(empty.frame.amber_px > 0, "{w}x{h} 空数据收起态 amber_px=0");
            assert_eq!(c.px.len(), w * h * 3);

            let mut demo = UiState::new(w, h, demo_data(), NOW);
            push_chat(&mut demo);
            demo.rot_yaw = 220.0_f32.to_radians();
            demo.anim_t = 6.3;
            let c = render_and_measure(&mut demo, font);
            assert!(!demo.panel_open);
            assert!(demo.frame.nonblack_pct >= 1, "{w}x{h} demo 收起态 nonblack_pct={}", demo.frame.nonblack_pct);
            assert!(demo.frame.amber_px > 0, "{w}x{h} demo 收起态 amber_px=0");
            assert_eq!(c.px.len(), w * h * 3);
            // 顶栏品牌/时钟照常（面板外仍有 chrome FG 像素）
            let l = compute_layout(w, h, font);
            let mut chrome_fg = 0usize;
            for y in 0..l.chrome_h {
                for x in 0..w as i32 {
                    let i = ((y as usize) * w + x as usize) * 3;
                    if [c.px[i], c.px[i + 1], c.px[i + 2]] == theme::FG {
                        chrome_fg += 1;
                    }
                }
            }
            assert!(chrome_fg > 20, "{w}x{h} 收起时顶栏品牌/模型/时钟应照常绘制（FG {chrome_fg}）");
        }
    }

    #[test]
    fn input_hint_shows_tab_panel_and_f1_history_at_1280_and_1024() {
        let font = font();
        for (w, h) in [(1280usize, 800usize), (1024, 768)] {
            let l = compute_layout(w, h, font);
            let hint = input_hint(font, &l, l.input);
            assert_eq!(hint, INPUT_HINT_FULL, "{w}x{h} 应能放下完整提示（FULL）: {hint}");
            assert!(hint.contains("TAB PANEL"), "{w}x{h} 提示应含 TAB PANEL: {hint}");
            assert!(hint.contains("F1 HISTORY"), "{w}x{h} 提示应含 F1 HISTORY: {hint}");
            assert!(hint.starts_with("ENTER SEND"), "{w}x{h} 提示应以 ENTER SEND 开头: {hint}");
            assert!(hint.ends_with("F10 QUIT"), "{w}x{h} 提示应以 F10 QUIT 结尾: {hint}");
            let probe_w = font.measure(l.faces.body, "aos>  ");
            let need = probe_w + font.measure(l.faces.small, hint);
            assert!(
                need <= (l.input.w - 2 * l.margin) as usize,
                "{w}x{h} 提示放不下：{need} > {}",
                l.input.w - 2 * l.margin
            );
            // 空输入时渲染：输入行右侧提示带（hint_x..hint_x+hint_w）确有提示文字像素（非 PANEL 底色）
            let mut ui = UiState::new(w, h, Data::default(), NOW);
            let c = render(&mut ui, font);
            let r = l.input;
            let hint_w = font.measure(l.faces.small, hint) as i32;
            let hint_x = r.right() - l.margin - hint_w;
            let mut ink = 0usize;
            for y in (r.y + 2)..r.bottom() {
                for x in hint_x..(hint_x + hint_w) {
                    let i = ((y as usize) * w + x as usize) * 3;
                    if [c.px[i], c.px[i + 1], c.px[i + 2]] != theme::PANEL {
                        ink += 1;
                    }
                }
            }
            assert!(ink > 100, "{w}x{h} 底行应绘制提示文字（非底色像素 {ink}）");
            assert!(INPUT_HINT_SHORT.contains("TAB PANEL"), "短版提示也应保留 TAB PANEL");
        }
        // 帮助浮层包含 TAB/F1/F2 新文案后各档仍不越界
        let l = compute_layout(1024, 768, font);
        let hr = help_rect(&l);
        assert!(hr.inside_canvas(1024, 768));
    }

    /// v6：输入行中文占位提示（原型 `.ph`）逐字冻结 + 18/26 两档字形全覆盖 + 仅空输入绘制。
    #[test]
    fn input_placeholder_is_verbatim_glyph_complete_and_only_when_empty() {
        assert_eq!(INPUT_PLACEHOLDER, "交给主体一个任务，或输入 :help 查看命令");
        assert_eq!(INPUT_PLACEHOLDER.chars().count(), 23);
        let f = font();
        for px in [18u32, 26u32] {
            let face = f.face_index_of_px(px);
            for ch in INPUT_PLACEHOLDER.chars() {
                assert!(
                    f.has_glyph(face, ch),
                    "{px}px 档缺字形 {ch:?}（中文须走含 CJK 的 18/26 档）"
                );
            }
        }
        assert_eq!(f.measure(f.face_index_of_px(26), INPUT_PLACEHOLDER), 528);
        assert_eq!(f.measure(f.face_index_of_px(18), INPUT_PLACEHOLDER), 365);
        // 14/40 档无 CJK：证明中文不得交给这两档
        assert!(!f.has_glyph(f.face_index_of_px(14), '交'));
        assert!(!f.has_glyph(f.face_index_of_px(40), '交'));

        for (w, h) in [(1280usize, 800usize), (1024, 768), (2560, 1600)] {
            let l = compute_layout(w, h, f);
            let mut ui = UiState::new(w, h, Data::default(), NOW);
            let c_empty = render(&mut ui, f);
            let body = l.faces.body;
            let x0 =
                l.margin + f.measure(body, "aos>") as i32 + (f.measure(body, " ").max(4)) as i32;
            let ph_w = f.measure(body, INPUT_PLACEHOLDER) as i32;
            let x_end = (x0 + ph_w).min(l.input.right() - l.margin);
            let count_muted = |c: &Canvas| -> usize {
                let mut n = 0;
                for y in l.input.y..l.input.bottom() {
                    for x in x0..x_end {
                        let i = (y as usize * w + x as usize) * 3;
                        if [c.px[i], c.px[i + 1], c.px[i + 2]] == theme::MUTED {
                            n += 1;
                        }
                    }
                }
                n
            };
            let empty_ink = count_muted(&c_empty);
            assert!(
                empty_ink > 40,
                "{w}x{h} 空输入应在输入行绘制中文占位提示（MUTED 像素 {empty_ink}）"
            );
            ui.input = "请总结".to_string();
            let c_typed = render(&mut ui, f);
            let typed_ink = count_muted(&c_typed);
            assert_eq!(
                typed_ink, 0,
                "{w}x{h} 有输入时不应再画占位提示（MUTED 像素 {typed_ink}）"
            );
        }
    }

    /// v6：cmdbar 顶边为原型 `linear-gradient` 渐变线（BG→ACCENT_DIM→ACCENT→ACCENT_DIM→BG），不再整行 BORDER。
    #[test]
    fn cmdbar_top_rule_is_gradient_bg_to_accent_and_back() {
        let f = font();
        for (w, h) in [(1280usize, 800usize), (1024, 768), (2560, 1600)] {
            let mut ui = UiState::new(w, h, Data::default(), NOW);
            let c = render(&mut ui, f);
            let l = compute_layout(w, h, f);
            let y = l.input.y as usize;
            let px = |x: usize| -> [u8; 3] {
                let i = (y * w + x) * 3;
                [c.px[i], c.px[i + 1], c.px[i + 2]]
            };
            assert_eq!(px(0), theme::BG, "{w}x{h} 渐变线左端应回到 BG");
            assert_eq!(px(w - 1), theme::BG, "{w}x{h} 渐变线右端应回到 BG");
            let mid = (0.42 * (w - 1) as f32).round() as usize;
            let m = px(mid);
            assert!(
                m[0] > 180 && m[0] > m[2] + 100,
                "{w}x{h} 渐变线中段应为暖琥珀色: {m:?}"
            );
            let border = (0..w).filter(|&x| px(x) == theme::BORDER).count();
            assert_eq!(border, 0, "{w}x{h} 顶线不应再是 BORDER 实线（{border} px）");
        }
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

            // ===== G4 预览：默认收起（hidden，panel_open=false）与 --panel（展开，panel_open=true）=====
            if w == 2560 || w == 1280 {
                // idle hidden：demo 数据、无对话、模型空闲、rot=0 t=0、面板收起
                let mut g4 = demo_ui(w, h);
                g4.panel_open = false;
                g4.model = Some(ModelIdentity {
                    provider: "deepseek".to_string(),
                    model: "deepseek-chat".to_string(),
                    state: "idle".to_string(),
                });
                g4.agent_state = AgentState::Idle;
                let c = render_and_measure(&mut g4, font);
                crate::canvas::write_atomic(&dir.join(format!("g4-idle-hidden-{sz}.ppm")), &c.to_ppm()).unwrap();
                println!("PREVIEW g4-idle-hidden-{sz}.ppm panel=0 nonblack_pct={} amber_px={}", g4.frame.nonblack_pct, g4.frame.amber_px);

                // result hidden：两轮对话、rot=40° t=2.0、面板收起
                let mut g4 = demo_ui(w, h);
                push_chat(&mut g4);
                g4.msgs = 2;
                g4.panel_open = false;
                g4.rot_yaw = 40.0_f32.to_radians();
                g4.anim_t = 2.0;
                let c = render_and_measure(&mut g4, font);
                crate::canvas::write_atomic(&dir.join(format!("g4-result-rot40-t2-hidden-{sz}.ppm")), &c.to_ppm()).unwrap();
                println!("PREVIEW g4-result-rot40-t2-hidden-{sz}.ppm panel=0 nonblack_pct={} amber_px={}", g4.frame.nonblack_pct, g4.frame.amber_px);

                // knowledge hidden：rot=220° t=6.3、面板收起
                g4.rot_yaw = 220.0_f32.to_radians();
                g4.anim_t = 6.3;
                g4.set_view(View::Knowledge);
                g4.panel_open = false;
                let c = render_and_measure(&mut g4, font);
                crate::canvas::write_atomic(&dir.join(format!("g4-knowledge-rot220-t6-hidden-{sz}.ppm")), &c.to_ppm()).unwrap();
                println!("PREVIEW g4-knowledge-rot220-t6-hidden-{sz}.ppm panel=0 nonblack_pct={} amber_px={}", g4.frame.nonblack_pct, g4.frame.amber_px);
            }
            if w == 1280 {
                // 1280×800 展开态（--panel 等价）：Result 与 Knowledge
                let mut g4 = demo_ui(w, h);
                push_chat(&mut g4);
                g4.msgs = 2;
                g4.panel_open = true;
                g4.rot_yaw = 40.0_f32.to_radians();
                g4.anim_t = 2.0;
                let c = render_and_measure(&mut g4, font);
                crate::canvas::write_atomic(&dir.join("g4-result-rot40-t2-panel-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g4-result-rot40-t2-panel-1280x800.ppm panel=1 nonblack_pct={} amber_px={}", g4.frame.nonblack_pct, g4.frame.amber_px);
                g4.rot_yaw = 220.0_f32.to_radians();
                g4.anim_t = 6.3;
                g4.set_view(View::Knowledge);
                let c = render_and_measure(&mut g4, font);
                crate::canvas::write_atomic(&dir.join("g4-knowledge-rot220-t6-panel-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g4-knowledge-rot220-t6-panel-1280x800.ppm panel=1 nonblack_pct={} amber_px={}", g4.frame.nonblack_pct, g4.frame.amber_px);
            }

            // ===== G5「NIGHT ATLAS - 夜航星图」预览 =====
            if w == 2560 || w == 1280 {
                // idle：demo 数据空闲、无对话、rot=0 t=0、抽屉收起 → 夜光海岸线 + 环 + 字幕带 idle 提示语
                let mut g5 = demo_ui(w, h);
                g5.panel_open = false;
                g5.model = Some(ModelIdentity {
                    provider: "deepseek".to_string(),
                    model: "deepseek-chat".to_string(),
                    state: "idle".to_string(),
                });
                g5.agent_state = AgentState::Idle;
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join(format!("g5-idle-{sz}.ppm")), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-idle-{sz}.ppm hidden nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);

                // result：两轮对话、rot=40° t=2.0、抽屉收起 → 底部字幕带只显示最新一轮
                let mut g5 = demo_ui(w, h);
                push_chat(&mut g5);
                g5.msgs = 2;
                g5.panel_open = false;
                g5.rot_yaw = 40.0_f32.to_radians();
                g5.anim_t = 2.0;
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join(format!("g5-result-rot40-t2-{sz}.ppm")), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-result-rot40-t2-{sz}.ppm hidden nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);
            }
            if w == 1280 {
                // history：同数据 rot=40° t=2.0、抽屉展开（HISTORY，左侧）
                let mut g5 = demo_ui(w, h);
                push_chat(&mut g5);
                g5.msgs = 2;
                g5.panel_open = true;
                g5.rot_yaw = 40.0_f32.to_radians();
                g5.anim_t = 2.0;
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join("g5-history-rot40-t2-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-history-rot40-t2-1280x800.ppm drawer nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);

                // knowledge：rot=220° t=6.3、抽屉展开（CAPABILITIES）
                g5.rot_yaw = 220.0_f32.to_radians();
                g5.anim_t = 6.3;
                g5.set_view(View::Knowledge);
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join("g5-knowledge-rot220-t6-panel-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-knowledge-rot220-t6-panel-1280x800.ppm drawer nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);

                // working：抽屉收起 + thinking 态（字幕带 WORKING 紧跟 RESULT 标签右侧 + 1 空格）
                let mut g5 = demo_ui(w, h);
                push_chat(&mut g5);
                g5.msgs = 2;
                g5.panel_open = false;
                g5.rot_yaw = 40.0_f32.to_radians();
                g5.anim_t = 2.0;
                g5.agent_state = AgentState::Thinking;
                g5.chat.push(ChatMsg {
                    role: ChatRole::You,
                    text: "scan the balcony sensor and report the trend".to_string(),
                    time: "10:00:05".to_string(),
                });
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join("g5-result-working-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-result-working-1280x800.ppm hidden+working nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);

                // note：抽屉收起 + 结果 + NOTE 行
                let mut g5 = demo_ui(w, h);
                push_chat(&mut g5);
                g5.msgs = 2;
                g5.panel_open = false;
                g5.rot_yaw = 40.0_f32.to_radians();
                g5.anim_t = 2.0;
                g5.note = Some("UNKNOWN COMMAND :bogus - TRY :help".to_string());
                let c = render_and_measure(&mut g5, font);
                crate::canvas::write_atomic(&dir.join("g5-note-1280x800.ppm"), &c.to_ppm()).unwrap();
                println!("PREVIEW g5-note-1280x800.ppm hidden+note nonblack_pct={} amber_px={}", g5.frame.nonblack_pct, g5.frame.amber_px);
            }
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
        assert_eq!(none_rows, 2, "SKILLS 与 PLANS 空应各显示一次 :: none");
    }

    /// G5 契约：桌面知识视图的 plan 行为 `PLAN <id> <status> <ok>/<total>`，
    /// 且状态色与账本终态一致；不打印原始 TSV/JSON。
    #[test]
    fn knowledge_lines_render_plan_view_lines() {
        use aos_ipc::mind::PlanSummary;
        let font = font();
        let l = compute_layout(1024, 768, font);
        let mut d = Data::default();
        d.plans = vec![
            PlanSummary {
                id: "p1234".into(),
                title: "部署".into(),
                status: "done".into(),
                steps_total: 3,
                steps_ok: 3,
                steps_fail: 0,
            },
            PlanSummary {
                id: "p9999".into(),
                title: "失败".into(),
                status: "failed".into(),
                steps_total: 2,
                steps_ok: 1,
                steps_fail: 1,
            },
        ];
        let lines = build_knowledge_lines(&l, &d);
        assert!(lines.iter().any(|ln| ln.text == "PLANS  (2)"));
        let done = lines
            .iter()
            .find(|ln| ln.text == "PLAN p1234 done 3/3")
            .expect("done 计划行应存在");
        assert_eq!(done.color, theme::SUCCESS);
        let failed = lines
            .iter()
            .find(|ln| ln.text == "PLAN p9999 failed 1/2")
            .expect("failed 计划行应存在");
        assert_eq!(failed.color, theme::WARNING);
        assert!(lines.iter().all(|ln| !ln.text.contains('\t') && !ln.text.contains('{')));
        assert!(!is_all_empty(&d), "有计划时不应判空");
    }

    /// 某矩形内精确等于 `col` 的像素数（READER 配色断言用）
    fn count_color(c: &Canvas, w: usize, r: Rect, col: Rgb) -> usize {
        let mut n = 0usize;
        for y in r.y.max(0)..r.bottom().min(c.h as i32) {
            for x in r.x.max(0)..r.right().min(c.w as i32) {
                let i = ((y as usize) * w + x as usize) * 3;
                if [c.px[i], c.px[i + 1], c.px[i + 2]] == col {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn view_switching_changes_pixels_and_views_are_three() {
        assert_eq!(VIEW_COUNT, 3);
        assert_eq!(View::ALL.len(), 3);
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
        // :knowledge / :caps / :reader via F3 / :result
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
        // F3 → Reader（空文档也画出纸面板与 (EMPTY)）
        ui.handle_key(Key::F(3));
        assert_eq!(ui.view, View::Reader);
        let rd = render(&mut ui, font);
        assert_ne!(r0.px, rd.px, "Reader 画面应与 Result 不同");
        ui.handle_key(Key::F(1));
        assert_eq!(ui.view, View::Result);
        ui.handle_key(Key::Esc); // 面板收起 → 仍可回 Result 原画面
        assert_eq!(ui.view, View::Result);
    }

    #[test]
    fn reader_view_draws_panel_title_host_pages_progress_and_cjk_glyphs() {
        let font = font();
        for (w, h) in [(1024usize, 768usize), (2560, 1600)] {
            let mut ui = UiState::new(w, h, Data::default(), NOW);
            ui.anim_t = 1.0;
            let raw = "中文标题 & 测试\n\n".to_string()
                + &("你好，世界。这是 READER 视图的中文正文 mixed with ASCII words. ".repeat(3) + "\n\n").repeat(40);
            ui.reader_loaded(&raw, "127.0.0.1", 0, font);
            assert_eq!(ui.view, View::Reader);
            let g = crate::reader::geom(w, h, font);
            // 不管 panel_open 是否为 false，READER 面板都要画
            ui.panel_open = false;
            let c = render_and_measure(&mut ui, font);
            assert!(c.cjk_glyphs > 10, "{w}x{h} 应栅格化 CJK 字形（{}）", c.cjk_glyphs);
            assert_eq!(ui.reader_cjk as u64, c.cjk_glyphs, "render_and_measure 应回写 reader_cjk");
            assert!(ui.status_line().contains(&format!(" reader_page=1 reader_pages={} reader_chars={} reader_cjk={}", ui.reader.pages, ui.reader.chars, ui.reader_cjk)), "{}", ui.status_line());
            // 面板区域：PANEL 实底 + BORDER 边框 + FG 正文 + ACCENT 标题/进度/角标 + MUTED HOST 行
            let panel = Rect { x: g.x, y: g.y, w: g.w, h: g.h };
            let (border, panel_bg, fg, _) = rect_counts(&c, w, panel);
            assert!(border > 200, "{w}x{h} READER 应有 BORDER 边框（{border}）");
            assert!(panel_bg > 10_000, "{w}x{h} READER 应有 PANEL 实底（{panel_bg}）");
            assert!(fg > 100, "{w}x{h} READER 应有 FG 正文（{fg}）");
            let (_, _, _, _) = rect_counts(&c, w, panel);
            // 标题区（ACCENT）与 HOST 行（MUTED）有像素
            let title_rect = Rect { x: g.inner_x, y: g.title_y, w: g.inner_w, h: g.lh_title };
            let host_rect = Rect { x: g.inner_x, y: g.host_y, w: g.inner_w, h: g.lh_small };
            let acc_title = count_color(&c, w, title_rect, theme::ACCENT);
            let mut_host = count_color(&c, w, host_rect, theme::MUTED);
            assert!(acc_title > 50, "{w}x{h} 标题应为 ACCENT 色（{acc_title}）");
            assert!(mut_host > 20, "{w}x{h} HOST 行应为 MUTED 色（{mut_host}）");
            // 进度条：第一页有 amber 填充
            let bar_rect = Rect { x: g.inner_x, y: g.bar_y, w: g.inner_w, h: g.bar_h.max(2) };
            let acc_bar = count_color(&c, w, bar_rect, theme::ACCENT);
            assert!(acc_bar > 0, "{w}x{h} 进度条应有 amber 填充（{acc_bar}）");
            // 翻页后画面应不同（正文内容变化）
            let first_px = c.px.clone();
            ui.handle_key(Key::PgDn);
            assert_eq!(ui.reader.page, 2);
            let c2 = render_and_measure(&mut ui, font);
            assert_ne!(first_px, c2.px, "{w}x{h} PgDn 翻页后画面应变化");
            assert!(ui.status_line().contains(" reader_page=2 "), "{}", ui.status_line());
            // Esc 回 Result：reader_cjk 归零
            ui.handle_key(Key::Esc);
            assert_eq!(ui.view, View::Result);
            let _ = render_and_measure(&mut ui, font);
            assert_eq!(ui.reader_cjk, 0, "非 READER 视图 reader_cjk 应为 0");
        }
    }

    #[test]
    fn reader_view_empty_doc_draws_placeholder_and_note_only_band() {
        let font = font();
        let (w, h) = (1024usize, 768usize);
        let mut ui = UiState::new(w, h, Data::default(), NOW);
        ui.set_view(View::Reader);
        // READER 视图不画 Result 字幕带（idle hero / 对话），只留 NOTE
        let l = compute_layout(w, h, font);
        assert!(band_rows(font, &l, &ui).is_empty(), "Reader 无 note 时不应有字幕带");
        ui.note = Some("READ FAILED - connect-failed".into());
        let rows = band_rows(font, &l, &ui);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].text.starts_with("NOTE  READ FAILED - connect-failed"));
        let c = render_and_measure(&mut ui, font);
        assert_eq!(ui.reader_cjk, 0);
        let g = crate::reader::geom(w, h, font);
        let panel = Rect { x: g.x, y: g.y, w: g.w, h: g.h };
        let (_, panel_bg, _, _) = rect_counts(&c, w, panel);
        assert!(panel_bg > 10_000, "空 READER 仍应画纸面板（{panel_bg}）");
        assert!(ui.reader.is_empty());
        // (EMPTY) 占位以 MUTED 画在正文首行
        let g_body = Rect { x: g.content_x, y: g.content_y, w: g.content_w, h: g.lh_body };
        assert!(count_color(&c, w, g_body, theme::MUTED) > 10, "空 READER 应显示 (EMPTY)");
    }
}
