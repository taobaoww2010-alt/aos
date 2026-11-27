//! AOS 主题工具
//!
//! 子命令：
//! - `aos-theme list`：列出可用主题（用户目录 / 系统目录 / 内置）
//! - `aos-theme current`：显示当前主题与配色
//! - `aos-theme apply <name>`：应用并持久化主题
//! - `aos-theme picker`：主题选择器 overlay（由合成器 `Super+Shift+T` 拉起）
//!
//! 未指定子命令时等同 `current`。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};

use aos_ipc::theme::{self, ThemePackage};
use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 选择器 UI 回调
enum Out {
    Pick(usize),
    Apply(usize),
    Close,
}

/// 当前合成器是否处于深色模式（状态目录由合成器维护）
fn dark_mode() -> bool {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/state"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    std::fs::read_to_string(base.join("aos/theme"))
        .map(|text| text.trim() != "light")
        .unwrap_or(true)
}

/// 通知正在运行的合成器；未运行时返回 false（下次启动仍会读取配置）
fn notify_compositor(name: &str) -> bool {
    let Ok(mut client) = IpcClient::connect(aos_ipc::default_socket_path()) else {
        return false;
    };
    client
        .send(&Request::ApplyTheme {
            name: name.to_string(),
        })
        .is_ok()
}

fn apply_theme(name: &str) -> Result<(), String> {
    let Some(package) = theme::load(name) else {
        return Err(format!("主题 `{name}` 不存在"));
    };
    theme::set_current_name(&package.name).map_err(|error| format!("写入配置失败：{error}"))?;
    if let Err(error) = theme::apply_terminal(&package, dark_mode()) {
        eprintln!("写入终端配色失败：{error}");
    }
    let running = notify_compositor(&package.name);
    if running {
        println!("已应用主题 {}（合成器已同步）", package.name);
    } else {
        println!("已应用主题 {}（合成器未运行，下次启动生效）", package.name);
    }
    Ok(())
}

fn print_list() {
    let current = theme::current_name();
    for package in theme::installed() {
        let mark = if package.name == current { "*" } else { " " };
        let source = theme::origin(&package);
        println!(
            "{mark} {:<12} dark/light  {}",
            package.name,
            if source == "builtin" {
                "内置".to_string()
            } else {
                source
            }
        );
    }
}

fn print_current() {
    let (name, package) = theme::current();
    let active = package.active(dark_mode());
    println!("{}", active.name);
    println!("来源：{}", theme::origin(&package));
    println!("变体：{}", if active.dark { "dark" } else { "light" });
    println!(
        "配色：bg={} fg={} accent={}",
        active.colors.bg, active.colors.fg, active.colors.accent
    );
    println!("字体：{} {}", package.mono, package.font_size);
    if name != package.name {
        println!("注意：配置中的 `{name}` 未找到，已回退到 {}", package.name);
    }
}

/// 主题色转为 Slint 颜色
fn color(value: &str) -> slint::Color {
    aos_shell_kit::theme::color_from_hex(value)
}

/// 明暗变体标记：两套配色不同才算「暗 / 明」
fn variant_label(package: &ThemePackage) -> &'static str {
    if package.dark != package.light {
        "暗 / 明"
    } else {
        "暗"
    }
}

/// 用主题包的深色变体生成一张画廊卡片
fn make_card(package: &ThemePackage, current: &str) -> ThemeCard {
    let colors = &package.dark;
    ThemeCard {
        name: package.name.as_str().into(),
        variant: variant_label(package).into(),
        mono: package.mono.as_str().into(),
        bg: color(&colors.bg),
        panel: color(&colors.panel),
        fg: color(&colors.fg),
        muted: color(&colors.muted),
        accent: color(&colors.accent),
        accent2: color(&colors.accent_alt),
        border: color(&colors.border),
        danger: color(&colors.danger),
        active: package.name == current,
        empty: false,
    }
}

