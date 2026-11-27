//! AOS 命令菜单
//!
//! 由合成器按需拉起（`Super+Space`）：内容来自 `menu.toml` 的四组命令，
//! 本进程只负责展示与选择。回车后把 `Launch` 或语义动作交给合成器执行，
//! `Esc` 或点击遮罩退出。

slint::include_modules!();

mod registry;

use std::sync::mpsc::{self, Receiver, Sender};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use registry::Registry;
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// UI 回调发来的动作
enum Out {
    Section(usize),
    Run(usize),
    Close,
}

/// 需要跟随语言切换重绘的状态提示
enum Status {
    None,
    /// 条目没有 command/ipc 可执行
    NoAction(String),
    /// 未连接到合成器
    IpcDown,
    /// 请求已发送但合成器未响应
    NoResponse,
}

struct MenuApp {
    registry: Registry,
    /// 当前分组
    section: usize,
    /// 当前分组里选中的命令
    selected: usize,
    /// 右上角更新徽标：是否有更新、版本、通道
    update: Option<(bool, String, String)>,
    status: Status,
    lang: Lang,
    ipc: Option<IpcClient>,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    /// 分组或条目变化，需要重建 Slint 模型
    dirty: bool,
    closing: bool,
}

impl MenuApp {
    fn new(registry: Registry) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            registry,
            section: 0,
            selected: 0,
            update: None,
            status: Status::None,
            lang: i18n::current(),
            ipc: None,
            tx,
            rx,
            wired: false,
            dirty: true,
            closing: false,
        }
    }

    /// 比对 locale 文件，变化时热切换界面语言并重建带提示的行
    fn sync_lang(&mut self, ui: &Menu) {
        let lang = i18n::current();
        if lang != self.lang {
            self.lang = lang;
            ui.global::<Tr>().set_en(lang.is_en());
            self.dirty = true;
        }
    }

    fn wire(&mut self, ui: &Menu) {
        if self.wired {
            return;
        }
        self.wired = true;

        let channel = self.tx.clone();
        ui.on_pick_section(move |index| {
            let _ = channel.send(Out::Section(index.max(0) as usize));
        });

        let channel = self.tx.clone();
        ui.on_run_item(move |index| {
            let _ = channel.send(Out::Run(index.max(0) as usize));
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
                // 订阅时合成器会补发当前主题与更新状态
                let _ = client.send(&Request::Subscribe {
                    name: "aos-menu".into(),
                });
                self.ipc = Some(client);
                tracing::info!("已连接合成器 IPC");
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn poll_ipc(&mut self, ui: &Menu) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::UpdateStatus {
                    available,
                    version,
                    channel,
                } => {
                    self.update = Some((available, version, channel));
                }
                Event::ThemeChanged { theme } => aos_shell_kit::apply_theme!(ui, &theme),
                _ => {}
            }
        }
    }

    fn section_count(&self) -> usize {
        self.registry.sections.len()
    }

    fn item_count(&self) -> usize {
        self.registry
            .sections
            .get(self.section)
            .map(|section| section.items.len())
            .unwrap_or(0)
    }

    fn select_section(&mut self, index: usize) {
        if index >= self.section_count() {
            return;
        }
        self.section = index;
        self.selected = 0;
        self.dirty = true;
    }

    fn move_section(&mut self, delta: isize) {
        let count = self.section_count();
        if count == 0 {
            return;
        }
        let next = ((self.section as isize + delta).rem_euclid(count as isize)) as usize;
        self.select_section(next);
    }

    fn move_selection(&mut self, delta: isize) {
        let count = self.item_count();
        if count == 0 {
            return;
        }
        self.selected = ((self.selected as isize + delta).rem_euclid(count as isize)) as usize;
    }

    /// 执行选中命令
    fn run(&mut self, index: usize) {
        let Some(item) = self
            .registry
            .sections
            .get(self.section)
            .and_then(|section| section.items.get(index))
            .cloned()
        else {
            return;
        };

        let request = match item.ipc.as_str() {
            "launcher" => Request::ToggleLauncher,
            "control" => Request::ToggleControlCenter,
            "glance" => Request::ToggleGlance,
            "agent" => Request::ToggleAgentPanel,
            "theme" => Request::ToggleTheme,
            "lock" => Request::Lock,
            "notification" => Request::InvokeLatestNotification,
            _ if !item.command.is_empty() => Request::Launch {
                command: item.command.clone(),
            },
            _ => {
                self.status = Status::NoAction(item.label.clone());
                return;
            }
        };

        let Some(client) = self.ipc.as_mut() else {
            self.status = Status::IpcDown;
            return;
        };
        match client.send(&request) {
            Ok(()) => {
                tracing::info!(label = %item.label, "执行菜单命令");
                self.closing = true;
            }
            Err(error) => {
                tracing::warn!(%error, "发送命令失败");
                self.status = Status::NoResponse;
                self.ipc = None;
            }
        }
    }

    fn handle_actions(&mut self) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::Section(index) => self.select_section(index),
                Out::Run(index) => self.run(index),
                Out::Close => self.closing = true,
            }
        }
    }

    fn render(&mut self, ui: &Menu) {
        let en = self.lang.is_en();

        // 内置默认标题按语言本地化；用户在 menu.toml 里自定义的标题原样显示
        let heading = if en || self.registry.menu.title != "AOS // COMMAND" {
            self.registry.menu.title.clone()
        } else {
            "AOS // 命令".to_string()
        };

        let badge = match &self.update {
            None => String::new(),
            Some((true, version, channel)) => {
                if en {
                    format!("UPDATE {version} // {channel}")
                } else {
                    format!("更新 {version} // {channel}")
                }
            }
            Some((false, _, channel)) => {
                if en {
                    format!("UP TO DATE // {channel}")
                } else {
                    format!("已是最新 // {channel}")
                }
            }
        };

        let status = match &self.status {
            Status::None => String::new(),
            Status::NoAction(label) => {
                if en {
                    format!("{label} has no action")
                } else {
                    format!("{label} 没有可执行动作")
                }
            }
            Status::IpcDown => {
                if en {
                    "IPC not connected; cannot run".into()
                } else {
                    "IPC 未连接，无法执行".into()
                }
            }
            Status::NoResponse => {
                if en {
                    "Compositor not responding".into()
                } else {
                    "合成器未响应".into()
                }
            }
        };

        ui.set_heading(heading.as_str().into());
        ui.set_subtitle(self.registry.menu.subtitle.as_str().into());
        ui.set_badge(badge.as_str().into());
        ui.set_status(status.as_str().into());
        ui.set_section(self.section as i32);
        ui.set_selected(self.selected as i32);

        if !self.dirty {
            return;
        }
        self.dirty = false;

        let navs: Vec<NavRow> = self
            .registry
            .sections
            .iter()
            .map(|section| NavRow {
                label: section.label.as_str().into(),
                hint: if en && !section.hint_en.is_empty() {
                    section.hint_en.as_str().into()
                } else {
                    section.hint.as_str().into()
                },
            })
            .collect();
        ui.set_sections(ModelRc::new(VecModel::from(navs)));

        let rows: Vec<MenuRow> = self
            .registry
            .sections
            .get(self.section)
            .map(|section| {
                section
                    .items
                    .iter()
                    .map(|item| MenuRow {
                        label: item.label.as_str().into(),
                        hint: if en && !item.hint_en.is_empty() {
                            item.hint_en.as_str().into()
                        } else {
                            item.hint.as_str().into()
                        },
                        kind: if item.ipc.is_empty() {
                            "RUN".into()
                        } else {
                            "IPC".into()
                        },
                    })
                    .collect()
            })
            .unwrap_or_default();
        ui.set_items(ModelRc::new(VecModel::from(rows)));
    }

    fn pump(&mut self, ui: &Menu) -> ShellAction {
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
            Keysym::Up => self.move_selection(-1),
            Keysym::Down => self.move_selection(1),
            Keysym::Left => self.move_section(-1),
            Keysym::Right => self.move_section(1),
            Keysym::Return | Keysym::KP_Enter => {
                let index = self.selected;
                self.run(index);
            }
            _ => {
                if let Some(ch) = text.as_deref().and_then(|text| text.chars().next()) {
                    if ('1'..='4').contains(&ch) {
                        self.select_section(ch as usize - '1' as usize);
                    }
                }
            }
        }
        ShellAction::Continue
    }
}

impl ShellApp for MenuApp {
    type Ui = Menu;

    fn build_ui() -> Menu {
        let ui = Menu::new().expect("创建命令菜单 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-menu"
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

    fn on_event(&mut self, ui: &Menu, event: ShellEvent) -> ShellAction {
        self.sync_lang(ui);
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

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let registry = registry::load();
    if registry.sections.is_empty() {
        tracing::warn!("命令注册表为空，菜单将只显示标题");
    }
    tracing::info!(sections = registry.sections.len(), "AOS 命令菜单启动");
    aos_shell_kit::run(MenuApp::new(registry))
}
