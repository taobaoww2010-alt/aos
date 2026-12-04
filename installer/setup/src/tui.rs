//! TUI 向导（crossterm）：GUI 不可用或无显卡环境下的兜底界面。
//! 绘制风格仿 v1（单屏卡片 + 上下移动/左右切换），流程改为六步向导：
//! 地区 → 磁盘 → 加密 → 账户 → 网络 → 确认 → 执行 → 完成/失败（r 续跑）。

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Duration;

use aos_installer_core::partition::{DiskInfo, ESP_GUID, SECTOR};
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::queue;
use crossterm::style::{Color, Print, ResetColor, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};

use crate::engine::{Engine, EngineEvent, ProcessExecutor, RunOptions, STEPS};
use crate::probe::{self, SystemProbe};
use crate::wizard::{RowKind, TABS, Wizard};

// Tokyo Night（与 v1 一致的观感）
const BG: Color = Color::Rgb { r: 0x1a, g: 0x1b, b: 0x26 };
const CARD: Color = Color::Rgb { r: 0x1f, g: 0x23, b: 0x35 };
const BORDER: Color = Color::Rgb { r: 0x3b, g: 0x42, b: 0x61 };
const FG: Color = Color::Rgb { r: 0xc0, g: 0xca, b: 0xf5 };
const VALUE: Color = Color::Rgb { r: 0x9a, g: 0xa5, b: 0xce };
const MUTED: Color = Color::Rgb { r: 0x56, g: 0x5f, b: 0x89 };
const ACCENT: Color = Color::Rgb { r: 0x7d, g: 0xcf, b: 0xff };
const PURPLE: Color = Color::Rgb { r: 0xbb, g: 0x9a, b: 0xf7 };
const GREEN: Color = Color::Rgb { r: 0x9e, g: 0xce, b: 0x6a };
const YELLOW: Color = Color::Rgb { r: 0xe0, g: 0xaf, b: 0x68 };
const RED: Color = Color::Rgb { r: 0xf7, g: 0x76, b: 0x8e };

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepSt {
    Pending,
    Running,
    Ok,
    Skipped,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Wizard,
    Confirm,
    Installing,
    Done,
    Failed,
}

struct App {
    probe: Box<dyn SystemProbe>,
    wiz: Wizard,
    stage: Option<String>,
    tab: usize,
    cursor: usize,
    editing: bool,
    input: String,
    secret: bool,
    confirm_word: String,
    error: String,
    screen: Screen,
    steps: Vec<StepSt>,
    percent: u32,
    logs: Vec<String>,
    show_logs: bool,
    rx: Option<Receiver<EngineEvent>>,
    fin: Option<Receiver<Result<(), String>>>,
    tick: usize,
}

impl App {
    fn new(probe: Box<dyn SystemProbe>, images_dir: String) -> Result<Self, String> {
        let stage = probe.stage_device();
        let mut wiz = Wizard::new(&*probe);
        wiz.images_dir = images_dir;
        let steps = vec![StepSt::Pending; STEPS.len()];
        Ok(Self {
            probe,
            wiz,
            stage,
            tab: 0,
            cursor: 0,
            editing: false,
            input: String::new(),
            secret: false,
            confirm_word: String::new(),
            error: String::new(),
            screen: Screen::Wizard,
            steps,
            percent: 0,
            logs: Vec::new(),
            show_logs: false,
            rx: None,
            fin: None,
            tick: 0,
        })
    }

    /// 当前磁盘的分区简图（磁盘步骤展示用）
    fn map_lines(&self) -> Vec<String> {
        match self.wiz.selected_disk() {
            Some(d) => match self.probe.disk_layout(&d.path) {
                Ok(layout) => {
                    let stage_num = self.stage.as_deref().and_then(probe::part_num);
                    render_disk_map(&layout, stage_num, 56)
                }
                Err(e) => vec![format!("读取分区布局失败: {e}")],
            },
            None => Vec::new(),
        }
    }

