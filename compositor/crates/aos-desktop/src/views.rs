//! DECK 图形桌面渲染：顶栏 + 左 72% 主区（6 视图）+ 右 28% 坞（5 卡片）+ 底输入行 + :help 浮层。
//!
//! 布局以 2560×1600 为基准，`k = h / 1600`，所有尺寸 `round(px * k)`，并受所选字号的行高约束
//! （顶栏 ≥ hero 行高、输入行 ≥ body 行高、卡片内边距随 pad 缩放）；1024×768 与 2560×1600
//! 双尺寸自适应、不写死像素、不越界。字号按屏幕高度选两档（见 [`pick_faces`]）：
//!   h >= 1400（真机 2560×1600 14 寸 OLED ≈2x 缩放）→ label 18 / body 26 / hero 40
//!   h <  1400（1024×768 等）                       → label 14 / body 18 / hero 26
//! 纯 ASCII 英文大写标签（无 CJK 字形，中文回执按 `state::ascii_reply` 折叠为 `.`）。

use crate::canvas::Canvas;
use crate::font::{wrap_text, FontSet};
use crate::state::{fmt_hms, AgentState, ChatRole, UiState, View};
use crate::theme;

#[derive(Debug, Clone, Copy)]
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
    /// hero 字号：品牌标题、主区标题、help 标题（1600p 档 40px / 窄档 26px）
    pub title: usize,
    /// 正文（1600p 档 26px / 窄档 18px）：聊天流、列表、输入行、AGENT STATE 状态词
    pub body: usize,
    /// label 字号（1600p 档 18px / 窄档 14px）：顶栏标签/时钟/模型、卡片正文与标题、提示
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
    #[allow(dead_code)]
    pub topbar_h: i32,
    #[allow(dead_code)]
    pub input_h: i32,
    pub topbar: Rect,
    pub main: Rect,
    pub dock: Rect,
    pub input: Rect,
    pub faces: Faces,
}

/// 按屏幕高度选字号档位（不随宽度变，宽度只影响布局与顶栏 hostname 显隐）：
///   h >= 1400 → hero 40 / body 26 / label 18（2560×1600 真机 14 寸 OLED ≈2x 缩放）
///   h <  1400 → hero 26 / body 18 / label 14（1024×768 等）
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
    // 顶栏/输入行高度按比例推导，同时不低于「对应字号行高 + 上下呼吸（随 k 缩放）」，
    // 保证 hero 字在顶栏、body 字与光标在输入行内上下居中且不贴边（1024×768 仍由字号行高兜底）。
    let topbar_h = ((64.0 * k).round() as i32)
        .max(faces.lh_title as i32 + (16.0 * k).round().max(8.0) as i32)
        .max(30);
    let input_h = ((72.0 * k).round() as i32)
        .max(faces.lh_body as i32 + (20.0 * k).round().max(8.0) as i32)
        .max(30);
    let pad = (24.0 * k).round().max(8.0) as i32;
    let gap = margin;
    let inner_w = (w - 2 * margin).max(64);
    let main_w = ((inner_w - gap) as f32 * 0.72).round() as i32;
    let dock_w = inner_w - gap - main_w;
    let content_top = topbar_h + margin;
    let content_bottom = h - input_h - margin;
    let content_h = (content_bottom - content_top).max(64);
    let topbar = Rect {
        x: 0,
        y: 0,
        w,
        h: topbar_h,
    };
    let main = Rect {
        x: margin,
        y: content_top,
        w: main_w,
        h: content_h,
    };
    let dock = Rect {
        x: margin + main_w + gap,
        y: content_top,
        w: dock_w,
        h: content_h,
    };
    let input = Rect {
        x: 0,
        y: h - input_h,
        w,
        h: input_h,
    };
    Layout {
        w,
        h,
        k,
        margin,
        pad,
        topbar_h,
        input_h,
        topbar,
        main,
        dock,
        input,
        faces,
    }
}

struct Line {
    text: String,
    color: [u8; 3],
}

fn line(text: impl Into<String>, color: [u8; 3]) -> Line {
    Line {
        text: text.into(),
        color,
    }
}

fn state_word(state: AgentState) -> &'static str {
    match state {
        AgentState::Idle => "IDLE",
        AgentState::Thinking => "THINKING",
        AgentState::Ready => "READY",
        AgentState::Offline => "OFFLINE",
    }
}

fn fmt_opt(v: Option<i64>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "N/A".to_string())
}

/// 按主区内容宽度折行正文（body 字号）：预留 `prefix_chars` 个等宽字符前缀 + pad/2 像素余量，
/// 保证「前缀 + 折行正文」整体不超出 max_w（26px 正文下 2 空格前缀 = 32px，必须计入）。
fn wrap_body(font: &FontSet, l: &Layout, text: &str, max_w: i32, prefix_chars: usize) -> Vec<String> {
    let reserve = font.measure(l.faces.body, &" ".repeat(prefix_chars)) as i32 + l.pad / 2;
    wrap_text(font, l.faces.body, text, (max_w - reserve).max(40) as usize)
}

