//! AOS 首次启动向导
//!
//! 安装完成后第一次登录时由 `aos-welcome.service` 拉起：选择界面主题与默认
//! Agent，写入 `~/.config/aos/` 后退出。主题系统（M3）与 Agent 安装（M7）
//! 后续读取这里的配置。

slint::include_modules!();

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::ComponentHandle;
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

const THEMES: [(&str, &str, &str); 3] = [
    ("aos", "AOS DEFAULT", "AOS 默认"),
    ("dark", "DARK", "深色"),
    ("light", "LIGHT", "浅色"),
];

const AGENTS: [(&str, &str); 1] = [("opencode", "OPENCODE")];

enum Out {
    Row(usize),
    Shift(i32),
    Finish,
}

/// 需要跟随语言切换重绘的状态提示
enum Status {
    None,
    NeedSelection,
    SaveError(String),
}

struct WelcomeApp {
    row: usize,
    theme: usize,
    agent: usize,
    status: Status,
    lang: Lang,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    closing: bool,
}

impl WelcomeApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            row: 0,
            theme: 0,
            agent: 0,
            status: Status::None,
            lang: i18n::current(),
            tx,
            rx,
            wired: false,
            closing: false,
        }
    }

    /// 比对 locale 文件，变化时热切换界面语言
    fn sync_lang(&mut self, ui: &Welcome) {
        let lang = i18n::current();
        if lang != self.lang {
            self.lang = lang;
            ui.global::<Tr>().set_en(lang.is_en());
        }
    }

    fn wire(&mut self, ui: &Welcome) {
        if self.wired {
            return;
        }
        self.wired = true;

        let channel = self.tx.clone();
        ui.on_pick_row(move |index| {
            let _ = channel.send(Out::Row(index.max(0) as usize));
        });

        let channel = self.tx.clone();
        ui.on_shift(move |delta| {
            let _ = channel.send(Out::Shift(delta));
        });

        let channel = self.tx.clone();
        ui.on_finish(move || {
            let _ = channel.send(Out::Finish);
        });
    }

    fn shift(&mut self, delta: isize) {
        if self.row == 0 {
            self.theme = (self.theme as isize + delta).rem_euclid(THEMES.len() as isize) as usize;
        } else {
            self.agent = (self.agent as isize + delta).rem_euclid(AGENTS.len() as isize) as usize;
        }
        self.status = Status::None;
    }

    fn finish(&mut self) {
        match save_choice(THEMES[self.theme].0, AGENTS[self.agent].0) {
            Ok(path) => {
                tracing::info!(path = %path.display(), theme = THEMES[self.theme].0,
                    agent = AGENTS[self.agent].0, "首启选择已保存");
                self.closing = true;
            }
            Err(error) => {
                tracing::warn!(%error, "保存首启配置失败");
                self.status = Status::SaveError(error.to_string());
            }
        }
    }

    fn handle_actions(&mut self) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::Row(index) => {
                    self.row = index.min(1);
                    self.status = Status::None;
                }
                Out::Shift(delta) => self.shift(delta as isize),
                Out::Finish => self.finish(),
            }
        }
    }

    fn render(&mut self, ui: &Welcome) {
        let en = self.lang.is_en();
        let active = if en {
            match &self.status {
                Status::None => String::new(),
                Status::NeedSelection => "Please choose and finish setup (ENTER)".into(),
                Status::SaveError(error) => format!("Cannot write config: {error}"),
            }
        } else {
            match &self.status {
                Status::None => String::new(),
                Status::NeedSelection => "请先选择并完成设置（ENTER）".into(),
                Status::SaveError(error) => format!("无法写入配置：{error}"),
            }
        };

        ui.set_active_row(self.row as i32);
        ui.set_theme_value(if en {
            THEMES[self.theme].1.into()
        } else {
            THEMES[self.theme].2.into()
        });
        ui.set_agent_value(AGENTS[self.agent].1.into());
        ui.set_status(active.as_str().into());
    }

    fn pump(&mut self, ui: &Welcome) -> ShellAction {
        self.handle_actions();
        self.render(ui);
        if self.closing {
            ShellAction::Exit
        } else {
            ShellAction::Continue
        }
    }

    fn on_key(&mut self, keysym: Keysym) {
        match keysym {
            Keysym::Escape => {
                // 首启向导不允许直接跳过，避免用户误触后配置缺失
                self.status = Status::NeedSelection;
            }
            Keysym::Up => {
                self.row = 0;
                self.status = Status::None;
            }
            Keysym::Down => {
                self.row = 1;
                self.status = Status::None;
            }
            Keysym::Left => self.shift(-1),
            Keysym::Right => self.shift(1),
            Keysym::Return | Keysym::KP_Enter => self.finish(),
            _ => {}
        }
    }
}

impl ShellApp for WelcomeApp {
    type Ui = Welcome;

    fn build_ui() -> Welcome {
        let ui = Welcome::new().expect("创建首启向导 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-welcome"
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

    fn on_event(&mut self, ui: &Welcome, event: ShellEvent) -> ShellAction {
        self.sync_lang(ui);
        match event {
            ShellEvent::Key { keysym, .. } => {
                self.wire(ui);
                self.on_key(keysym);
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

/// 写入用户配置与完成标记；返回写入的 JSON 路径
fn save_choice(theme: &str, agent: &str) -> anyhow::Result<PathBuf> {
    let home = std::env::var("HOME")?;
    let dir = PathBuf::from(home).join(".config/aos");
    fs::create_dir_all(&dir)?;

    let json = dir.join("welcome.json");
    let body = format!(
        "{{\n  \"completed\": true,\n  \"theme\": \"{theme}\",\n  \"agent\": \"{agent}\"\n}}\n"
    );
    fs::write(&json, body)?;
    fs::write(dir.join("theme"), format!("{theme}\n"))?;
    fs::write(dir.join("agent"), format!("{agent}\n"))?;
    fs::write(dir.join("welcome.done"), "1\n")?;
    Ok(json)
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("AOS 首启向导启动");
    aos_shell_kit::run(WelcomeApp::new())
}