    fn rows(&self) -> Vec<crate::wizard::Row> {
        if self.tab == 1 {
            self.wiz.tab_rows(self.tab, &self.map_lines())
        } else {
            self.wiz.tab_rows(self.tab, &[])
        }
    }

    fn apply_ev(&mut self, ev: EngineEvent) {
        match ev {
            EngineEvent::StepStarted { step, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = StepSt::Running;
                }
            }
            EngineEvent::StepDone { step, skipped, percent, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = if skipped { StepSt::Skipped } else { StepSt::Ok };
                }
                self.percent = percent;
            }
            EngineEvent::StepFailed { step, error, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = StepSt::Failed;
                }
                self.error = error;
            }
            EngineEvent::Log(line) => {
                log_to_file(&line);
                self.logs.push(line);
                if self.logs.len() > 500 {
                    self.logs.remove(0);
                }
            }
        }
    }

    fn poll_events(&mut self) {
        // take 出 Receiver 再消费，避免与 &mut self 借用冲突
        if let Some(rx) = self.rx.take() {
            while let Ok(ev) = rx.try_recv() {
                self.apply_ev(ev);
            }
            self.rx = Some(rx);
        }
        if let Some(fin) = self.fin.take() {
            match fin.try_recv() {
                Ok(res) => {
                    // 收尾前把事件通道里剩余的行收干净
                    if let Some(rx) = self.rx.take() {
                        while let Ok(ev) = rx.try_recv() {
                            self.apply_ev(ev);
                        }
                    }
                    self.fin = None;
                    match res {
                        Ok(()) => {
                            self.percent = 100;
                            self.screen = Screen::Done;
                        }
                        Err(e) => {
                            if self.error.is_empty() {
                                self.error = e;
                            }
                            self.screen = Screen::Failed;
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.fin = None;
                    if self.screen == Screen::Installing {
                        self.error = "引擎线程异常退出".into();
                        self.screen = Screen::Failed;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.fin = Some(fin);
                }
            }
        }
    }

    fn start_install(&mut self) {
        let plan = match self.wiz.build_plan(self.stage.clone()) {
            Ok(p) => p,
            Err(e) => {
                self.error = e;
                self.screen = Screen::Wizard;
                return;
            }
        };
        self.steps = vec![StepSt::Pending; STEPS.len()];
        self.percent = 0;
        self.error.clear();
        let (ev_tx, ev_rx): (Sender<EngineEvent>, Receiver<EngineEvent>) = channel();
        let (fin_tx, fin_rx): (Sender<Result<(), String>>, Receiver<Result<(), String>>) = channel();
        thread::spawn(move || {
            let r = Engine::new(Box::new(ProcessExecutor), probe::default_probe(), RunOptions::default())
                .map_err(|e| e.to_string())
                .and_then(|mut e| e.run(&plan, &ev_tx));
            let _ = fin_tx.send(r);
        });
        self.rx = Some(ev_rx);
        self.fin = Some(fin_rx);
        self.screen = Screen::Installing;
    }

    fn quit(&self) -> ! {
        let _ = restore_terminal();
        std::process::exit(0);
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match self.screen {
            Screen::Wizard => self.handle_wizard_key(key, ctrl),
            Screen::Confirm => match key.code {
                KeyCode::Esc => {
                    self.confirm_word.clear();
                    self.screen = Screen::Wizard;
                    self.tab = TABS.len() - 1;
                }
                KeyCode::Backspace => {
                    self.confirm_word.pop();
                }
                KeyCode::Enter => {
                    if self.confirm_word.trim() == "install" {
                        self.start_install();
                    } else {
                        self.confirm_word.clear();
                    }
                }
                KeyCode::Char(c) => self.confirm_word.push(c),
                _ => {}
            },
            Screen::Installing => {
                if key.code == KeyCode::Char('l') {
                    self.show_logs = !self.show_logs;
                }
            }
            Screen::Done => {
                if key.code == KeyCode::Enter {
                    let _ = restore_terminal();
                    let _ = std::process::Command::new("systemctl").arg("reboot").status();
                    std::process::exit(0);
                }
            }
            Screen::Failed => match key.code {
                // r：从失败步骤续跑（state.json 保证幂等）
                KeyCode::Char('r') => self.start_install(),
                KeyCode::Esc => {
                    self.screen = Screen::Wizard;
                    self.error.clear();
                    self.tab = 0;
                }
                KeyCode::Char('q') | KeyCode::Enter => self.quit(),
                _ => {}
            },
        }
    }

    fn handle_wizard_key(&mut self, key: KeyEvent, ctrl: bool) {
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit();
        }
        if self.editing {
            match key.code {
                KeyCode::Esc => {
                    self.editing = false;
                    self.input.clear();
                }
                KeyCode::Backspace => {
                    self.input.pop();
                }
                KeyCode::Enter => {
                    let Some(field) = self.wiz.field_at(self.tab, self.cursor) else {
                        self.editing = false;
                        return;
                    };
                    self.wiz.set_field(field, std::mem::take(&mut self.input));
                    self.editing = false;
                    self.error = self.wiz.validate().join("；");
                }
                KeyCode::Char(c) if !c.is_control() => self.input.push(c),
                _ => {}
            }
            return;
        }
        let rows = self.rows();
        match key.code {
            KeyCode::Char('q') => self.quit(),
            KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                if !rows.is_empty() {
                    self.cursor = (self.cursor + 1) % rows.len();
                }
            }
            KeyCode::BackTab => {
                if !rows.is_empty() {
                    self.cursor = (self.cursor + rows.len() - 1) % rows.len();
                }
            }
            KeyCode::Left => self.wiz.cycle(self.tab, self.cursor, -1),
            KeyCode::Right => self.wiz.cycle(self.tab, self.cursor, 1),
            KeyCode::Enter => {
                let kind = rows.get(self.cursor).map(|r| r.kind);
                match kind {
                    Some(RowKind::Text) | Some(RowKind::Secret) => {
                        let field = self.wiz.field_at(self.tab, self.cursor).expect("text 行必有字段映射");
                        self.input = self.wiz.field_value(field);
                        self.secret = kind == Some(RowKind::Secret);
                        self.editing = true;
                        self.error.clear();
                    }
                    Some(RowKind::Toggle) => self.wiz.cycle(self.tab, self.cursor, 1),
                    _ => self.next_tab(),
                }
            }
            KeyCode::Esc => {
                if self.tab == 0 {
                    self.quit();
                } else {
                    self.tab -= 1;
                    self.cursor = 0;
                }
            }
            _ => {}
        }
    }

    fn next_tab(&mut self) {
        if self.tab + 1 < TABS.len() {
            self.tab += 1;
            self.cursor = 0;
            self.error.clear();
            if self.tab == TABS.len() - 1 {
                // 进入确认页前整体校验一次
                let errs = self.wiz.validate();
                if !errs.is_empty() {
                    self.error = errs.join("；");
                    self.tab = TABS.len() - 2;
                }
            }
        } else {
            self.confirm_word.clear();
            self.screen = Screen::Confirm;
        }
    }
}