/// 顶栏：左 AOS // DESKTOP + hostname + uptime；中 F1..F6 视图标签；右模型徽标 + HH:MM:SS
fn draw_topbar(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let tb = l.topbar;
    c.fill_rect(tb.x, tb.y, tb.w, tb.h, theme::PANEL);
    c.fill_rect(tb.x, tb.bottom() - 1, tb.w, 1, theme::BORDER);

    let cy = tb.y + (tb.h - l.faces.lh_title as i32).max(0) / 2;
    // 右侧：时钟 + 模型徽标
    let clock = fmt_hms(ui.now);
    let clock_w = font.measure(l.faces.small, &clock) as i32;
    let clock_x = tb.right() - l.margin - clock_w;
    c.text(
        font,
        l.faces.small,
        clock_x,
        tb.y + (tb.h - l.faces.lh_small as i32).max(0) / 2,
        &clock,
        theme::FG,
    );
    let model_text = match &ui.model {
        Some(m) => m.label().to_uppercase(),
        None => "MODEL N/A".to_string(),
    };
    let model_color = match ui.model {
        Some(_) => theme::FG,
        None => theme::MUTED,
    };
    let model_right = clock_x - l.pad;
    let model_x = c.text_right(
        font,
        l.faces.small,
        model_right,
        tb.y + (tb.h - l.faces.lh_small as i32).max(0) / 2,
        &model_text,
        model_color,
    );

    // 中间：F1 AGENT | F2 ALERTS | ...（活动项 amber + 下划线）
    let sep = "  ";
    let labels: Vec<(String, View)> = View::ALL
        .iter()
        .enumerate()
        .map(|(i, v)| (format!("F{} {}", i + 1, v.label()), *v))
        .collect();
    let mut total = 0i32;
    for (i, (lab, _)) in labels.iter().enumerate() {
        if i > 0 {
            total += font.measure(l.faces.small, sep) as i32;
        }
        total += font.measure(l.faces.small, lab) as i32;
    }
    let center_x = (tb.w - total) / 2;
    // 若中间标签与左右区重叠，优先保留左标题与右时钟，标签左移裁剪
    let tabs_start = center_x.max(l.margin + 150);
    let mut tx = tabs_start;
    let tabs_limit = model_x - l.pad;
    let tabs_y = tb.y + (tb.h - l.faces.lh_small as i32).max(0) / 2;
    for (i, (lab, view)) in labels.iter().enumerate() {
        if i > 0 {
            tx = c.text(font, l.faces.small, tx, tabs_y, sep, theme::FAINT);
        }
        let active = *view == ui.view;
        let color = if active { theme::ACCENT } else { theme::MUTED };
        if tx + font.measure(l.faces.small, lab) as i32 > tabs_limit {
            break;
        }
        let end = c.text(font, l.faces.small, tx, tabs_y, lab, color);
        if active {
            c.fill_rect(tx, tabs_y + l.faces.lh_small as i32 + 2, end - tx, 2, theme::ACCENT);
        }
        tx = end;
    }

    // 左：AOS // DESKTOP [+ hostname + uptime]
    // 左侧可用宽度截止到「标签起点 - pad」，保证标题/主机名与 F1 标签之间始终留出 ≥ pad 的间距。
    let left_max = (tabs_start - l.pad - l.margin).max(40);
    // 窄档（k < 0.6 或 w < 1400，如 1024×768）隐藏 hostname/uptime，只留品牌，避免截断后贴住 F1 标签；
    // 1600p 等宽屏档位正常显示。
    let show_host = l.k >= 0.6 && l.w >= 1400;
    let mut x = l.margin;
    let brand = "AOS // DESKTOP";
    let brand_w = font.measure(l.faces.title, brand) as i32;
    if brand_w <= left_max {
        x = c.text(font, l.faces.title, x, cy, brand, theme::ACCENT);
        if show_host {
            let host = format!(" // {} // {}", ui.data.hostname, crate::state::format_uptime(ui.data.uptime_s));
            let gap = l.pad / 2;
            let rest = (left_max - (x - l.margin) - gap).max(0);
            if rest > l.pad {
                let host_fit =
                    crate::font::truncate_to_width(font, l.faces.small, &host.to_uppercase(), rest as usize);
                c.text(
                    font,
                    l.faces.small,
                    x + gap,
                    tb.y + (tb.h - l.faces.lh_small as i32).max(0) / 2,
                    &host_fit,
                    theme::MUTED,
                );
            }
        }
    } else {
        c.text_clipped(font, l.faces.title, x, cy, left_max, brand, theme::ACCENT);
    }
}

/// 通用列表渲染：顶部偏移 = ui.scroll[view]，裁到 rect 内
fn draw_list(
    c: &mut Canvas,
    font: &FontSet,
    l: &Layout,
    ui: &mut UiState,
    rect: Rect,
    view: View,
    lines: &[Line],
) {
    let lh = l.faces.lh_body as i32;
    let visible = (rect.h / lh).max(1) as usize;
    let max_scroll = lines.len().saturating_sub(visible);
    let idx = view.index();
    if ui.scroll[idx] > max_scroll {
        ui.scroll[idx] = max_scroll;
    }
    let start = ui.scroll[idx];
    if lines.is_empty() {
        c.text(
            font,
            l.faces.body,
            rect.x,
            rect.y,
            ":: none",
            theme::MUTED,
        );
        return;
    }
    for (row, item) in lines.iter().skip(start).take(visible).enumerate() {
        let y = rect.y + row as i32 * lh;
        c.text_clipped(font, l.faces.body, rect.x, y, rect.w, &item.text, item.color);
    }
    if max_scroll > 0 {
        let hint = format!("{}/{}  PGUP/PGDN", start + 1, lines.len());
        c.text_right(
            font,
            l.faces.small,
            rect.right(),
            rect.y - l.faces.lh_small as i32 - 2,
            &hint,
            theme::GHOST,
        );
    }
}

fn build_alerts_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    for n in ui.data.notifications.iter().rev() {
        let head = format!("[{}] {}", fmt_hms(n.ts), if n.id.is_empty() { "N/A" } else { &n.id });
        out.push(line(head, theme::ACCENT_STRONG));
        let detail = format!(
            "  {}={} {} {}   action={}   channel={}",
            if n.sensor.is_empty() { "N/A" } else { &n.sensor },
            fmt_opt(n.value),
            if n.op.is_empty() { "?" } else { &n.op },
            fmt_opt(n.threshold),
            if n.action.is_empty() { "N/A" } else { &n.action },
            if n.channel.is_empty() { "N/A" } else { &n.channel },
        );
        out.push(line(detail, theme::FG));
        if !n.message.is_empty() {
            for w in wrap_body(font, l, &n.message, max_w, 4) {
                out.push(line(format!("  \"{}\"", w), theme::MUTED));
            }
        }
        out.push(line("", theme::BG));
    }
    if out.is_empty() {
        out.push(line(":: none - no notifications in notify.jsonl", theme::MUTED));
    }
    out
}

fn build_goals_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    out.push(line(
        format!("RULES={}  (rules.jsonl)", ui.data.rules.len()),
        theme::MUTED,
    ));
    out.push(line("", theme::BG));
    for r in ui.data.rules.iter().rev() {
        out.push(line(format!("{}", r.id), theme::ACCENT_STRONG));
        out.push(line(
            format!(
                "  {} {} {}   cooldown={}s   action={}   channel={}",
                if r.sensor.is_empty() { "N/A" } else { &r.sensor },
                if r.op.is_empty() { "?" } else { &r.op },
                fmt_opt(r.threshold),
                fmt_opt(r.cooldown_s),
                if r.action.is_empty() { "N/A" } else { &r.action },
                if r.notify_channel.is_empty() { "N/A" } else { &r.notify_channel },
            ),
            theme::FG,
        ));
        out.push(line(
            format!(
                "  actor={}  priority={}  enabled={}",
                if r.actor.is_empty() { "N/A" } else { &r.actor },
                fmt_opt(r.priority),
                r.enabled.map(|b| b.to_string()).unwrap_or_else(|| "N/A".to_string()),
            ),
            theme::MUTED,
        ));
        if !r.message.is_empty() {
            for w in wrap_body(font, l, &r.message, max_w, 4) {
                out.push(line(format!("  \"{}\"", w), theme::MUTED));
            }
        }
        out.push(line("", theme::BG));
    }
    if ui.data.rules.is_empty() {
        out.push(line(":: none - no goal rules in rules.jsonl", theme::MUTED));
    }
    out
}

fn build_caps_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    out.push(line(
        format!(
            "MANIFEST total={} available={}   LEASES={}   GRANTS={}",
            ui.data.manifest_total,
            ui.data.manifest_available,
            ui.data.leases.len(),
            ui.data.grants.len()
        ),
        theme::MUTED,
    ));
    out.push(line("", theme::BG));
    out.push(line("LEASES  (caps/leases.jsonl)", theme::ACCENT));
    if ui.data.leases.is_empty() {
        out.push(line("  :: none", theme::MUTED));
    }
    for lease in ui.data.leases.iter().rev() {
        out.push(line(
            format!(
                "  {} -> {}   actor={}   granted={}",
                lease.rule, lease.cap, lease.actor, lease.granted
            ),
            theme::FG,
        ));
    }
    out.push(line("", theme::BG));
    out.push(line("GRANTS  (caps/grants.jsonl)", theme::ACCENT));
    if ui.data.grants.is_empty() {
        out.push(line("  :: none", theme::MUTED));
    }
    for g in ui.data.grants.iter().rev().take(12) {
        let text = format!(
            "  #{} {} {} cap={} rule={} actor={} reason={}",
            g.seq,
            fmt_hms(g.ts),
            if g.op.is_empty() { "?" } else { &g.op },
            g.cap,
            g.rule,
            g.actor,
            g.reason
        );
        let _ = max_w;
        out.push(line(text, theme::FG));
    }
    let _ = font;
    let _ = l;
    out
}

