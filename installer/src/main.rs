// AOS 安装器（TUI）：单屏问答（语言 / 键盘 / 时区 / 磁盘 / 账户 / 加密）
// 确认后调用引擎，把镜像装到目标磁盘。无显卡环境或 GUI 启动失败时的兜底。

use aos_installer::{disk, engine};
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyModifiers},
    execute, queue,
    style::{Color, Print, ResetColor, SetBackgroundColor, SetForegroundColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};

use engine::{Encryption, EngineEvent, InstallMode, Options, StepState, STEPS};

// Tokyo Night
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

const LANGS: [(&str, bool); 2] = [("Chinese (Simplified)", true), ("English", false)];
const KEYBOARDS: [&str; 8] = ["us", "gb", "de", "fr", "es", "jp", "kr", "ru"];
const TIMEZONES: [&str; 8] = [
    "Asia/Shanghai",
    "Asia/Tokyo",
    "Asia/Singapore",
    "Europe/Berlin",
    "Europe/London",
    "America/New_York",
    "America/Los_Angeles",
    "UTC",
];
const ENCRYPTIONS: [(&str, Encryption); 3] = [
    ("Off — no disk encryption", Encryption::None),
    ("LUKS — encrypt disk (uses account password)", Encryption::Luks),
    ("TPM2 auto-unlock", Encryption::Tpm2),
];
const MODES: [(&str, InstallMode); 2] = [
    ("Erase entire disk", InstallMode::Erase),
    ("Alongside existing OS", InstallMode::Alongside),
];

const ROWS: usize = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Setup,
    Username,
    Password,
    LuksPass,
    Confirm,
    Installing,
    Done,
    Failed,
}

#[derive(Clone)]
struct Cfg {
    lang: usize,
    keyboard: usize,
    tz: usize,
    disk: usize,
    user: String,
    pass: String,
    enc: usize,
    luks_pass: String,
    mode: usize,
    confirm: String,
}

struct App {
    cfg: Cfg,
    cursor: usize,
    screen: Screen,
    input: String,
    disks: Vec<disk::Disk>,
    steps: [StepState; 5],
    logs: Vec<String>,
    rx: Option<Receiver<EngineEvent>>,
    error: String,
    tick: usize,
}

impl App {
    fn new(cfg: Cfg, disks: Vec<disk::Disk>, screen: Screen) -> Self {
        Self {
            cfg,
            cursor: 0,
            screen,
            input: String::new(),
            disks,
            steps: [StepState::Pending; 5],
            logs: Vec::new(),
            rx: None,
            error: String::new(),
            tick: 0,
        }
    }

    fn current_disk(&self) -> Option<&disk::Disk> {
        self.disks.get(self.cfg.disk)
    }

    fn options(&self, imgref: &str) -> Options {
        Options {
            disk: self
                .current_disk()
                .map(|d| d.path.clone())
                .unwrap_or_default(),
            lang_zh: LANGS[self.cfg.lang].1,
            keyboard: KEYBOARDS[self.cfg.keyboard].to_string(),
            timezone: TIMEZONES[self.cfg.tz].to_string(),
            username: self.cfg.user.clone(),
            password: self.cfg.pass.clone(),
            luks_pass: if ENCRYPTIONS[self.cfg.enc].1 == Encryption::Luks
                && self.cfg.luks_pass.is_empty()
            {
                self.cfg.pass.clone()
            } else {
                self.cfg.luks_pass.clone()
            },
            encryption: if self.cfg.mode == 1 {
                Encryption::None
            } else {
                ENCRYPTIONS[self.cfg.enc].1
            },
            mode: MODES[self.cfg.mode].1,
            imgref: imgref.to_string(),
            free: None,
            bootstrap: None,
        }
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args = if raw.is_empty() { cmdline_args() } else { raw };
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return;
    }

    let mut cfg = Cfg {
        lang: 0,
        keyboard: 0,
        tz: 0,
        disk: 0,
        user: "aos".to_string(),
        pass: String::new(),
        enc: 1,
        luks_pass: String::new(),
        mode: 0,
        confirm: String::new(),
    };
    let mut auto: Option<String> = None;
    let mut imgref = engine::DEFAULT_IMGREF.to_string();
    let mut reboot = false;
    let mut poweroff = false;

