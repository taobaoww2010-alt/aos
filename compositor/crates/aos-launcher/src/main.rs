//! AOS 启动器
//!
//! 由合成器按需 spawn：进程启动即显示全屏遮罩与搜索面板，
//! Enter 发送 IPC `Launch`，Esc 或失焦即退出进程（退出后合成器自动收回键盘）。

slint::include_modules!();

mod desktop;

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use desktop::AppEntry;
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 面板一次最多展示的条目数
const MAX_VISIBLE: usize = 8;

struct LauncherApp {
    apps: Vec<AppEntry>,
    /// 匹配当前搜索词的条目下标
    filtered: Vec<usize>,
    query: String,
    selected: usize,
    /// 当前页的第一条在 filtered 中的偏移（超过一页时滑动）
    offset: usize,
    lang: Lang,
    ipc: Option<IpcClient>,
    had_focus: bool,
}

impl LauncherApp {
    fn new(apps: Vec<AppEntry>) -> Self {
        let filtered = (0..apps.len()).collect();
        Self {
            apps,
            filtered,
            query: String::new(),
            selected: 0,
            offset: 0,
            lang: i18n::current(),
            ipc: None,
            had_focus: false,
        }
    }

    /// 比对 locale 文件，变化时热切换界面语言
    fn sync_lang(&mut self, ui: &Launcher) {
        let lang = i18n::current();
        if lang != self.lang {
            self.lang = lang;
            ui.global::<Tr>().set_en(lang.is_en());
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                // 订阅后合成器会补发当前主题
                let _ = client.send(&Request::Subscribe {
                    name: "aos-launcher".into(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::warn!(%error, "连接合成器 IPC 失败，稍后重试"),
        }
    }

    /// 应用合成器下发的主题
    fn poll_ipc(&mut self, ui: &Launcher) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            if let Event::ThemeChanged { theme } = event {
                aos_shell_kit::apply_theme!(ui, &theme);
            }
        }
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        self.filtered = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| app.name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        self.offset = 0;
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.filtered.len();
        if len == 0 {
            return;
        }
        let len = len as isize;
        self.selected = (((self.selected as isize + delta) % len + len) % len) as usize;
        // 选中项移出当前页时滑动窗口
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + MAX_VISIBLE {
            self.offset = self.selected + 1 - MAX_VISIBLE;
        }
    }

    /// 渲染当前状态到 Slint
    fn render(&self, ui: &Launcher) {
        let items: Vec<AppItem> = self
            .filtered
            .iter()
            .skip(self.offset)
            .take(MAX_VISIBLE)
            .map(|&index| {
                let app = &self.apps[index];
                AppItem {
                    name: app.name.as_str().into(),
                    detail: app.comment.as_str().into(),
                }
            })
            .collect();

        ui.set_query(self.query.as_str().into());
        ui.set_selected((self.selected - self.offset) as i32);
        ui.set_total(self.filtered.len() as i32);
        ui.set_items(ModelRc::new(VecModel::from(items)));
    }

    fn selected_app(&self) -> Option<&AppEntry> {
        let index = *self.filtered.get(self.selected)?;
        self.apps.get(index)
    }

    fn launch(&mut self) -> ShellAction {
        let Some(app) = self.selected_app() else {
            return ShellAction::Continue;
        };
        let name = app.name.clone();
        let command = app.exec.clone();
        self.ensure_ipc();
        match self.ipc.as_mut() {
            Some(client) => match client.send(&Request::Launch { command }) {
                Ok(()) => {
                    tracing::info!(app = %name, "请求启动应用");
                    ShellAction::Exit
                }
                Err(error) => {
                    tracing::warn!(%error, "发送启动请求失败");
                    ShellAction::Continue
                }
            },
            None => ShellAction::Continue,
        }
    }

    fn on_key(
        &mut self,
        ui: &Launcher,
        keysym: Keysym,
        text: Option<String>,
        modifiers: Modifiers,
    ) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Return | Keysym::KP_Enter => return self.launch(),
            Keysym::Up => self.move_selection(-1),
            Keysym::Down => self.move_selection(1),
            Keysym::BackSpace => {
                if self.query.pop().is_some() {
                    self.refilter();
                }
            }
            _ => {
                if modifiers.ctrl || modifiers.logo {
                    return ShellAction::Continue;
                }
                if let Some(text) = text {
                    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if !text.is_empty() {
                        self.query.push_str(&text);
                        self.refilter();
                    }
                }
            }
        }
        self.render(ui);
        ShellAction::Continue
    }
}

impl ShellApp for LauncherApp {
    type Ui = Launcher;

    fn build_ui() -> Launcher {
        let ui = Launcher::new().expect("创建启动器 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-launcher"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        // overlay 不占布局空间
        -1
    }

    fn size() -> (u32, u32) {
        // 由合成器补全为输出尺寸
        (0, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::Exclusive
    }

    fn on_event(&mut self, ui: &Launcher, event: ShellEvent) -> ShellAction {
        self.sync_lang(ui);
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => self.on_key(ui, keysym, text, modifiers),
            ShellEvent::KeyboardFocus(true) => {
                self.had_focus = true;
                ShellAction::Continue
            }
            ShellEvent::KeyboardFocus(false) => {
                // 失焦即关闭，避免遮罩留在屏幕上
                if self.had_focus {
                    ShellAction::Exit
                } else {
                    ShellAction::Continue
                }
            }
            ShellEvent::Tick => {
                self.ensure_ipc();
                self.poll_ipc(ui);
                ShellAction::Continue
            }
            ShellEvent::Configure { .. } => {
                // 首次 configure 后把初始列表画出来
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Quit => ShellAction::Exit,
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

    let apps = desktop::scan();
    tracing::info!(count = apps.len(), "扫描 .desktop 完成");

    let mut app = LauncherApp::new(apps);
    app.ensure_ipc();

    aos_shell_kit::run(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> AppEntry {
        AppEntry {
            name: name.into(),
            exec: vec!["x".into()],
            comment: String::new(),
        }
    }

    #[test]
    fn selection_scrolls_past_first_page() {
        let apps: Vec<_> = (0..10).map(|i| app(&format!("app{i}"))).collect();
        let mut launcher = LauncherApp::new(apps);

        for _ in 0..9 {
            launcher.move_selection(1);
        }
        assert_eq!(launcher.selected, 9);
        assert_eq!(launcher.offset, 2);

        // 往回走后窗口才需要滑动
        launcher.move_selection(-1);
        assert_eq!(launcher.offset, 2);

        for _ in 0..8 {
            launcher.move_selection(-1);
        }
        assert_eq!(launcher.selected, 0);
        assert_eq!(launcher.offset, 0);
    }

    #[test]
    fn selection_wraps_over_full_list() {
        let apps: Vec<_> = (0..10).map(|i| app(&format!("app{i}"))).collect();
        let mut launcher = LauncherApp::new(apps);

        launcher.move_selection(-1);
        assert_eq!(launcher.selected, 9);
        assert_eq!(launcher.offset, 2);
    }
}