fn build_mind_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    out.push(line(
        format!(
            "EXPERIENCES={}   SKILL DRAFTS={}",
            ui.data.experiences,
            ui.data.skills.len()
        ),
        theme::MUTED,
    ));
    out.push(line("", theme::BG));
    out.push(line("EXPERIENCES  (mind/experiences.jsonl)", theme::ACCENT));
    out.push(line(
        format!("  entries={}", ui.data.experiences),
        theme::FG,
    ));
    out.push(line("", theme::BG));
    out.push(line("SKILL DRAFTS  (skills-drafts/*/SKILL.md)", theme::ACCENT));
    if ui.data.skills.is_empty() {
        out.push(line("  :: none", theme::MUTED));
    }
    for s in &ui.data.skills {
        let color = match s.status.as_str() {
            "active" => theme::SUCCESS,
            "retired" => theme::DANGER,
            "draft" => theme::WARNING,
            _ => theme::FG,
        };
        out.push(line(
            format!(
                "  {}   status={}   gate={}   success={}   failure={}",
                s.name,
                if s.status.is_empty() { "N/A" } else { &s.status },
                if s.gate.is_empty() { "N/A" } else { &s.gate },
                s.success.map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string()),
                s.failure.map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string()),
            ),
            color,
        ));
    }
    let _ = font;
    let _ = l;
    let _ = max_w;
    out
}

fn build_system_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    let model = ui
        .model
        .as_ref()
        .map(|m| m.label())
        .unwrap_or_else(|| "N/A".to_string());
    out.push(line(format!("HOST        {}", ui.data.hostname), theme::FG));
    out.push(line(
        format!("UPTIME      {}", crate::state::format_uptime(ui.data.uptime_s)),
        theme::FG,
    ));
    out.push(line(
        format!(
            "IPC         {}",
            if ui.ipc_connected { "connected" } else { "offline" }
        ),
        if ui.ipc_connected { theme::SUCCESS } else { theme::DANGER },
    ));
    out.push(line(format!("MODEL       {}", model), theme::FG));
    let disk = match (ui.data.disk_free_mb, ui.data.disk_total_mb) {
        (Some(f), Some(t)) => format!("free={f}MB total={t}MB"),
        _ => "N/A".to_string(),
    };
    out.push(line(format!("DISK        /var/lib/aos  {}", disk), theme::FG));
    out.push(line(format!("GOAL_DIR    {}", ui.data.goal_dir), theme::MUTED));
    out.push(line(format!("STATE_DIR   {}", ui.data.state_dir), theme::MUTED));
    out.push(line("", theme::BG));
    out.push(line("SERVICES  (systemctl is-active, 5s refresh)", theme::ACCENT));
    if ui.data.services.is_empty() {
        out.push(line("  :: none - service state N/A", theme::MUTED));
    }
    for (name, state) in &ui.data.services {
        let color = match state.as_str() {
            "active" => theme::SUCCESS,
            "failed" | "inactive" | "deactivating" => theme::DANGER,
            "N/A" | "" => theme::MUTED,
            _ => theme::WARNING,
        };
        out.push(line(format!("  {:<22} {}", name, state), color));
    }
    let _ = font;
    let _ = l;
    let _ = max_w;
    out
}

fn build_chat_lines(font: &FontSet, l: &Layout, ui: &UiState, max_w: i32) -> Vec<Line> {
    let mut out = Vec::new();
    for msg in &ui.chat {
        let (tag, tag_color) = match msg.role {
            ChatRole::You => ("YOU >", theme::ACCENT_STRONG),
            ChatRole::Aos => ("AOS >", theme::SUCCESS),
            ChatRole::System => ("SYS >", theme::MUTED),
        };
        out.push(line(format!("{}  {}", tag, msg.time), tag_color));
        let body_color = match msg.role {
            ChatRole::System => theme::MUTED,
            _ => theme::FG,
        };
        for w in wrap_body(font, l, &msg.text, max_w, 2) {
            out.push(line(format!("  {}", w), body_color));
        }
        out.push(line("", theme::BG));
    }
    out
}

/// 主区外框 + 标题行；返回内容区 Rect
fn draw_main_frame(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) -> Rect {
    let m = l.main;
    c.fill_rect(m.x, m.y, m.w, m.h, theme::PANEL);
    c.rect(m.x, m.y, m.w, m.h, theme::BORDER);
    c.corner_brackets(m.x, m.y, m.w, m.h, (14.0 * l.k).round().max(6.0) as i32, theme::ACCENT);

    let header_h = l.faces.lh_title as i32 + l.pad;
    let title = format!("{} // {}", ui.view.label(), ui.view.name().to_uppercase());
    c.text(font, l.faces.title, m.x + l.pad, m.y + l.pad / 2, &title, theme::ACCENT);
    let sub = match ui.view {
        View::Chat => format!("MSGS={}  {}", ui.msgs, state_word(ui.agent_state)),
        View::Alerts => format!("COUNT={}", ui.data.notifications.len()),
        View::Goals => format!("COUNT={}", ui.data.rules.len()),
        View::Caps => format!("LEASES={}  GRANTS={}", ui.data.leases.len(), ui.data.grants.len()),
        View::Mind => format!("EXP={}  SKILLS={}", ui.data.experiences, ui.data.skills.len()),
        View::System => "SERVICES + DISK + MODEL".to_string(),
    };
    c.text_right(
        font,
        l.faces.small,
        m.right() - l.pad,
        m.y + l.pad / 2 + (l.faces.lh_title as i32 - l.faces.lh_small as i32).max(0),
        &sub,
        theme::MUTED,
    );
    c.fill_rect(m.x + l.pad, m.y + header_h, m.w - 2 * l.pad, 1, theme::BORDER);
    Rect {
        x: m.x + l.pad,
        y: m.y + header_h + l.pad / 2,
        w: m.w - 2 * l.pad,
        h: m.h - header_h - l.pad / 2 - l.pad / 2,
    }
}