    let mut i = 0;
    while i < args.len() {
        let key_arg = args[i].as_str();
        let value = args.get(i + 1).cloned().unwrap_or_default();
        let takes_value = matches!(
            key_arg,
            "--auto" | "--user" | "--password" | "--lang" | "--keyboard" | "--tz" | "--enc"
                | "--luks-pass" | "--imgref" | "--mode"
        );
        match key_arg {
            "--auto" => auto = Some(value.clone()),
            "--user" => cfg.user = value.clone(),
            "--password" => cfg.pass = value.clone(),
            "--lang" => cfg.lang = usize::from(!value.starts_with('z')),
            "--keyboard" => {
                cfg.keyboard = KEYBOARDS.iter().position(|k| *k == value).unwrap_or(0)
            }
            "--tz" => cfg.tz = TIMEZONES.iter().position(|t| *t == value).unwrap_or(0),
            "--enc" => {
                cfg.enc = match value.as_str() {
                    "luks" => 1,
                    "tpm2" => 2,
                    _ => 0,
                }
            }
            "--luks-pass" => cfg.luks_pass = value.clone(),
            "--mode" => cfg.mode = usize::from(value == "alongside"),
            "--imgref" => imgref = value.clone(),
            "--reboot" => reboot = true,
            "--poweroff" => poweroff = true,
            _ => {}
        }
        i += if takes_value { 2 } else { 1 };
    }

    if let Some(disk_dev) = auto {
        run_auto(disk_dev, cfg, imgref, reboot, poweroff);
        return;
    }

    let disks: Vec<disk::Disk> = disk::list().into_iter().filter(|d| !d.live).collect();
    // 磁盘上已有分区时默认走「并存安装」，避免误擦除已有系统
    if let Some(d) = disks.first() {
        if d.partitions > 0 {
            cfg.mode = 1;
        }
    }
    let app = App::new(cfg, disks, Screen::Setup);
    if let Err(e) = run_tui(app, imgref) {
        let _ = restore_terminal();
        eprintln!("安装器异常退出：{e}");
        std::process::exit(1);
    }
}

fn usage() {
    println!(
        "aos-installer [--auto DISK --user NAME --password PASS [--lang zh|en] [--enc none|luks|tpm2] [--reboot|--poweroff]]\n\
         \n\
         无参数时进入交互界面：语言 / 键盘 / 时区 / 磁盘 / 账户 / 加密。\n\
         --auto 用于无人值守安装（串口验证用）。\n\
         内核命令行也可驱动：aos.disk=/dev/vda aos.user=amy aos.password=secret aos.enc=None"
    );
}

/// 从 /proc/cmdline 读取 aos.* 参数，供 live 介质无人值守自检使用
fn cmdline_args() -> Vec<String> {
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for token in cmdline.split_whitespace() {
        let Some(rest) = token.strip_prefix("aos.") else {
            continue;
        };
        let (k, v) = rest.split_once('=').unwrap_or((rest, "1"));
        pairs.push((k.to_string(), v.to_string()));
    }
    if !pairs.iter().any(|(k, _)| k == "disk") {
        return Vec::new();
    }
    let mut args = Vec::new();
    for (k, v) in pairs {
        match k.as_str() {
            "disk" => {
                args.push("--auto".to_string());
                args.push(v);
            }
            "reboot" => args.push("--reboot".to_string()),
            "poweroff" => args.push("--poweroff".to_string()),
            "user" | "password" | "lang" | "enc" | "tz" | "keyboard" | "imgref" | "mode" => {
                args.push(format!("--{k}"));
                args.push(v);
            }
            "luks_pass" => {
                args.push("--luks-pass".to_string());
                args.push(v);
            }
            _ => {}
        }
    }
    args
}