/// 网格末行的空位
fn empty_card() -> ThemeCard {
    ThemeCard {
        name: "".into(),
        variant: "".into(),
        mono: "".into(),
        bg: slint::Color::from_argb_u8(0, 0, 0, 0),
        panel: slint::Color::from_argb_u8(0, 0, 0, 0),
        fg: slint::Color::from_argb_u8(0, 0, 0, 0),
        muted: slint::Color::from_argb_u8(0, 0, 0, 0),
        accent: slint::Color::from_argb_u8(0, 0, 0, 0),
        accent2: slint::Color::from_argb_u8(0, 0, 0, 0),
        border: slint::Color::from_argb_u8(0, 0, 0, 0),
        danger: slint::Color::from_argb_u8(0, 0, 0, 0),
        active: false,
        empty: true,
    }
}

struct PickerApp {
    themes: Vec<ThemePackage>,
    selected: usize,
    current: String,
    ipc: Option<IpcClient>,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    dirty: bool,
    closing: bool,
    status: String,
}

impl PickerApp {
    fn new() -> Self {
        let themes = theme::installed();
        let current = theme::current_name();
        let selected = themes
            .iter()
            .position(|package| package.name == current)
            .unwrap_or(0);
        let (tx, rx) = mpsc::channel();
        Self {
            themes,
            selected,
            current,
            ipc: None,
            tx,
            rx,
            wired: false,
            dirty: true,
            closing: false,
            status: String::new(),
        }
    }

    fn wire(&mut self, ui: &ThemePicker) {
        if self.wired {
            return;
        }
        self.wired = true;

        let channel = self.tx.clone();
        ui.on_pick(move |index| {
            let _ = channel.send(Out::Pick(index.max(0) as usize));
        });

        let channel = self.tx.clone();
        ui.on_apply(move |index| {
            let _ = channel.send(Out::Apply(index.max(0) as usize));
        });

        let channel = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = channel.send(Out::Close);
        });
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-theme".into(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn poll_ipc(&mut self, ui: &ThemePicker) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            if let Event::ThemeChanged { theme } = event {
                self.current = theme.name.clone();
                aos_shell_kit::apply_theme!(ui, &theme);
                self.dirty = true;
            }
        }
    }

    fn select(&mut self, index: usize) {
        if index < self.themes.len() {
            self.selected = index;
            self.status.clear();
            self.dirty = true;
        }
    }

    /// 网格内水平移动（列）
    fn step(&mut self, delta: isize) {
        if self.themes.is_empty() {
            return;
        }
        let next = self.selected as isize + delta;
        if next >= 0 && (next as usize) < self.themes.len() {
            self.select(next as usize);
        }
    }

    /// 网格内垂直移动（行，固定 4 列）
    fn step_row(&mut self, delta: isize) {
        if self.themes.is_empty() {
            return;
        }
        let next = self.selected as isize + delta * 4;
        if next >= 0 && (next as usize) < self.themes.len() {
            self.select(next as usize);
        }
    }

    fn send_apply(&mut self, index: usize) -> bool {
        let Some(package) = self.themes.get(index) else {
            return false;
        };
        let name = package.name.clone();
        self.ensure_ipc();
        let Some(client) = self.ipc.as_mut() else {
            self.status = "IPC 未连接".into();
            return false;
        };
        match client.send(&Request::ApplyTheme { name: name.clone() }) {
            Ok(()) => {
                self.current = name;
                self.dirty = true;
                self.status.clear();
                true
            }
            Err(error) => {
                tracing::warn!(%error, "应用主题失败");
                self.status = "合成器未响应".into();
                self.ipc = None;
                false
            }
        }
    }

    /// T 键：即时切到下一个主题（到末尾回到开头）
    fn cycle(&mut self) {
        if self.themes.len() < 2 {
            return;
        }
        let next = (self.selected + 1) % self.themes.len();
        self.select(next);
        self.send_apply(next);
    }

    fn handle_actions(&mut self) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::Pick(index) => self.select(index),
                Out::Apply(index) => {
                    self.select(index);
                    if self.send_apply(index) {
                        self.closing = true;
                    }
                }
                Out::Close => self.closing = true,
            }
        }
    }

    fn render(&mut self, ui: &ThemePicker) {
        ui.set_selected(self.selected as i32);
        ui.set_status(self.status.as_str().into());
        ui.set_count(self.themes.len() as i32);

        if let Some(package) = self.themes.get(self.selected) {
            let colors = &package.dark;
            ui.set_pick_name(package.name.as_str().into());
            ui.set_pick_variant(variant_label(package).into());
            ui.set_pick_bg(color(&colors.bg));
            ui.set_pick_panel(color(&colors.panel));
            ui.set_pick_fg(color(&colors.fg));
            ui.set_pick_muted(color(&colors.muted));
            ui.set_pick_border(color(&colors.border));
            ui.set_pick_accent(color(&colors.accent));
            ui.set_pick_accent2(color(&colors.accent_alt));
            ui.set_pick_danger(color(&colors.danger));
            ui.set_pick_mono(format!("{} {}", package.mono, package.font_size).into());
        }

        if !self.dirty {
            return;
        }
        self.dirty = false;

        // 每行 4 张卡，末行不足时补空位
        let mut cards: Vec<ThemeCard> = self
            .themes
            .iter()
            .map(|package| make_card(package, &self.current))
            .collect();
        while !cards.len().is_multiple_of(4) {
            cards.push(empty_card());
        }
        let rows: Vec<ThemeRow> = cards
            .chunks(4)
            .map(|chunk| ThemeRow {
                c0: chunk[0].clone(),
                c1: chunk[1].clone(),
                c2: chunk[2].clone(),
                c3: chunk[3].clone(),
            })
            .collect();
        ui.set_rows(ModelRc::new(VecModel::from(rows)));
    }

    fn pump(&mut self, ui: &ThemePicker) -> ShellAction {
        self.ensure_ipc();
        self.poll_ipc(ui);
        self.handle_actions();
        self.render(ui);
        if self.closing {
            ShellAction::Exit
        } else {
            ShellAction::Continue
        }
    }

    fn on_key(&mut self, keysym: Keysym, text: Option<String>) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Left => self.step(-1),
            Keysym::Right => self.step(1),
            Keysym::Up => self.step_row(-1),
            Keysym::Down => self.step_row(1),
            Keysym::Return | Keysym::KP_Enter => {
                let index = self.selected;
                if self.send_apply(index) {
                    return ShellAction::Exit;
                }
            }
            _ => {
                if let Some(ch) = text.as_deref().and_then(|text| text.chars().next()) {
                    match ch {
                        't' | 'T' => self.cycle(),
                        'q' | 'Q' => return ShellAction::Exit,
                        _ => {}
                    }
                }
            }
        }
        ShellAction::Continue
    }
}