fn draw_main(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &mut UiState) {
    let rect = draw_main_frame(c, font, l, ui);
    if rect.w <= 8 || rect.h <= 8 {
        return;
    }
    match ui.view {
        View::Chat => {
            let lines = build_chat_lines(font, l, ui, rect.w);
            let lh = l.faces.lh_body as i32;
            let visible = (rect.h / lh).max(1) as usize;
            let idx = View::Chat.index();
            let max_scroll = lines.len().saturating_sub(visible);
            if ui.scroll[idx] > max_scroll {
                ui.scroll[idx] = max_scroll;
            }
            let start = lines.len().saturating_sub(visible + ui.scroll[idx]);
            for (row, item) in lines.iter().skip(start).take(visible).enumerate() {
                let y = rect.y + row as i32 * lh;
                c.text_clipped(font, l.faces.body, rect.x, y, rect.w, &item.text, item.color);
            }
            if ui.scroll[idx] > 0 {
                let hint = format!("SCROLL +{}", ui.scroll[idx]);
                c.text_right(
                    font,
                    l.faces.small,
                    rect.right(),
                    rect.y - l.faces.lh_small as i32 - 2,
                    &hint,
                    theme::GHOST,
                );
            }
        }
        View::Alerts => {
            let lines = build_alerts_lines(font, l, ui, rect.w);
            draw_list(c, font, l, ui, rect, View::Alerts, &lines);
        }
        View::Goals => {
            let lines = build_goals_lines(font, l, ui, rect.w);
            draw_list(c, font, l, ui, rect, View::Goals, &lines);
        }
        View::Caps => {
            let lines = build_caps_lines(font, l, ui, rect.w);
            draw_list(c, font, l, ui, rect, View::Caps, &lines);
        }
        View::Mind => {
            let lines = build_mind_lines(font, l, ui, rect.w);
            draw_list(c, font, l, ui, rect, View::Mind, &lines);
        }
        View::System => {
            let lines = build_system_lines(font, l, ui, rect.w);
            draw_list(c, font, l, ui, rect, View::System, &lines);
        }
    }
}

/// 坞卡片：返回内容区 Rect
fn draw_card(c: &mut Canvas, font: &FontSet, l: &Layout, rect: Rect, title: &str) -> Rect {
    c.fill_rect(rect.x, rect.y, rect.w, rect.h, theme::PANEL_RAISED);
    c.rect(rect.x, rect.y, rect.w, rect.h, theme::BORDER);
    let head_h = l.faces.lh_small as i32 + l.pad / 2;
    c.fill_rect(rect.x, rect.y, 3, head_h, theme::ACCENT);
    c.text(
        font,
        l.faces.small,
        rect.x + l.pad / 2 + 4,
        rect.y + l.pad / 4,
        title,
        theme::MUTED,
    );
    c.fill_rect(rect.x + 1, rect.y + head_h, rect.w - 2, 1, theme::BORDER);
    Rect {
        x: rect.x + l.pad / 2,
        y: rect.y + head_h + l.pad / 4,
        w: rect.w - l.pad,
        h: rect.h - head_h - l.pad / 4 - l.pad / 4,
    }
}

fn draw_card_lines(c: &mut Canvas, font: &FontSet, l: &Layout, rect: Rect, lines: &[Line]) {
    let lh = l.faces.lh_small as i32;
    let visible = (rect.h / lh).max(0) as usize;
    for (row, item) in lines.iter().take(visible).enumerate() {
        let y = rect.y + row as i32 * lh;
        c.text_clipped(font, l.faces.small, rect.x, y, rect.w, &item.text, item.color);
    }
}

/// 坞 5 张卡片矩形（按比例权重分高；最后一张 KEYS 吃掉余量）。绘制与测试同源。
/// 权重偏向 AGENT STATE/KEYS 以容纳大字号：AGENT STATE 需放下 body 状态词 + 3 行 label，
/// KEYS 需完整显示 6 行键位；1600p 档位下 NOTIFICATIONS 可显示 5 条 × 2 行（12 行可见 ≥ 10）。
fn dock_card_rects(l: &Layout) -> Vec<Rect> {
    let d = l.dock;
    let gap = l.pad / 2;
    let weights = [17.0f32, 23.0, 21.0, 18.0, 21.0];
    let total_w: f32 = weights.iter().sum();
    let usable = d.h - gap * (weights.len() as i32 - 1);
    let mut y = d.y;
    let mut rects = Vec::new();
    for (i, w) in weights.iter().enumerate() {
        let h = if i == weights.len() - 1 {
            d.bottom() - y
        } else {
            ((usable as f32) * w / total_w).round() as i32
        };
        rects.push(Rect {
            x: d.x,
            y,
            w: d.w,
            h: h.max(l.faces.lh_small as i32 * 2),
        });
        y += h + gap;
    }
    rects
}

fn draw_dock(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let rects = dock_card_rects(l);

    // 1) AGENT STATE（状态词用 body 字；下方 3 行 label 只画放得下的行数，绝不越出卡片底边）
    let r = draw_card(c, font, l, rects[0], "AGENT STATE");
    let st = ui.agent_state;
    c.text(font, l.faces.body, r.x, r.y, state_word(st), st.color());
    let lh = l.faces.lh_small as i32;
    let body_h = l.faces.lh_body as i32;
    let model_line = ui
        .model
        .as_ref()
        .map(|m| m.label().to_uppercase())
        .unwrap_or_else(|| "MODEL N/A".to_string());
    let small_rows: [(String, [u8; 3]); 3] = [
        (
            format!("IPC {}", if ui.ipc_connected { "CONNECTED" } else { "OFFLINE" }),
            if ui.ipc_connected { theme::SUCCESS } else { theme::DANGER },
        ),
        (
            format!("MSGS={}  INPUT_LEN={}", ui.msgs, ui.input.chars().count()),
            theme::FG,
        ),
        (model_line, theme::MUTED),
    ];
    let fit_rows = ((r.h - body_h).max(0) / lh.max(1)) as usize;
    for (i, (text, color)) in small_rows.iter().take(fit_rows).enumerate() {
        let y = r.y + body_h + i as i32 * lh;
        c.text_clipped(font, l.faces.small, r.x, y, r.w, text, *color);
    }

    // 2) NOTIFICATIONS（最近 5 条；1600p 档 12 行可见 → 5 条 × 2 行完整显示）
    let r = draw_card(c, font, l, rects[1], "NOTIFICATIONS");
    let mut lines = Vec::new();
    if ui.data.notifications.is_empty() {
        lines.push(line(":: none", theme::MUTED));
    }
    for n in ui.data.notifications.iter().rev().take(5) {
        lines.push(line(
            format!("[{}] {}", fmt_hms(n.ts), if n.id.is_empty() { "N/A" } else { &n.id }),
            theme::ACCENT_STRONG,
        ));
        lines.push(line(
            format!(
                " {}={}{}{} {}",
                if n.sensor.is_empty() { "N/A" } else { &n.sensor },
                fmt_opt(n.value),
                if n.op.is_empty() { "?" } else { &n.op },
                fmt_opt(n.threshold),
                if n.action.is_empty() { "N/A" } else { &n.action },
            ),
            theme::FG,
        ));
    }
    draw_card_lines(c, font, l, r, &lines);

    // 3) GOALS（总数 + 最近 3 条）
    let r = draw_card(c, font, l, rects[2], "GOALS");
    let mut lines = vec![line(format!("TOTAL={}", ui.data.rules.len()), theme::FG)];
    if ui.data.rules.is_empty() {
        lines.push(line(":: none", theme::MUTED));
    }
    for rule in ui.data.rules.iter().rev().take(3) {
        lines.push(line(rule.id.clone(), theme::ACCENT_STRONG));
        lines.push(line(
            format!(
                " {}{}{} CD={}S {}",
                if rule.sensor.is_empty() { "N/A" } else { &rule.sensor },
                if rule.op.is_empty() { "?" } else { &rule.op },
                fmt_opt(rule.threshold),
                fmt_opt(rule.cooldown_s),
                if rule.action.is_empty() { "N/A" } else { &rule.action },
            ),
            theme::MUTED,
        ));
    }
    draw_card_lines(c, font, l, r, &lines);

    // 4) LEASES（总数 + 最近 2 条）
    let r = draw_card(c, font, l, rects[3], "LEASES");
    let mut lines = vec![line(
        format!("TOTAL={}  MANIFEST={}/{}", ui.data.leases.len(), ui.data.manifest_available, ui.data.manifest_total),
        theme::FG,
    )];
    if ui.data.leases.is_empty() {
        lines.push(line(":: none", theme::MUTED));
    }
    for lease in ui.data.leases.iter().rev().take(2) {
        lines.push(line(
            format!(" {} -> {}", lease.rule, lease.cap),
            theme::ACCENT_STRONG,
        ));
        lines.push(line(
            format!(" actor={} granted={}", lease.actor, lease.granted),
            theme::MUTED,
        ));
    }
    draw_card_lines(c, font, l, r, &lines);

    // 5) KEYS
    let r = draw_card(c, font, l, rects[4], "KEYS");
    let keys = [
        "F1-F6    SWITCH VIEW",
        "PGUP/PGDN SCROLL",
        "UP/DOWN  HISTORY",
        "ENTER    SEND",
        "ESC      CLEAR",
        "F10      QUIT",
    ];
    let lines: Vec<Line> = keys.iter().map(|k| line(*k, theme::FG)).collect();
    draw_card_lines(c, font, l, r, &lines);
}