fn run_auto(disk_dev: String, cfg: Cfg, imgref: String, reboot: bool, poweroff: bool) {
    if disk_dev.is_empty() || cfg.user.is_empty() || cfg.pass.is_empty() {
        eprintln!("--auto 需要磁盘、--user 与 --password");
        std::process::exit(2);
    }
    let mut luks_pass = cfg.luks_pass.clone();
    if cfg.enc == 1 && luks_pass.is_empty() {
        luks_pass = cfg.pass.clone();
    }
    if cfg.enc == 1 && luks_pass.len() < 8 {
        eprintln!("--enc luks 需要至少 8 位口令（账户口令或 --luks-pass）");
        std::process::exit(2);
    }
    let bootstrap = engine::read_bootstrap();
    let (disk_dev, mode, free) = match &bootstrap {
        Some(b) => (b.disk.clone(), InstallMode::Alongside, Some(b.free)),
        None => (disk_dev, MODES[cfg.mode].1, None),
    };
    let (tx, rx) = channel();
    let opts = Options {
        disk: disk_dev,
        lang_zh: LANGS[cfg.lang].1,
        keyboard: KEYBOARDS[cfg.keyboard].to_string(),
        timezone: TIMEZONES[cfg.tz].to_string(),
        username: cfg.user,
        password: cfg.pass,
        luks_pass,
        encryption: ENCRYPTIONS[cfg.enc].1,
        mode,
        imgref,
        free,
        bootstrap,
    };
    let handle = std::thread::spawn({
        let tx = tx.clone();
        move || engine::install(&opts, tx)
    });
    drop(tx);
    let mut failed = false;
    for ev in rx {
        match ev {
            EngineEvent::Step(i, s) => {
                let tag = match s {
                    StepState::Pending => "..",
                    StepState::Running => "..",
                    StepState::Ok => "OK",
                    StepState::Failed => "!!",
                };
                if s == StepState::Ok || s == StepState::Failed {
                    println!("[{tag}] {}", STEPS[i]);
                    log_to_file(&format!("[{tag}] {}", STEPS[i]));
                    serial(&format!("[{tag}] {}", STEPS[i]));
                }
                if s == StepState::Failed {
                    failed = true;
                }
            }
            EngineEvent::Log(line) => {
                println!("{line}");
                serial(&line);
                log_to_file(&line);
            }
            EngineEvent::Failed(msg) => {
                println!("ERROR: {msg}");
                serial(&format!("INSTALL_FAILED: {msg}"));
                log_to_file(&format!("INSTALL_FAILED: {msg}"));
                failed = true;
            }
        }
        let _ = std::io::stdout().flush();
    }
    let result: Result<(), String> = match handle.join() {
        Ok(r) => r,
        Err(_) => Err("安装线程异常退出".to_string()),
    };
    if failed || result.is_err() {
        let msg = result.err().unwrap_or_else(|| "安装步骤失败".to_string());
        println!("INSTALL_FAILED: {msg}");
        serial(&format!("INSTALL_FAILED: {msg}"));
        log_to_file(&format!("INSTALL_FAILED: {msg}"));
        std::process::exit(1);
    }
    println!("INSTALL_DONE");
    serial("INSTALL_DONE");
    if reboot {
        let _ = std::process::Command::new("systemctl").arg("reboot").status();
    } else if poweroff {
        let _ = std::process::Command::new("systemctl").arg("poweroff").status();
    }
}

fn run_tui(mut app: App, imgref: String) -> Result<(), String> {
    terminal::enable_raw_mode().map_err(|e| e.to_string())?;
    let mut out = std::io::stdout();
    execute!(out, EnterAlternateScreen, Hide).map_err(|e| e.to_string())?;

    loop {
        draw(&mut out, &app).map_err(|e| e.to_string())?;

        if let Some(rx) = &app.rx {
            let mut failure: Option<String> = None;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    EngineEvent::Step(i, s) => app.steps[i] = s,
                    EngineEvent::Log(line) => {
                        log_to_file(&line);
                        app.logs.push(line);
                        if app.logs.len() > 300 {
                            app.logs.remove(0);
                        }
                    }
                    EngineEvent::Failed(msg) => {
                        log_to_file(&format!("INSTALL_FAILED: {msg}"));
                        failure = Some(msg);
                    }
                }
            }
            if let Some(msg) = failure {
                app.error = msg;
                app.screen = Screen::Failed;
                app.rx = None;
            } else if let Some(i) = app.steps.iter().position(|s| *s == StepState::Failed) {
                app.error = format!("{} failed", STEPS[i]);
                app.screen = Screen::Failed;
                app.rx = None;
            } else if app.steps.iter().all(|s| *s == StepState::Ok) {
                app.screen = Screen::Done;
                app.rx = None;
            }
        }

        if event::poll(Duration::from_millis(120)).map_err(|e| e.to_string())? {
            if let Event::Key(key) = event::read().map_err(|e| e.to_string())? {
                handle_key(&mut app, key);
            }
        }

        if app.screen == Screen::Installing && app.rx.is_none() {
            app.steps = [StepState::Pending; 5];
            app.logs.clear();
            app.error.clear();
            let (tx, rx) = channel();
            spawn_install(app.options(&imgref), tx);
            app.rx = Some(rx);
        }

        app.tick = app.tick.wrapping_add(1);
    }
}