fn restore_terminal() -> std::io::Result<()> {
    let mut out = std::io::stdout();
    execute!(out, Show, LeaveAlternateScreen, ResetColor)?;
    terminal::disable_raw_mode()
}

// ---------------------------------------------------------------------------
// 磁盘简图（纯函数，可单测）
// ---------------------------------------------------------------------------

/// 把分区表画成一条等比 ASCII 带 + 明细行。
/// 图例：# AOS 残留 / S 暂存 / E ESP / W Windows 或其他 / R Recovery / . 空闲
pub fn render_disk_map(d: &DiskInfo, stage_num: Option<u32>, width: usize) -> Vec<String> {
    let width = width.clamp(20, 120);
    let last_end = d.parts.iter().map(|p| p.end()).max().unwrap_or(0);
    let total = (d.size / SECTOR).max(last_end).max(1);
    let mut bar: Vec<char> = vec!['.'; width];
    for p in &d.parts {
        let s = ((p.start.min(total) as f64 / total as f64) * width as f64) as usize;
        let e = ((p.end().min(total) as f64 / total as f64) * width as f64).ceil() as usize;
        let ch = if p.is_recovery() {
            'R'
        } else if Some(p.num) == stage_num {
            'S'
        } else if p.is_aos() {
            '#'
        } else if p.type_guid.eq_ignore_ascii_case(ESP_GUID) {
            'E'
        } else {
            'W'
        };
        for cell in bar.iter_mut().take(e.min(width)).skip(s.min(width)) {
            *cell = ch;
        }
    }
    let mut out = vec![format!("{} [{}]", d.path, bar.iter().collect::<String>())];
    out.push("  # AOS残留  S 暂存  E ESP  W Windows/其他  R Recovery  . 空闲".into());
    for p in &d.parts {
        let name: String = p.name.chars().take(10).collect();
        out.push(format!(
            "  {:>3} {:<10} {:<8} {:>8}",
            p.num,
            name,
            p.fstype.as_deref().unwrap_or("-"),
            gib(p.size * SECTOR)
        ));
    }
    match stage_num.and_then(|sn| d.gap_before_stage(sn)) {
        Some((gs, ge)) => out.push(format!("  暂存分区前空闲: {}", gib((ge - gs) * SECTOR))),
        None if stage_num.is_some() => out.push("  ⚠ 暂存分区之前没有空闲空间".into()),
        None => out.push("  ⚠ 未找到暂存分区（AOSSTAGE）".into()),
    }
    out
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

fn card_dims(w: u16, h: u16, need: u16) -> (u16, u16, u16, u16) {
    let cw = 78.min(w.saturating_sub(4)).max(40);
    let ch = need.min(h.saturating_sub(2)).max(12);
    ((w - cw) / 2, (h - ch) / 2, cw, ch)
}

fn draw_card(out: &mut impl Write, x: u16, y: u16, cw: u16, ch: u16, title: &str) -> std::io::Result<()> {
    queue!(out, SetBackgroundColor(CARD))?;
    for row in 0..ch {
        queue!(out, MoveTo(x, y + row))?;
        for _ in 0..cw {
            queue!(out, Print(" "))?;
        }
    }
    queue!(out, SetForegroundColor(BORDER), MoveTo(x, y), Print("╭"))?;
    for col in 1..cw - 1 {
        queue!(out, MoveTo(x + col, y), Print("─"))?;
    }
    queue!(out, MoveTo(x + cw - 1, y), Print("╮"))?;
    for row in 1..ch - 1 {
        queue!(out, MoveTo(x, y + row), Print("│"), MoveTo(x + cw - 1, y + row), Print("│"))?;
    }
    queue!(out, MoveTo(x, y + ch - 1), Print("╰"))?;
    for col in 1..cw - 1 {
        queue!(out, MoveTo(x + col, y + ch - 1), Print("─"))?;
    }
    queue!(
        out,
        MoveTo(x + cw - 1, y + ch - 1),
        Print("╯"),
        MoveTo(x + 2, y),
        SetBackgroundColor(BG),
        Print("─"),
        SetForegroundColor(ACCENT),
        Print(format!(" {title} ")),
        SetBackgroundColor(CARD),
        SetForegroundColor(BORDER),
        Print("─")
    )?;
    Ok(())
}

fn put(out: &mut impl Write, x: u16, y: u16, text: &str, color: Color) -> std::io::Result<()> {
    queue!(out, MoveTo(x, y), SetForegroundColor(color), Print(text))?;
    Ok(())
}

fn clip(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

fn draw(out: &mut impl Write, app: &App) -> std::io::Result<()> {
    let (w, h) = terminal::size().unwrap_or((80, 24));
    queue!(out, SetBackgroundColor(BG), Clear(ClearType::All))?;
    match app.screen {
        Screen::Wizard => draw_wizard(out, app, w, h)?,
        Screen::Confirm => draw_confirm(out, app, w, h)?,
        Screen::Installing | Screen::Done | Screen::Failed => draw_progress(out, app, w, h)?,
    }
    queue!(out, ResetColor)?;
    out.flush()
}

fn draw_tab_header(out: &mut impl Write, app: &App, x: u16, y: u16) -> std::io::Result<()> {
    let mut col = x + 3;
    for (i, t) in TABS.iter().enumerate() {
        let mark = if i == app.tab { "▸" } else { " " };
        let color = if i == app.tab { ACCENT } else if i < app.tab { GREEN } else { MUTED };
        let text = format!("{mark}{} {}", i + 1, t);
        put(out, col, y, &text, color)?;
        col += text.chars().count() as u16 + 2;
    }
    Ok(())
}

fn draw_wizard(out: &mut impl Write, app: &App, w: u16, h: u16) -> std::io::Result<()> {
    let rows = app.rows();
    let need = (10 + rows.len() as u16).min(24);
    let (x, y, cw, ch) = card_dims(w, h, need);
    draw_card(out, x, y, cw, ch, "AOS 首启安装")?;
    draw_tab_header(out, app, x, y + 2)?;

    if app.tab == TABS.len() - 1 {
        // 确认页：摘要列表
        for (i, (k, v)) in app.wiz.summary_lines().iter().enumerate() {
            let ry = y + 4 + i as u16;
            if ry >= y + ch - 3 {
                break;
            }
            put(out, x + 3, ry, &clip(k, 16), MUTED)?;
            put(out, x + 22, ry, &clip(v, cw as usize - 26), FG)?;
        }
        put(out, x + 3, y + ch - 3, "Enter 确认并开始安装    Esc 返回修改", MUTED)?;
    } else {
        for (i, r) in rows.iter().enumerate() {
            let ry = y + 4 + i as u16;
            if ry >= y + ch - 3 {
                break;
            }
            let selected = i == app.cursor;
            match r.kind {
                RowKind::Static => put(out, x + 5, ry, &clip(&r.value, cw as usize - 8), MUTED)?,
                _ => {
                    put(out, x + 1, ry, if selected { "▸" } else { " " }, PURPLE)?;
                    put(out, x + 3, ry, &r.label, if selected { FG } else { MUTED })?;
                    let shown = if selected && r.kind == RowKind::Cycle { format!("◂ {} ▸", r.value) } else { r.value.clone() };
                    put(out, x + 23, ry, &clip(&shown, cw as usize - 26), if selected { ACCENT } else { VALUE })?;
                }
            }
        }
        if app.editing {
            if let Some(r) = rows.get(app.cursor) {
                let ry = y + 4 + app.cursor as u16;
                let shown: String = if app.secret { "•".repeat(app.input.chars().count()) } else { app.input.clone() };
                queue!(out, SetBackgroundColor(BG))?;
                for col in 20..cw.saturating_sub(2) {
                    queue!(out, MoveTo(x + col, ry), Print(" "))?;
                }
                put(out, x + 3, ry, &r.label, FG)?;
                put(out, x + 23, ry, &format!("{}▏", clip(&shown, cw as usize - 26)), GREEN)?;
                queue!(out, SetBackgroundColor(CARD))?;
            }
        }
        let hint = if app.editing {
            "Enter 确认输入    Esc 取消"
        } else {
            "↑/↓ 移动    ←/→ 修改    Enter 下一步/编辑    Esc 上一步    q 退出"
        };
        put(out, x + 3, y + ch - 3, hint, MUTED)?;
    }
    if !app.error.is_empty() {
        put(out, x + 3, y + ch - 2, &clip(&app.error, cw as usize - 6), YELLOW)?;
    }
    Ok(())
}

fn draw_confirm(out: &mut impl Write, app: &App, w: u16, h: u16) -> std::io::Result<()> {
    let (x, y, cw, ch) = card_dims(w, h, 18);
    draw_card(out, x, y, cw, ch, "确认安装")?;
    for (i, (k, v)) in app.wiz.summary_lines().iter().enumerate() {
        let ry = y + 3 + i as u16;
        put(out, x + 3, ry, &clip(k, 16), MUTED)?;
        put(out, x + 22, ry, &clip(v, cw as usize - 26), FG)?;
    }
    put(out, x + 3, y + ch - 5, "AOS 将使用这块盘的空闲空间，不会删除 Windows 分区与启动项。", GREEN)?;
    put(out, x + 3, y + ch - 4, "输入 install 并回车开始：", YELLOW)?;
    put(out, x + 3, y + ch - 3, &format!("{}▏", app.confirm_word), GREEN)?;
    put(out, x + 3, y + ch - 2, "Esc 返回修改", MUTED)?;
    Ok(())
}

fn draw_progress(out: &mut impl Write, app: &App, w: u16, h: u16) -> std::io::Result<()> {
    let (x, y, cw, ch) = card_dims(w, h, 24);
    let title = match app.screen {
        Screen::Done => "安装完成",
        Screen::Failed => "安装失败",
        _ => "正在安装",
    };
    draw_card(out, x, y, cw, ch, title)?;

    for (i, (_, name)) in STEPS.iter().enumerate() {
        let ry = y + 2 + i as u16;
        let (sym, color) = match app.steps.get(i).copied().unwrap_or(StepSt::Pending) {
            StepSt::Pending => ("○", MUTED),
            StepSt::Running => {
                let frames = ["◐", "◓", "◑", "◒"];
                (frames[(app.tick / 2) % 4], ACCENT)
            }
            StepSt::Ok => ("●", GREEN),
            StepSt::Skipped => ("✓", GREEN),
            StepSt::Failed => ("✕", RED),
        };
        put(out, x + 3, ry, sym, color)?;
        put(out, x + 5, ry, name, FG)?;
    }

    // 进度条
    let bar_w = (cw - 16) as usize;
    let filled = bar_w * app.percent as usize / 100;
    let bar: String = std::iter::repeat('█').take(filled).chain(std::iter::repeat('░').take(bar_w - filled)).collect();
    put(out, x + 3, y + 2 + STEPS.len() as u16, &format!("[{bar}] {:>3}%", app.percent), ACCENT)?;

    // 日志区：默认尾部几行，l 键展开
    let log_top = y + 4 + STEPS.len() as u16;
    let max_lines = (y + ch - 4).saturating_sub(log_top) as usize;
    let tail_n = if app.show_logs { max_lines } else { max_lines.min(4) };
    let tail: Vec<&String> = app.logs.iter().rev().take(tail_n).collect();
    for (i, line) in tail.iter().rev().enumerate() {
        put(out, x + 3, log_top + i as u16, &clip(line, cw as usize - 6), MUTED)?;
    }

    match app.screen {
        Screen::Done => {
            put(out, x + 3, y + ch - 3, "安装完成。按 Enter 重启进入 AOS。", GREEN)?;
            put(out, x + 3, y + ch - 2, "日志：/run/aos-setup/install.log", MUTED)?;
        }
        Screen::Failed => {
            put(out, x + 3, y + ch - 4, &clip(&app.error, cw as usize - 6), RED)?;
            put(out, x + 3, y + ch - 3, "r 从失败步骤续跑    Esc 返回向导（改计划会安全重来）    q 退出", MUTED)?;
            put(out, x + 3, y + ch - 2, "暂存分区未删除，重启后会自动重入本向导。", YELLOW)?;
        }
        _ => {
            put(out, x + 3, y + ch - 2, "l 查看日志    请勿断电或拔盘", MUTED)?;
        }
    }
    Ok(())
}

fn log_to_file(line: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open("/run/aos-setup/install.log") {
        let _ = writeln!(f, "{line}");
    }
}

/// TUI 全流程入口。返回 Ok 表示正常退出（完成或用户主动退出）。
pub fn run_tui(entry_probe: Box<dyn SystemProbe>, images_dir: String) -> Result<(), String> {
    let mut app = App::new(entry_probe, images_dir)?;
    terminal::enable_raw_mode().map_err(|e| e.to_string())?;
    let mut out = std::io::stdout();
    execute!(out, EnterAlternateScreen, Hide).map_err(|e| e.to_string())?;

    loop {
        draw(&mut out, &app).map_err(|e| e.to_string())?;
        app.poll_events();
        if event::poll(Duration::from_millis(120)).map_err(|e| e.to_string())? {
            if let Event::Key(key) = event::read().map_err(|e| e.to_string())? {
                app.handle_key(key);
            }
        }
        app.tick = app.tick.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aos_installer_core::partition::{LINUX_GUID, MS_DATA_GUID, MS_RECOVERY_GUID, PartInfo};

    fn disk() -> DiskInfo {
        DiskInfo {
            path: "/dev/vda".into(),
            size: 100 << 30,
            parts: vec![
                PartInfo { num: 1, start: 2048, size: 1_048_576, name: "EFI".into(), type_guid: ESP_GUID.into(), fstype: Some("vfat".into()) },
                PartInfo { num: 2, start: 2_000_000, size: 40_000_000, name: "BasicData".into(), type_guid: MS_DATA_GUID.into(), fstype: Some("ntfs".into()) },
                PartInfo { num: 3, start: 42_100_000, size: 100_000, name: "Recovery".into(), type_guid: MS_RECOVERY_GUID.into(), fstype: None },
                PartInfo { num: 5, start: 60_000_000, size: 14_000_000, name: "AOSSTAGE".into(), type_guid: LINUX_GUID.into(), fstype: Some("ext4".into()) },
            ],
        }
    }

    #[test]
    fn disk_map_bar_and_legend() {
        let lines = render_disk_map(&disk(), Some(5), 40);
        let bar = lines[0].split('[').nth(1).unwrap().split(']').next().unwrap();
        assert_eq!(bar.chars().count(), 40);
        assert!(lines[0].starts_with("/dev/vda ["));
        // 暂存(S)、Recovery(R)、Windows(W)、空闲(.) 都要出现在等比色带上
        for ch in ['S', 'R', 'W', '.'] {
            assert!(bar.contains(ch), "bar={bar}");
        }
        assert!(lines[1].contains("AOS残留"));
        // 每个分区都有明细行
        let joined = lines.join("\n");
        assert!(joined.contains("  1 EFI"));
        assert!(joined.contains("ntfs"));
        assert!(joined.contains("Recovery"));
        assert!(joined.contains("AOSSTAGE"));
        // 空闲区间提示
        assert!(joined.contains("暂存分区前空闲"));
    }

    #[test]
    fn disk_map_missing_stage() {
        let lines = render_disk_map(&disk(), None, 40);
        assert!(lines.last().unwrap().contains("未找到暂存分区"));
    }

    #[test]
    fn disk_map_no_gap_warns() {
        let mut d = disk();
        // 暂存紧贴前一个分区 → 无空闲
        d.parts.iter_mut().for_each(|p| {
            if p.num == 5 {
                p.start = 42_200_000;
            }
        });
        let lines = render_disk_map(&d, Some(5), 40);
        assert!(lines.last().unwrap().contains("没有空闲空间"));
    }

    #[test]
    fn disk_map_width_clamped() {
        let lines = render_disk_map(&disk(), Some(5), 5); // 过小 → 钳到 20
        let bar = lines[0].split('[').nth(1).unwrap().split(']').next().unwrap();
        assert_eq!(bar.chars().count(), 20);
    }

    #[test]
    fn gib_formatting() {
        assert_eq!(gib(1 << 30), "1.0 GiB");
        assert_eq!(gib(1536 << 20), "1.5 GiB");
    }
}