impl ShellApp for PickerApp {
    type Ui = ThemePicker;

    fn build_ui() -> ThemePicker {
        let ui = ThemePicker::new().expect("创建主题选择器 UI 失败");
        ui.global::<Tr>()
            .set_en(aos_shell_kit::i18n::current().is_en());
        let (_, package) = theme::current();
        let active = package.active(dark_mode());
        aos_shell_kit::apply_theme!(ui, &active);
        ui
    }

    fn namespace() -> &'static str {
        "aos-theme"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        (0, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::Exclusive
    }

    fn on_event(&mut self, ui: &ThemePicker, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Key { keysym, text, .. } => {
                self.wire(ui);
                let action = self.on_key(keysym, text);
                if action == ShellAction::Exit {
                    return action;
                }
                self.pump(ui)
            }
            ShellEvent::Tick => {
                self.wire(ui);
                self.pump(ui)
            }
            ShellEvent::Configure { .. } => {
                self.wire(ui);
                self.render(ui);
                ShellAction::Continue
            }
            _ => ShellAction::Continue,
        }
    }
}

fn run_picker() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    tracing::info!(count = theme::installed().len(), "AOS 主题选择器启动");
    aos_shell_kit::run(PickerApp::new())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("current");
    match command {
        "picker" | "--picker" => {
            if let Err(error) = run_picker() {
                eprintln!("主题选择器启动失败：{error}");
                std::process::exit(1);
            }
        }
        "list" | "--list" => print_list(),
        "current" | "--current" => print_current(),
        "apply" | "--apply" => {
            let Some(name) = args.get(1) else {
                eprintln!("用法：aos-theme apply <name>");
                std::process::exit(2);
            };
            if let Err(error) = apply_theme(name) {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        "-h" | "--help" | "help" => {
            println!(
                "AOS 主题工具\n\n用法：\n  aos-theme list\n  aos-theme current\n  aos-theme apply <name>\n  aos-theme picker"
            );
        }
        other => {
            eprintln!("未知子命令 `{other}`；可用：list / current / apply <name> / picker");
            std::process::exit(2);
        }
    }
}