fn spawn_install(opts: Options, tx: Sender<EngineEvent>) {
    std::thread::spawn(move || {
        if let Err(err) = engine::install(&opts, tx.clone()) {
            let _ = tx.send(EngineEvent::Failed(err));
        }
    });
}

fn handle_key(app: &mut App, key: crossterm::event::KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match app.screen {
        Screen::Setup => match key.code {
            KeyCode::Char('q') => {
                let _ = restore_terminal();
                std::process::exit(0);
            }
            KeyCode::Up => app.cursor = app.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => app.cursor = (app.cursor + 1) % ROWS,
            KeyCode::BackTab => app.cursor = (app.cursor + ROWS - 1) % ROWS,
            KeyCode::Left => adjust(app, -1),
            KeyCode::Right => adjust(app, 1),
            KeyCode::Enter => match app.cursor {
                5 => {
                    app.error.clear();
                    app.input = app.cfg.user.clone();
                    app.screen = Screen::Username;
                }
                _ => {
                    if app.cfg.user.is_empty() || app.cfg.pass.is_empty() {
                        app.error = "Set account and password first".to_string();
                    } else if app.disks.is_empty() {
                        app.error = "No usable disk".to_string();
                    } else {
                        app.error.clear();
                        app.cfg.confirm.clear();
                        app.screen = Screen::Confirm;
                    }
                }
            },
            _ => {}
        },
        Screen::Username => match key.code {
            KeyCode::Esc => app.screen = Screen::Setup,
            KeyCode::Backspace => {
                app.input.pop();
            }
            KeyCode::Enter => {
                let name = app.input.trim().to_string();
                if !valid_user(&name) {
                    app.error = "Username must start with a lowercase letter and use only a-z, 0-9, _ and -".to_string();
                    app.screen = Screen::Setup;
                    return;
                }
                app.cfg.user = name;
                app.input.clear();
                app.screen = Screen::Password;
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => app.input.push(c),
            _ => {}
        },
        Screen::Password => match key.code {
            KeyCode::Esc => app.screen = Screen::Setup,
            KeyCode::Backspace => {
                app.input.pop();
            }
            KeyCode::Enter => {
                if app.input.is_empty() {
                    return;
                }
                app.cfg.pass = app.input.clone();
                app.input.clear();
                app.screen = Screen::Setup;
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => app.input.push(c),
            _ => {}
        },
        Screen::LuksPass => match key.code {
            KeyCode::Esc => {
                // 不设解锁口令即视为放弃加密，避免反复卡在口令输入
                app.cfg.enc = 0;
                app.cfg.luks_pass.clear();
                app.input.clear();
                app.error = "Encryption disabled".to_string();
                app.screen = Screen::Setup;
            }
            KeyCode::Backspace => {
                app.input.pop();
            }
            KeyCode::Enter => {
                if app.input.len() < 8 {
                    app.error = "LUKS passphrase must be at least 8 characters".to_string();
                    return;
                }
                app.cfg.luks_pass = app.input.clone();
                app.input.clear();
                app.screen = Screen::Setup;
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => app.input.push(c),
            _ => {}
        },
        Screen::Confirm => match key.code {
            KeyCode::Esc => app.screen = Screen::Setup,
            KeyCode::Backspace => {
                app.cfg.confirm.pop();
            }
            KeyCode::Enter => {
                let word = if MODES[app.cfg.mode].1 == InstallMode::Alongside {
                    "install"
                } else {
                    "erase"
                };
                if app.cfg.confirm.trim() == word {
                    app.cfg.confirm.clear();
                    app.screen = Screen::Installing;
                } else {
                    app.cfg.confirm.clear();
                }
            }
            KeyCode::Char(c) => app.cfg.confirm.push(c),
            _ => {}
        },
        Screen::Installing => {}
        Screen::Done => {
            if key.code == KeyCode::Enter {
                let _ = restore_terminal();
                let _ = std::process::Command::new("systemctl").arg("reboot").status();
            }
        }
        Screen::Failed => {
            if key.code == KeyCode::Enter {
                let _ = restore_terminal();
                std::process::exit(1);
            }
        }
    }
}

fn adjust(app: &mut App, delta: i32) {
    match app.cursor {
        0 => app.cfg.lang = cycle(app.cfg.lang, LANGS.len(), delta),
        1 => app.cfg.keyboard = cycle(app.cfg.keyboard, KEYBOARDS.len(), delta),
        2 => app.cfg.tz = cycle(app.cfg.tz, TIMEZONES.len(), delta),
        3 => {
            if !app.disks.is_empty() {
                app.cfg.disk = cycle(app.cfg.disk, app.disks.len(), delta);
                // 空盘没有「并存」选项；已有系统的盘保持当前选择
                if app.current_disk().map(|d| d.partitions).unwrap_or(0) == 0 {
                    app.cfg.mode = 0;
                } else if app.cfg.mode == 0 {
                    app.cfg.mode = 1;
                }
            }
        }
        4 => {
            if app.current_disk().map(|d| d.partitions).unwrap_or(0) > 0 {
                // 并存安装复用现有 ESP，不支持加密；切回整盘安装时保留加密默认值
                app.cfg.mode = cycle(app.cfg.mode, MODES.len(), delta);
            }
        }
        6 => {
            if app.cfg.mode == 0 {
                app.cfg.enc = cycle(app.cfg.enc, ENCRYPTIONS.len(), delta);
                if app.cfg.enc == 0 {
                    app.cfg.luks_pass.clear();
                }
            }
        }
        _ => {}
    }
}

fn cycle(cur: usize, len: usize, delta: i32) -> usize {
    ((cur as i32 + delta).rem_euclid(len as i32)) as usize
}

fn valid_user(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

// ---------- 绘制 ----------

fn draw(out: &mut impl Write, app: &App) -> std::io::Result<()> {
    let (w, h) = terminal::size().unwrap_or((80, 24));
    queue!(out, SetBackgroundColor(BG), Clear(ClearType::All))?;
    match app.screen {
        Screen::Setup
        | Screen::Username
        | Screen::Password
        | Screen::LuksPass
        | Screen::Confirm => draw_setup(out, app, w, h)?,
        Screen::Installing | Screen::Done | Screen::Failed => draw_progress(out, app, w, h)?,
    }
    queue!(out, ResetColor)?;
    out.flush()
}

fn card_dims(w: u16, h: u16, need: u16) -> (u16, u16, u16, u16) {
    let cw = 78.min(w.saturating_sub(4)).max(40);
    let ch = need.min(h.saturating_sub(2)).max(12);
    let x = (w - cw) / 2;
    let y = (h - ch) / 2;
    (x, y, cw, ch)
}

fn draw_card(
    out: &mut impl Write,
    x: u16,
    y: u16,
    cw: u16,
    ch: u16,
    title: &str,
) -> std::io::Result<()> {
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
        queue!(
            out,
            MoveTo(x, y + row),
            Print("│"),
            MoveTo(x + cw - 1, y + row),
            Print("│")
        )?;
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

fn draw_setup(out: &mut impl Write, app: &App, w: u16, h: u16) -> std::io::Result<()> {
    let (x, y, cw, ch) = card_dims(w, h, 20);
    if app.screen == Screen::Confirm {
        return draw_confirm(out, app, x, y, cw, ch);
    }
    draw_card(out, x, y, cw, ch, "AOS Installer")?;
    put(out, x + 3, y + 2, "Answer a few questions, press Enter to install.", MUTED)?;

    let disk_desc = match app.current_disk() {
        Some(d) => format!(
            "{}  {:.0} GiB  {}{}{}",
            d.path,
            d.size_gib,
            d.model,
            if d.removable { "  [USB]" } else { "" },
            if d.partitions > 0 { "  [existing OS]" } else { "" }
        ),
        None => "No usable disk found".to_string(),
    };
    let user_desc = if app.cfg.pass.is_empty() {
        format!("{} (no passphrase)", app.cfg.user)
    } else {
        format!("{}  ****", app.cfg.user)
    };
    let enc_desc = {
        if app.cfg.mode == 1 {
            "Off — alongside install".to_string()
        } else {
            let (label, mode) = ENCRYPTIONS[app.cfg.enc];
            if mode == Encryption::Luks {
                if app.cfg.luks_pass.is_empty() {
                    format!("{label} · passphrase not set")
                } else {
                    format!("{label} · set")
                }
            } else {
                label.to_string()
            }
        }
    };

    let rows: [(&str, String); ROWS] = [
        ("Language", LANGS[app.cfg.lang].0.to_string()),
        ("Keyboard", KEYBOARDS[app.cfg.keyboard].to_string()),
        ("Timezone", TIMEZONES[app.cfg.tz].to_string()),
        ("Disk", disk_desc),
        ("Mode", MODES[app.cfg.mode].0.to_string()),
        ("Account", user_desc),
        ("Encryption", enc_desc),
    ];

    for (i, (label, value)) in rows.iter().enumerate() {
        let ry = y + 4 + i as u16 * 2;
        let selected = i == app.cursor;
        put(out, x + 1, ry, if selected { "▸" } else { " " }, PURPLE)?;
        put(out, x + 3, ry, label, if selected { FG } else { MUTED })?;
        put(out, x + 23, ry, value, if selected { ACCENT } else { VALUE })?;
    }

    let editing = match app.screen {
        Screen::Username => Some(("Username", false, 5)),
        Screen::Password => Some(("Password", true, 5)),
        Screen::LuksPass => Some(("LUKS passphrase", true, 6)),
        _ => None,
    };
    if let Some((label, secret, row)) = editing {
        let ry = y + 4 + row as u16 * 2;
        let shown: String = if secret {
            "•".repeat(app.input.chars().count())
        } else {
            app.input.clone()
        };
        queue!(out, SetBackgroundColor(BG))?;
        for col in 20..cw.saturating_sub(2) {
            queue!(out, MoveTo(x + col, ry), Print(" "))?;
        }
        put(out, x + 3, ry, label, FG)?;
        put(out, x + 23, ry, &format!("{shown}▏"), GREEN)?;
        put(out, x + 23, ry + 1, "Enter to confirm  ·  Esc to cancel", MUTED)?;
        queue!(out, SetBackgroundColor(CARD))?;
    }

    let hint = if app.cursor == 5 || app.cursor == 6 {
        "up/down move    left/right change    Enter edit/continue    q quit"
    } else {
        "up/down move    left/right change    Enter continue    q quit"
    };
    put(out, x + 3, y + ch - 3, hint, MUTED)?;
    if !app.error.is_empty() {
        let msg: String = app.error.chars().take(cw as usize - 6).collect();
        put(out, x + 3, y + ch - 2, &msg, YELLOW)?;
    }
    Ok(())
}

fn draw_confirm(
    out: &mut impl Write,
    app: &App,
    x: u16,
    y: u16,
    cw: u16,
    ch: u16,
) -> std::io::Result<()> {
    draw_card(out, x, y, cw, ch, "Confirm install")?;
    let disk = app
        .current_disk()
        .map(|d| format!("{}（{:.0} GiB）", d.path, d.size_gib))
        .unwrap_or_default();
    let lines = [
        ("Target disk", disk),
        ("Mode", MODES[app.cfg.mode].0.to_string()),
        ("Language", LANGS[app.cfg.lang].0.to_string()),
        (
            "Keyboard / Timezone",
            format!("{} / {}", KEYBOARDS[app.cfg.keyboard], TIMEZONES[app.cfg.tz]),
        ),
        ("Account", app.cfg.user.clone()),
        ("Encryption", ENCRYPTIONS[app.cfg.enc].0.to_string()),
    ];
    for (i, (k, v)) in lines.iter().enumerate() {
        let ry = y + 3 + i as u16 * 2;
        put(out, x + 3, ry, k, MUTED)?;
        put(out, x + 18, ry, v, FG)?;
    }
    if MODES[app.cfg.mode].1 == InstallMode::Alongside {
        put(out, x + 3, y + ch - 5, "AOS will use the free space on this disk.", GREEN)?;
        put(out, x + 3, y + ch - 4, "Type install and press Enter:", YELLOW)?;
    } else {
        put(out, x + 3, y + ch - 5, "All data on the target disk will be erased.", RED)?;
        put(out, x + 3, y + ch - 4, "Type erase and press Enter:", YELLOW)?;
    }
    put(out, x + 3, y + ch - 3, &format!("{}▏", app.cfg.confirm), GREEN)?;
    put(out, x + 3, y + ch - 2, "Esc to go back", MUTED)?;
    Ok(())
}

fn draw_progress(out: &mut impl Write, app: &App, w: u16, h: u16) -> std::io::Result<()> {
    let (x, y, cw, ch) = card_dims(w, h, 20);
    let title = match app.screen {
        Screen::Done => "Installation complete",
        Screen::Failed => "Installation failed",
        _ => "Installing",
    };
    draw_card(out, x, y, cw, ch, title)?;

    for (i, step) in STEPS.iter().enumerate() {
        let ry = y + 2 + i as u16;
        let (sym, color) = match app.steps[i] {
            StepState::Pending => ("○", MUTED),
            StepState::Running => {
                let frames = ["◐", "◓", "◑", "◒"];
                (frames[(app.tick / 2) % 4], ACCENT)
            }
            StepState::Ok => ("●", GREEN),
            StepState::Failed => ("✕", RED),
        };
        put(out, x + 3, ry, sym, color)?;
        put(
            out,
            x + 5,
            ry,
            step,
            if app.steps[i] == StepState::Running { ACCENT } else { FG },
        )?;
    }

    let log_top = y + 8;
    let tail: Vec<&String> = app.logs.iter().rev().take(8).collect::<Vec<_>>();
    for (i, line) in tail.iter().rev().enumerate() {
        let ry = log_top + i as u16;
        if ry >= y + ch - 4 {
            break;
        }
        let text: String = line.chars().take(cw as usize - 6).collect();
        put(out, x + 3, ry, &text, MUTED)?;
    }

    match app.screen {
        Screen::Done => {
            put(out, x + 3, y + ch - 3, "Press Enter to reboot, then remove the installer.", GREEN)?;
            put(out, x + 3, y + ch - 2, "Log: /var/log/aos-install.log", MUTED)?;
        }
        Screen::Failed => {
            let msg = format!("{} (log: /var/log/aos-install.log)", app.error);
            let msg: String = msg.chars().take(cw as usize - 6).collect();
            put(out, x + 3, y + ch - 3, &msg, RED)?;
            put(out, x + 3, y + ch - 2, "Press Enter to exit", MUTED)?;
        }
        _ => {
            put(out, x + 3, y + ch - 2, "Do not power off or remove the disk.", MUTED)?;
        }
    }
    Ok(())
}

fn restore_terminal() -> std::io::Result<()> {
    let mut out = std::io::stdout();
    execute!(out, Show, LeaveAlternateScreen, ResetColor)?;
    terminal::disable_raw_mode()
}

fn log_to_file(line: &str) {
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open("/var/log/aos-install.log")
    {
        let _ = writeln!(f, "{line}");
    }
}

/// 串口镜像：QEMU/服务器上无人值守安装时把进度同步到 ttyS0
fn serial(line: &str) {
    if let Ok(mut f) = OpenOptions::new().write(true).open("/dev/ttyS0") {
        let _ = writeln!(f, "{line}");
    }
}