/// 底部输入行：`aos>` + 输入 + 光标 + 右侧提示
fn draw_input(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let r = l.input;
    c.fill_rect(r.x, r.y, r.w, r.h, theme::PANEL);
    c.fill_rect(r.x, r.y, r.w, 1, theme::BORDER);
    let lh = l.faces.lh_body as i32;
    let ty = r.y + (r.h - lh).max(0) / 2;
    let prompt = "aos>";
    let px = c.text(font, l.faces.body, l.margin + l.pad / 2, ty, prompt, theme::ACCENT);
    let hint = if ui.help_open {
        "ESC close help"
    } else {
        "ENTER send  F1-F6 views  F10 quit"
    };
    let hint_w = font.measure(l.faces.small, hint) as i32;
    let hint_x = r.right() - l.margin - l.pad / 2 - hint_w;
    c.text(
        font,
        l.faces.small,
        hint_x,
        r.y + (r.h - l.faces.lh_small as i32).max(0) / 2,
        hint,
        theme::GHOST,
    );
    let text_x = px + l.pad / 2;
    let max_text_w = (hint_x - l.pad - text_x).max(20);
    // 只显示输入尾部（超宽时左侧裁剪），保证光标可见
    let mut shown = ui.input.as_str();
    while font.measure(l.faces.body, shown) > max_text_w as usize && !shown.is_empty() {
        let mut chars = shown.chars();
        chars.next();
        shown = chars.as_str();
    }
    let end_x = c.text(font, l.faces.body, text_x, ty, shown, theme::FG);
    // 块状光标
    let cur_w = (font.measure(l.faces.body, "M") as i32 / 2).max(4);
    c.fill_rect(end_x + 1, ty + 2, cur_w, lh - 4, theme::ACCENT);
    if let Some(note) = &ui.note {
        let note_fit = crate::font::truncate_to_width(font, l.faces.small, note, max_text_w as usize);
        c.text(font, l.faces.small, text_x, ty + lh + 2, &note_fit, theme::WARNING);
    }
}

/// :help 浮层：命令与键位说明
fn draw_help(c: &mut Canvas, font: &FontSet, l: &Layout, ui: &UiState) {
    let w = (l.w as f32 * 0.62).round() as i32;
    let h = (l.h as f32 * 0.72).round() as i32;
    let x = (l.w - w) / 2;
    let y = (l.h - h) / 2;
    c.fill_rect(x, y, w, h, theme::PANEL_RAISED);
    c.rect(x, y, w, h, theme::ACCENT);
    c.corner_brackets(x, y, w, h, (16.0 * l.k).round().max(6.0) as i32, theme::ACCENT);
    let pad = l.pad;
    c.text(font, l.faces.title, x + pad, y + pad / 2, "COMMANDS & KEYS", theme::ACCENT);
    c.fill_rect(x + pad, y + pad / 2 + l.faces.lh_title as i32 + 2, w - 2 * pad, 1, theme::LINE_HOT);
    let lines: Vec<(&str, &str)> = vec![
        ("LOCAL COMMANDS (NO IPC)", ""),
        (":help", "THIS HELP OVERLAY"),
        (":alerts  /  :notify", "VIEW NOTIFICATIONS (notify.jsonl)"),
        (":goals", "VIEW GOAL RULES (rules.jsonl)"),
        (":caps", "VIEW CAPABILITY LEASES + GRANTS"),
        (":mind", "VIEW EXPERIENCES + SKILL DRAFTS"),
        (":system", "VIEW SERVICES + DISK + MODEL"),
        (":quit  /  :q", "EXIT (systemd restarts me)"),
        ("", ""),
        ("KEYS", ""),
        ("F1..F6", "SWITCH VIEWS: AGENT ALERTS GOALS CAPS MIND SYSTEM"),
        ("PGUP / PGDN", "SCROLL CURRENT VIEW"),
        ("UP / DOWN", "INPUT HISTORY"),
        ("ENTER", "SUBMIT (LOCAL COMMAND OR AGENT PROMPT)"),
        ("ESC", "CLEAR INPUT / CLOSE THIS OVERLAY"),
        ("F10", "QUIT"),
        ("", ""),
        ("ANY OTHER TEXT IS SENT TO THE AGENT VIA aos-ipc.", ""),
    ];
    let mut ty = y + pad / 2 + l.faces.lh_title as i32 + pad;
    let inner_w = w - 2 * pad;
    // 列宽按内容实测：key 列 = 最宽 key + pad/2；若 body 字号放不下「key 列 + 最宽 value」，
    // 整表降档到 label 字号（1024×768 下与旧版观感一致），任何字号下都不越出浮层。
    // 仅两列行（value 非空）参与列宽计算；整行标题（如 "ANY OTHER TEXT ..."）按整行宽度裁剪，不占 key 列
    let key_w = |face: usize| -> i32 {
        lines
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, _)| font.measure(face, k))
            .max()
            .unwrap_or(0) as i32
    };
    let val_w = |face: usize| -> i32 { lines.iter().map(|(_, v)| font.measure(face, v)).max().unwrap_or(0) as i32 };
    let (face, lh, kw) = if key_w(l.faces.body) + l.pad / 2 + val_w(l.faces.body) <= inner_w {
        (l.faces.body, l.faces.lh_body as i32, key_w(l.faces.body) + l.pad / 2)
    } else {
        (l.faces.small, l.faces.lh_small as i32, key_w(l.faces.small) + l.pad / 2)
    };
    let bottom = y + h - pad;
    for (k, v) in lines.iter() {
        let step = if k.is_empty() && v.is_empty() { lh / 2 } else { lh };
        if ty + step > bottom {
            break;
        }
        if k.is_empty() && v.is_empty() {
            ty += step;
            continue;
        }
        if v.is_empty() {
            c.text_clipped(font, face, x + pad, ty, inner_w, k, theme::ACCENT);
        } else {
            c.text_clipped(font, face, x + pad, ty, (kw - l.pad / 2).max(8), k, theme::FG);
            c.text_clipped(font, face, x + pad + kw, ty, (inner_w - kw).max(8), v, theme::MUTED);
        }
        ty += step;
    }
    let _ = ui;
}

