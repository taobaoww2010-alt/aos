//! AOS 启动器
//!
//! 由合成器按需 spawn：进程启动即显示全屏控制台，Enter 发送 IPC `Launch`，
//! Esc 或失焦即退出进程（退出后合成器自动收回键盘）。
//!
//! 左侧范围按 `.desktop` 的 `Categories` 真实分类过滤，「最近」来自本进程记录的
//! 启动历史（`~/.cache/aos/launcher-recent.tsv`），存储用量取自 `statvfs`。

slint::include_modules!();

mod desktop;

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use chrono::{Local, TimeZone};
use desktop::{AppEntry, Scope};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 3×3 网格一次展示的条目数
const MAX_VISIBLE: usize = 9;

/// 最近启动保留的条数
const RECENT_LIMIT: usize = 12;

/// 一条最近启动记录
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecentEntry {
    epoch: i64,
    name: String,
    detail: String,
}

/// 网格与范围内的点击操作
enum UiAction {
    Scope(i32),
    Activate(usize),
}

struct LauncherApp {
    apps: Vec<AppEntry>,
    /// 匹配当前范围与搜索词的条目下标
    filtered: Vec<usize>,
    query: String,
    selected: usize,
    /// 当前页的第一条在 filtered 中的偏移（超过一页时滑动）
    offset: usize,
    scope: Scope,
    recent: Vec<RecentEntry>,
    /// 已用 / 总量 / 比例；读不到 statvfs 时为 None
    storage: Option<(String, String, f32)>,
    ui_tx: Sender<UiAction>,
    ui_rx: Receiver<UiAction>,
    wired: bool,
    lang: Lang,
    ipc: Option<IpcClient>,
    had_focus: bool,
}

impl LauncherApp {
    fn new(apps: Vec<AppEntry>) -> Self {
        let recent = load_recent();
        let storage = storage_usage();
        let filtered = (0..apps.len()).collect();
        let (ui_tx, ui_rx) = mpsc::channel();
        Self {
            apps,
            filtered,
            query: String::new(),
            selected: 0,
            offset: 0,
            scope: Scope::All,
            recent,
            storage,
            ui_tx,
            ui_rx,
            wired: false,
            lang: i18n::current(),
            ipc: None,
            had_focus: false,
        }
    }

    /// 绑定面板回调；回调只往 channel 里塞操作，状态仍由本进程持有
    fn wire(&mut self, ui: &Launcher) {
        if self.wired {
            return;
        }
        self.wired = true;
        let scope_tx = self.ui_tx.clone();
        ui.on_scope_selected(move |scope| {
            let _ = scope_tx.send(UiAction::Scope(scope));
        });
        let item_tx = self.ui_tx.clone();
        ui.on_item_activated(move |index| {
            let _ = item_tx.send(UiAction::Activate(index.max(0) as usize));
        });
    }