/// 渲染一整帧（不写状态文件；像素统计由调用方用 `canvas.stats()` 计算）
pub fn render(ui: &mut UiState, font: &FontSet) -> Canvas {
    let w = ui.w;
    let h = ui.h;
    let l = compute_layout(w, h, font);
    let mut c = Canvas::new(w, h);
    // 背景细网格（很暗，只做层次）
    let grid_step = (64.0 * l.k).round().max(24.0) as i32;
    let mut gy = l.topbar.bottom();
    while gy < l.input.y {
        c.fill_rect(0, gy, l.w, 1, theme::GRID);
        gy += grid_step;
    }

    draw_topbar(&mut c, font, &l, ui);
    draw_main(&mut c, font, &l, ui);
    draw_dock(&mut c, font, &l, ui);
    draw_input(&mut c, font, &l, ui);
    if ui.help_open {
        draw_help(&mut c, font, &l, ui);
    }
    c
}

/// 渲染并更新 `ui.frame` 统计，返回画布
pub fn render_and_measure(ui: &mut UiState, font: &FontSet) -> Canvas {
    let c = render(ui, font);
    ui.frame = c.stats();
    c
}

/// 供测试/预览：构造一份真实格式的示例数据（不写盘，仅内存）
#[cfg(test)]
pub fn demo_data() -> crate::state::Data {
    use crate::state::*;
    let mut d = Data::default();
    d.goal_dir = "/var/lib/aos/goal".into();
    d.state_dir = "/var/lib/aos".into();
    d.hostname = "aos-strict".into();
    d.uptime_s = Some(3 * 3600 + 17 * 60);
    d.disk_free_mb = Some(512);
    d.disk_total_mb = Some(974);
    d.manifest_total = 14;
    d.manifest_available = 12;
    d.experiences = 3;
    d.notifications = vec![
        Notification {
            id: "goal-body-temp-gt-35".into(),
            sensor: "body_temp_c".into(),
            op: ">".into(),
            value: Some(36),
            threshold: Some(35),
            action: "notify".into(),
            message: "balcony temp 36C above 35C".into(),
            channel: "phone-lan".into(),
            ts: 1_766_500_000,
        },
        Notification {
            id: "goal-mem-avail-lt-100".into(),
            sensor: "mem_avail_mb".into(),
            op: "<".into(),
            value: Some(88),
            threshold: Some(100),
            action: "notify".into(),
            message: "memory low".into(),
            channel: "local".into(),
            ts: 1_766_500_120,
        },
    ];
    d.rules = vec![
        GoalRule {
            id: "goal-mem-avail-lt-100".into(),
            sensor: "mem_avail_mb".into(),
            op: "<".into(),
            threshold: Some(100),
            cooldown_s: Some(1800),
            action: "notify".into(),
            notify_channel: "phone-lan".into(),
            message: "memory low".into(),
            actor: "agent".into(),
            priority: Some(5),
            enabled: Some(true),
            ..Default::default()
        },
        GoalRule {
            id: "goal-body-temp-gt-35".into(),
            sensor: "body_temp_c".into(),
            op: ">".into(),
            threshold: Some(35),
            cooldown_s: Some(600),
            action: "notify".into(),
            notify_channel: "phone-lan".into(),
            message: "balcony hot".into(),
            actor: "agent".into(),
            priority: Some(0),
            enabled: Some(true),
            ..Default::default()
        },
    ];
    d.leases = vec![Lease {
        cap: "disk_free_mb".into(),
        rule: "goal-disk-free-lt-200".into(),
        actor: "agent".into(),
        granted: 1_766_500_200,
    }];
    d.grants = vec![
        GrantRow {
            seq: 1,
            ts: 1_766_500_200,
            op: "grant".into(),
            cap: "disk_free_mb".into(),
            rule: "goal-disk-free-lt-200".into(),
            actor: "agent".into(),
            reason: "nl-cap-grant".into(),
        },
        GrantRow {
            seq: 2,
            ts: 1_766_500_260,
            op: "release".into(),
            cap: "disk_free_mb".into(),
            rule: "goal-disk-free-lt-200".into(),
            actor: "system".into(),
            reason: "caps:release".into(),
        },
    ];
    d.skills = vec![SkillDraft {
        name: "aos-fix-goal-exec-qemu-fix".into(),
        status: "draft".into(),
        gate: "hold:attribution".into(),
        success: Some(3),
        failure: Some(1),
    }];
    d.services = SERVICE_NAMES
        .iter()
        .map(|s| (s.to_string(), if *s == "aos-core" || *s == "dropbear" { "active".to_string() } else { "inactive".to_string() }))
        .collect();
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FontSet;
    use crate::state::{AgentState, Data, ModelIdentity, UiState, VIEW_COUNT};

    fn demo_ui(w: usize, h: usize) -> UiState {
        let mut ui = UiState::new(w, h, demo_data(), 1_766_500_300);
        ui.ipc_connected = true;
        ui.agent_state = AgentState::Ready;
        ui.model = Some(ModelIdentity {
            provider: "aos-local".into(),
            model: "Bonsai-2-27B".into(),
            state: "ready".into(),
        });
        ui.msgs = 2;
        ui.chat.push(crate::state::ChatMsg {
            role: crate::state::ChatRole::You,
            text: "查看能力".into(),
            time: "12:00:01".into(),
        });
        ui.chat.push(crate::state::ChatMsg {
            role: crate::state::ChatRole::Aos,
            text: "CAP_STATUS caps_dir=/var/lib/aos/goal/caps goal_dir=/var/lib/aos/goal manifest_total=14 manifest_available=12 leases=1 grants=2 notify_lan=ok core=/run/aos/aos-core.sock".into(),
            time: "12:00:01".into(),
        });
        ui
    }

    const SIZES: [(usize, usize); 6] = [
        (2560, 1600),
        (2560, 1440),
        (1920, 1080),
        (1366, 768),
        (1024, 768),
        (800, 600),
    ];

    #[test]
    fn layout_fits_both_reference_sizes_without_overflow() {
        let font = FontSet::embedded();
        for (w, h) in SIZES {
            let l = compute_layout(w, h, font);
            assert!(l.topbar.inside_canvas(w, h), "{w}x{h} topbar 越界: {:?}", l.topbar);
            assert!(l.main.inside_canvas(w, h), "{w}x{h} main 越界: {:?}", l.main);
            assert!(l.dock.inside_canvas(w, h), "{w}x{h} dock 越界: {:?}", l.dock);
            assert!(l.input.inside_canvas(w, h), "{w}x{h} input 越界: {:?}", l.input);
            assert!(l.main.w > l.dock.w, "{w}x{h} 主区应宽于坞");
            assert!(l.main.x + l.main.w < l.dock.x, "{w}x{h} 主区与坞不应重叠");
            assert!(l.main.bottom() <= l.input.y, "{w}x{h} 主区不应压到输入行");
            assert!(l.main.bottom() <= l.dock.bottom() && l.dock.bottom() <= l.input.y, "{w}x{h} 坞不应压到输入行");
            // 72% / 28% 比例（±2px 舍入）
            let inner = (w as i32 - 2 * l.margin - l.margin) as f32;
            let ratio = l.main.w as f32 / inner;
            assert!((ratio - 0.72).abs() < 0.02, "{w}x{h} 主区占比 {ratio}");
            // 字号档位：h >= 1400 → hero 40 / body 26 / label 18；h < 1400 → hero 26 / body 18 / label 14
            let px = |face: usize| font.faces[face].px;
            let (hero, body, label) = if h >= 1400 { (40, 26, 18) } else { (26, 18, 14) };
            assert_eq!(px(l.faces.title), hero, "{w}x{h} hero 字号");
            assert_eq!(px(l.faces.body), body, "{w}x{h} body 字号");
            assert_eq!(px(l.faces.small), label, "{w}x{h} label 字号");
            // 顶栏容得下 hero 字、输入行容得下 body 字（上下不裁切）
            assert!(l.topbar.h >= l.faces.lh_title as i32, "{w}x{h} 顶栏高 {} < hero 行高 {}", l.topbar.h, l.faces.lh_title);
            assert!(l.input.h >= l.faces.lh_body as i32, "{w}x{h} 输入行高 {} < body 行高 {}", l.input.h, l.faces.lh_body);
            // 主区标题行（hero）不压到右侧副标题（label）
            let content_w = l.main.w - 2 * l.pad;
            let title_w = font.measure(l.faces.title, "SYSTEM // SYSTEM") as i32;
            let sub_w = font.measure(l.faces.small, "SERVICES + DISK + MODEL") as i32;
            assert!(title_w + sub_w + l.pad <= content_w, "{w}x{h} 主区标题与副标题重叠: {title_w}+{sub_w} > {content_w}");
        }
    }

    #[test]
    fn dock_cards_fit_content_without_overflow_or_overlap() {
        let font = FontSet::embedded();
        for (w, h) in [(2560usize, 1600usize), (2560, 1440), (1920, 1080), (1366, 768), (1024, 768)] {
            let l = compute_layout(w, h, font);
            let rects = dock_card_rects(&l);
            assert_eq!(rects.len(), 5);
            let lh_small = l.faces.lh_small as i32;
            let lh_body = l.faces.lh_body as i32;
            for (i, r) in rects.iter().enumerate() {
                assert!(r.inside_canvas(w, h), "{w}x{h} card {i} 越界: {r:?}");
                assert!(
                    r.x >= l.dock.x && r.right() <= l.dock.right() && r.y >= l.dock.y && r.bottom() <= l.dock.bottom(),
                    "{w}x{h} card {i} 超出坞: {r:?}"
                );
                if i > 0 {
                    assert_eq!(r.y, rects[i - 1].bottom() + l.pad / 2, "{w}x{h} card {i} 与上一张间距应为 pad/2");
                }
            }
            // 卡片内容区高度（与 draw_card 同口径）：card.h - (lh_small + pad/2) - pad/4 - pad/4
            let content = |r: &Rect| -> i32 { r.h - (lh_small + l.pad / 2) - l.pad / 4 - l.pad / 4 };
            let rows = |r: &Rect| -> i32 { content(r) / lh_small.max(1) };
            // AGENT STATE：状态词(body) + 3 行 label 必须放得下
            assert!(
                content(&rects[0]) >= lh_body + 3 * lh_small,
                "{w}x{h} AGENT STATE 溢出: content={} < {}",
                content(&rects[0]),
                lh_body + 3 * lh_small
            );
            // KEYS：6 行键位全部可见
            assert!(rows(&rects[4]) >= 6, "{w}x{h} KEYS 可见行 {} < 6", rows(&rects[4]));
            // LEASES：TOTAL + 2 条 × 2 行
            assert!(rows(&rects[3]) >= 5, "{w}x{h} LEASES 可见行 {} < 5", rows(&rects[3]));
            // GOALS：1600p/大屏 TOTAL + 3 条 × 2 行；768p 至少 5 行
            let need_goals = if h >= 1080 { 7 } else { 5 };
            assert!(rows(&rects[2]) >= need_goals, "{w}x{h} GOALS 可见行 {} < {need_goals}", rows(&rects[2]));
            // NOTIFICATIONS：1600p/大屏 5 条 × 2 行 = 10 行；768p 至少 3 条 × 2 行 = 6 行
            let need_notif = if h >= 1080 { 10 } else { 6 };
            assert!(rows(&rects[1]) >= need_notif, "{w}x{h} NOTIFICATIONS 可见行 {} < {need_notif}", rows(&rects[1]));
        }
    }

    #[test]
    fn chat_body_wraps_within_main_width_at_both_tiers() {
        let font = FontSet::embedded();
        for (w, h) in [(2560usize, 1600usize), (1024, 768)] {
            let l = compute_layout(w, h, font);
            let mut ui = demo_ui(w, h);
            for i in 0..30 {
                ui.chat.push(crate::state::ChatMsg {
                    role: crate::state::ChatRole::Aos,
                    text: format!(
                        "line {i} THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 CAP_STATUS caps_dir=/var/lib/aos/goal/caps leases=2 grants=4"
                    ),
                    time: "12:00:00".into(),
                });
            }
            let content_w = l.main.w - 2 * l.pad;
            let lines = build_chat_lines(font, &l, &ui, content_w);
            for ln in &lines {
                let wpx = font.measure(l.faces.body, &ln.text);
                assert!(wpx <= content_w as usize, "{w}x{h} 折行越界 {wpx} > {content_w}: {}", ln.text);
            }
            // 长聊天滚动：夹紧后重绘不 panic，PgUp 后仍可回滚
            ui.scroll[View::Chat.index()] = usize::MAX / 2;
            let _ = render_and_measure(&mut ui, font);
            let clamped = ui.scroll[View::Chat.index()];
            assert!(clamped > 0 && clamped < lines.len(), "{w}x{h} 滚动量应被夹紧: {clamped}/{}", lines.len());
            // 顶部时 PgDn 向下（scroll 减小），再 PgUp 向上（scroll 增大）；重绘不 panic
            let _ = ui.handle_key(crate::input::Key::PgDn);
            let after_pgdn = ui.scroll[View::Chat.index()];
            assert!(after_pgdn < clamped, "{w}x{h} PgDn 应向下滚动: {after_pgdn} !< {clamped}");
            let _ = render_and_measure(&mut ui, font);
            let _ = ui.handle_key(crate::input::Key::PgUp);
            assert!(ui.scroll[View::Chat.index()] > after_pgdn, "{w}x{h} PgUp 应向上滚动");
            let _ = render_and_measure(&mut ui, font);
        }
    }

    #[test]
    fn topbar_hides_hostname_in_narrow_tier_and_shows_it_at_1600p() {
        let font = FontSet::embedded();
        // 窄档（1024×768）：顶栏只留 AOS // DESKTOP，hostname 变化不影响任何像素
        let mut a = demo_ui(1024, 768);
        let mut b = demo_ui(1024, 768);
        a.data.hostname = "aos-strict-very-long-hostname".into();
        b.data.hostname = "x".into();
        let pa = render_and_measure(&mut a, font).to_ppm();
        let pb = render_and_measure(&mut b, font).to_ppm();
        assert_eq!(pa, pb, "窄档顶栏应隐藏 hostname（避免截断后贴住 F1 标签）");
        // 1366×768 同样属窄档（k < 0.6 且 w < 1400）
        let mut c = demo_ui(1366, 768);
        let mut d = demo_ui(1366, 768);
        c.data.hostname = "aos-strict-very-long-hostname".into();
        d.data.hostname = "x".into();
        assert_eq!(
            render_and_measure(&mut c, font).to_ppm(),
            render_and_measure(&mut d, font).to_ppm(),
            "1366×768 顶栏应隐藏 hostname"
        );
        // 1600p 档位：hostname 正常显示
        let mut e = demo_ui(2560, 1600);
        let mut f = demo_ui(2560, 1600);
        e.data.hostname = "aos-strict-very-long-hostname".into();
        f.data.hostname = "x".into();
        let pe = render_and_measure(&mut e, font).to_ppm();
        let pf = render_and_measure(&mut f, font).to_ppm();
        assert_ne!(pe, pf, "1600p 顶栏应显示 hostname");
    }

    #[test]
    fn help_overlay_stays_within_its_rect_at_all_tiers() {
        let font = FontSet::embedded();
        for (w, h) in [(2560usize, 1600usize), (1920, 1080), (1024, 768), (1366, 768), (800, 600)] {
            let mut ui = demo_ui(w, h);
            let base = render_and_measure(&mut ui, font);
            ui.help_open = true;
            let with_help = render_and_measure(&mut ui, font);
            let hw = (w as f32 * 0.62).round() as i32;
            let hh = (h as f32 * 0.72).round() as i32;
            let hx = (w as i32 - hw) / 2;
            let hy = (h as i32 - hh) / 2;
            assert!(hx >= 0 && hy >= 0 && hx + hw <= w as i32 && hy + hh <= h as i32);
            // 打开 help 时底输入行右侧提示会切到 "ESC close help"（预期差异）；除此之外的像素变化
            // 必须全部落在浮层矩形内（含文字、分隔线、角标），即浮层内容不越界。
            let input_top = compute_layout(w, h, font).input.y;
            let mut diff_overlay = 0usize;
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let i = (y as usize * w + x as usize) * 3;
                    if base.px[i..i + 3] != with_help.px[i..i + 3] {
                        let in_overlay = x >= hx && x < hx + hw && y >= hy && y < hy + hh;
                        if in_overlay {
                            diff_overlay += 1;
                        } else {
                            assert!(
                                y >= input_top,
                                "{w}x{h} help 浮层越界像素 ({x},{y}) 不在 ({hx},{hy},{hw},{hh})"
                            );
                        }
                    }
                }
            }
            assert!(diff_overlay > 1000, "{w}x{h} help 浮层应有实际绘制（浮层内差异像素 {diff_overlay}）");
        }
    }

    #[test]
    fn render_both_sizes_has_ink_and_amber() {
        let font = FontSet::embedded();
        for (w, h) in [(2560usize, 1600usize), (1024, 768), (1366, 768)] {
            let mut ui = demo_ui(w, h);
            let c = render_and_measure(&mut ui, font);
            assert_eq!(c.w, w);
            assert_eq!(c.h, h);
            let st = c.stats();
            assert!(st.nonblack_pct >= 1, "{w}x{h} nonblack_pct={} 应 ≥1", st.nonblack_pct);
            assert!(st.amber_px > 0, "{w}x{h} amber_px 应 >0: {:?}", st);
            assert_eq!(ui.frame, st, "render_and_measure 应回写 frame 统计");
            // P6 PPM 头部与像素数
            let ppm = c.to_ppm();
            assert!(ppm.starts_with(format!("P6\n{w} {h}\n255\n").as_bytes()));
            assert_eq!(ppm.len(), format!("P6\n{w} {h}\n255\n").len() + w * h * 3);
        }
    }

    #[test]
    fn every_view_renders_without_panic_and_differs() {
        let font = FontSet::embedded();
        for (w, h) in [(2560usize, 1600usize), (1024, 768)] {
            let mut ui = demo_ui(w, h);
            let mut hashes = Vec::new();
            for view in View::ALL {
                ui.view = view;
                let c = render_and_measure(&mut ui, font);
                assert!(c.stats().amber_px > 0, "{w}x{h} {} 应含 amber", view.name());
                // 简单 FNV 指纹，验证不同视图画面不同
                let mut hsh: u64 = 1469598103934665603;
                for b in c.px.iter().step_by(997) {
                    hsh ^= *b as u64;
                    hsh = hsh.wrapping_mul(1099511628211);
                }
                hashes.push(hsh);
            }
            hashes.sort_unstable();
            hashes.dedup();
            assert_eq!(hashes.len(), VIEW_COUNT, "{w}x{h} 六个视图画面应各不相同");
        }
    }

    #[test]
    fn empty_data_renders_placeholders_without_panic() {
        let font = FontSet::embedded();
        let mut ui = UiState::new(1024, 768, Data::default(), 1_700_000_000);
        for view in View::ALL {
            ui.view = view;
            let c = render_and_measure(&mut ui, font);
            assert!(c.stats().nonblack_pct >= 1, "{} 空数据仍应有界面", view.name());
        }
        // :help 浮层
        ui.help_open = true;
        let c = render_and_measure(&mut ui, font);
        assert!(c.stats().amber_px > 0);
    }

    #[test]
    fn long_chat_and_many_rows_clamp_scroll_without_panic() {
        let font = FontSet::embedded();
        let mut ui = demo_ui(1024, 768);
        for i in 0..40 {
            ui.chat.push(crate::state::ChatMsg {
                role: crate::state::ChatRole::Aos,
                text: format!("line {i} THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789"),
                time: "12:00:00".into(),
            });
        }
        ui.scroll[View::Chat.index()] = 9999;
        let _ = render_and_measure(&mut ui, font);
        assert!(ui.scroll[View::Chat.index()] <= 400, "滚动量应被夹紧");
        for view in [View::Alerts, View::Goals, View::Caps, View::Mind, View::System] {
            ui.view = view;
            ui.scroll[view.index()] = 9999;
            let _ = render_and_measure(&mut ui, font);
        }
        // PgUp/PgDn 不 panic
        let _ = ui.handle_key(crate::input::Key::PgUp);
        let _ = ui.handle_key(crate::input::Key::PgDn);
        ui.view = View::Chat;
        let _ = ui.handle_key(crate::input::Key::PgUp);
        let _ = ui.handle_key(crate::input::Key::PgDn);
        let _ = render_and_measure(&mut ui, font);
    }

    #[test]
    fn view_switching_changes_pixels() {
        let font = FontSet::embedded();
        let mut ui = demo_ui(1024, 768);
        ui.view = View::Chat;
        let chat = render_and_measure(&mut ui, font).to_ppm();
        ui.view = View::Caps;
        let caps = render_and_measure(&mut ui, font).to_ppm();
        assert_eq!(chat.len(), caps.len());
        let diff = chat.iter().zip(caps.iter()).filter(|(a, b)| a != b).count();
        assert!(diff > 1000, "切换视图应真实重绘（差异字节 {diff}）");
    }
}