    /// 处理点击；返回 true 表示已请求启动，事件循环应退出
    fn drain_ui(&mut self) -> bool {
        loop {
            match self.ui_rx.try_recv() {
                Ok(UiAction::Scope(index)) => {
                    let scope = match index {
                        1 => Scope::Work,
                        2 => Scope::Create,
                        3 => Scope::System,
                        4 => Scope::Recent,
                        _ => Scope::All,
                    };
                    self.set_scope(scope);
                }
                Ok(UiAction::Activate(index)) => {
                    if self.activate_page_item(index) == ShellAction::Exit {
                        return true;
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => return false,
            }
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

    /// 最近启动过的应用名集合
    fn recent_names(&self) -> HashSet<&str> {
        self.recent
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        // 拥有所有权的名字集合：后面要可变借用 filtered
        let recent: HashSet<String> = self.recent.iter().map(|e| e.name.clone()).collect();
        self.filtered = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| match self.scope {
                Scope::Recent => recent.contains(&app.name),
                scope => app.in_scope(scope),
            })
            .filter(|(_, app)| app.name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        self.offset = 0;
    }

    fn set_scope(&mut self, scope: Scope) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.refilter();
    }

    fn cycle_scope(&mut self, delta: i32) {
        const ORDER: [Scope; 5] = [
            Scope::All,
            Scope::Work,
            Scope::Create,
            Scope::System,
            Scope::Recent,
        ];
        let current = ORDER.iter().position(|scope| *scope == self.scope).unwrap_or(0) as i32;
        let next = ((current + delta) % ORDER.len() as i32 + ORDER.len() as i32) % ORDER.len() as i32;
        self.set_scope(ORDER[next as usize]);
    }

    /// 各范围的条目数：全部 / 工作 / 创作 / 系统 / 最近
    fn scope_counts(&self) -> (i32, i32, i32, i32, i32) {
        let recent = self.recent_names();
        let count = |scope: Scope| {
            self.apps
                .iter()
                .filter(|app| match scope {
                    Scope::Recent => recent.contains(app.name.as_str()),
                    scope => app.in_scope(scope),
                })
                .count() as i32
        };
        (
            self.apps.len() as i32,
            count(Scope::Work),
            count(Scope::Create),
            count(Scope::System),
            count(Scope::Recent),
        )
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

    /// 渲染当前状态到 Slint；网格固定 9 槽，空槽用空条目占位
    fn render(&self, ui: &Launcher) {
        let mut items: Vec<AppItem> = self
            .filtered
            .iter()
            .skip(self.offset)
            .take(MAX_VISIBLE)
            .map(|&index| {
                let app = &self.apps[index];
                AppItem {
                    name: app.name.as_str().into(),
                    detail: app.comment.as_str().into(),
                    glyph: app.glyph().into(),
                    badge: app.badge().into(),
                }
            })
            .collect();
        items.resize(
            MAX_VISIBLE,
            AppItem {
                name: "".into(),
                detail: "".into(),
                glyph: "".into(),
                badge: "".into(),
            },
        );

        let recents: Vec<RecentItem> = self
            .recent
            .iter()
            .map(|entry| RecentItem {
                time: Local
                    .timestamp_opt(entry.epoch, 0)
                    .single()
                    .map(|time| time.format("%H:%M").to_string())
                    .unwrap_or_default()
                    .into(),
                name: entry.name.as_str().into(),
                detail: entry.detail.as_str().into(),
                kind: "APP".into(),
            })
            .collect();

        let (all, work, create, system, recent) = self.scope_counts();
        ui.set_query(self.query.as_str().into());
        ui.set_selected((self.selected - self.offset) as i32);
        ui.set_total(self.filtered.len() as i32);
        ui.set_scope(match self.scope {
            Scope::All => 0,
            Scope::Work => 1,
            Scope::Create => 2,
            Scope::System => 3,
            Scope::Recent => 4,
        });
        ui.set_count_all(all);
        ui.set_count_work(work);
        ui.set_count_create(create);
        ui.set_count_system(system);
        ui.set_count_recent(recent);
        ui.set_items(ModelRc::new(VecModel::from(items)));
        ui.set_recents(ModelRc::new(VecModel::from(recents)));
        match &self.storage {
            Some((used, total, ratio)) => {
                ui.set_storage_used(used.as_str().into());
                ui.set_storage_total(total.as_str().into());
                ui.set_storage_ratio(*ratio);
                ui.set_storage_visible(true);
            }
            None => ui.set_storage_visible(false),
        }
    }

    fn selected_app(&self) -> Option<&AppEntry> {
        let index = *self.filtered.get(self.selected)?;
        self.apps.get(index)
    }

    /// 点击网格中的第 `page_index` 个槽位：换成全局选中并启动
    fn activate_page_item(&mut self, page_index: usize) -> ShellAction {
        let index = self.offset + page_index;
        if index >= self.filtered.len() {
            return ShellAction::Continue;
        }
        self.selected = index;
        self.launch()
    }

    fn launch(&mut self) -> ShellAction {
        let Some(app) = self.selected_app() else {
            return ShellAction::Continue;
        };
        let name = app.name.clone();
        let detail = app.comment.clone();
        let command = app.exec.clone();
        self.ensure_ipc();
        match self.ipc.as_mut() {
            Some(client) => match client.send(&Request::Launch { command }) {
                Ok(()) => {
                    tracing::info!(app = %name, "请求启动应用");
                    self.remember(&name, &detail);
                    save_recent(&self.recent);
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

    /// 记录一次启动（只更新内存；落盘在真正启动成功后进行）
    fn remember(&mut self, name: &str, detail: &str) {
        self.recent.retain(|entry| entry.name != name);
        self.recent.insert(
            0,
            RecentEntry {
                epoch: Local::now().timestamp(),
                name: name.to_string(),
                detail: detail.to_string(),
            },
        );
        self.recent.truncate(RECENT_LIMIT);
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
            Keysym::Tab => self.cycle_scope(if modifiers.shift { -1 } else { 1 }),
            Keysym::Left => self.cycle_scope(-1),
            Keysym::Right => self.cycle_scope(1),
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

/// 最近启动记录文件
fn recent_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".cache/aos/launcher-recent.tsv"))
}

fn load_recent() -> Vec<RecentEntry> {
    let Some(path) = recent_path() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let epoch = parts.next()?.parse().ok()?;
            let name = parts.next()?.to_string();
            let detail = parts.next().unwrap_or_default().to_string();
            if name.is_empty() {
                None
            } else {
                Some(RecentEntry {
                    epoch,
                    name,
                    detail,
                })
            }
        })
        .take(RECENT_LIMIT)
        .collect()
}

fn save_recent(entries: &[RecentEntry]) {
    let Some(path) = recent_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut text = String::new();
    for entry in entries {
        // 字段本身可能带制表符/换行，落盘前压成空格
        let name = entry.name.replace(['\t', '\n'], " ");
        let detail = entry.detail.replace(['\t', '\n'], " ");
        text.push_str(&format!("{}\t{}\t{}\n", entry.epoch, name, detail));
    }
    if let Err(error) = fs::write(&path, text) {
        tracing::warn!(%error, path = %path.display(), "写入最近记录失败");
    }
}

/// 根分区已用 / 总量 / 比例；读不到时返回 None，界面不显示存储块
fn storage_usage() -> Option<(String, String, f32)> {
    // SAFETY: statvfs 只写入调用方提供的结构体，路径是静态 NUL 结尾字符串
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c"/".as_ptr(), &mut stat) != 0 {
            return None;
        }
        let total = stat.f_blocks as f64 * stat.f_frsize as f64;
        let available = stat.f_bavail as f64 * stat.f_frsize as f64;
        if total <= 0.0 {
            return None;
        }
        let used = (total - available).max(0.0);
        Some((
            format_size(used),
            format_size(total),
            (used / total).clamp(0.0, 1.0) as f32,
        ))
    }
}

fn format_size(bytes: f64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes >= GIB {
        format!("{:.0} GB", bytes / GIB)
    } else {
        format!("{:.0} MB", bytes / MIB)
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
                self.wire(ui);
                self.ensure_ipc();
                self.poll_ipc(ui);
                if self.drain_ui() {
                    return ShellAction::Exit;
                }
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Configure { .. } => {
                // 首次 configure 后把初始列表画出来
                self.wire(ui);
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
            categories: Vec::new(),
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
        assert_eq!(launcher.offset, 1);

        // 往回走后窗口才需要滑动
        launcher.move_selection(-1);
        assert_eq!(launcher.offset, 1);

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
        assert_eq!(launcher.offset, 1);
    }

    #[test]
    fn scope_counts_follow_categories() {
        let mut code = app("code");
        code.categories = vec!["Development".into()];
        let mut files = app("files");
        files.categories = vec!["Utility".into()];
        let mut player = app("player");
        player.categories = vec!["AudioVideo".into()];
        let launcher = LauncherApp::new(vec![code, files, player]);

        let (all, work, create, system, recent) = launcher.scope_counts();
        assert_eq!((all, work, create, system, recent), (3, 1, 1, 1, 0));
    }

    #[test]
    fn scope_filter_and_recent_membership() {
        let mut code = app("code");
        code.categories = vec!["Development".into()];
        let mut player = app("player");
        player.categories = vec!["AudioVideo".into()];
        let mut launcher = LauncherApp::new(vec![code, player]);

        launcher.set_scope(Scope::Work);
        assert_eq!(launcher.filtered.len(), 1);

        launcher.remember("player", "");
        launcher.set_scope(Scope::Recent);
        assert_eq!(launcher.filtered.len(), 1);
        assert_eq!(launcher.selected_app().map(|app| app.name.as_str()), Some("player"));
    }

    #[test]
    fn recent_entries_deduplicate_and_truncate() {
        let mut launcher = LauncherApp::new((0..20).map(|i| app(&format!("app{i}"))).collect());
        launcher.recent.clear();

        for i in 0..20 {
            launcher.remember(&format!("app{i}"), "");
        }
        assert_eq!(launcher.recent.len(), RECENT_LIMIT);
        // 最近一次排在最前
        assert_eq!(launcher.recent[0].name, "app19");

        launcher.remember("app19", "");
        assert_eq!(launcher.recent.len(), RECENT_LIMIT);
        assert_eq!(launcher.recent[0].name, "app19");
    }

    #[test]
    fn format_size_switches_units() {
        assert_eq!(format_size(512.0 * 1024.0 * 1024.0), "512 MB");
        assert_eq!(format_size(212.0 * 1024.0 * 1024.0 * 1024.0), "212 GB");
    }
}
