//! AOS 剪贴板历史面板
//!
//! 合成器维护最近 50 条文本历史并持久化到 `~/.local/state/aos/clipboard.json`。
//! 本进程只负责展示与选择：Super+V 打开，输入过滤，回车把条目放回剪贴板，
//! 关闭面板后合成器会把选择同步给恢复焦点的那一方。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

use aos_ipc::{ClipboardItem, Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 面板一次显示的最大条数
const VISIBLE: usize = 8;

/// 面板状态提示
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Status {
    /// 无提示
    #[default]
    None,
    /// 没有可粘贴的条目
    NoEntry,
    /// 已删除
    Deleted,
}

impl Status {
    fn text(self, lang: Lang) -> &'static str {
        match self {
            Status::None => "",
            Status::NoEntry => pick(lang, "没有可粘贴的条目", "No entry to paste"),
            Status::Deleted => pick(lang, "已删除", "Deleted"),
        }
    }
}

/// 按语言取文案
fn pick(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    if lang.is_en() {
        en
    } else {
        zh
    }
}

struct PanelApp {
    items: Vec<ClipboardItem>,
    filter: String,
    selected: usize,
    status: Status,
    ipc: Option<IpcClient>,
    /// UI 点击行的回调通道
    tx: Sender<usize>,
    rx: Receiver<usize>,
    wired: bool,
    /// 界面语言（Tick 中与 `i18n::current()` 比较以便热切换）
    lang: Lang,
}

impl PanelApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            items: Vec::new(),
            filter: String::new(),
            selected: 0,
            status: Status::None,
            ipc: None,
            tx,
            rx,
            wired: false,
            lang: i18n::current(),
        }
    }

    /// 绑定行点击：只把原始索引塞进通道，粘贴与退出交给主循环
    fn wire(&mut self, ui: &Clipboard) {
        if self.wired {
            return;
        }
        self.wired = true;
        let tx = self.tx.clone();
        ui.on_activate(move |index| {
            let _ = tx.send(index.max(0) as usize);
        });
    }

    /// 语言热切换：`Super+I` 改写 locale 后下一轮生效
    fn sync_lang(&mut self, ui: &Clipboard) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-clipboard".into(),
                });
                self.ipc = Some(client);
                self.request_list();
            }
            Err(error) => tracing::warn!(%error, "连接合成器 IPC 失败"),
        }
    }

    fn request_list(&mut self) {
        if let Some(client) = self.ipc.as_mut() {
            let _ = client.send(&Request::ClipboardHistory);
        }
    }

    fn poll_ipc(&mut self, ui: &Clipboard) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::ClipboardList { items } => {
                    self.items = items;
                    self.clamp_selection();
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                _ => {}
            }
        }
    }

    /// 过滤后的 (历史索引, 条目)
    fn filtered(&self) -> Vec<(usize, &ClipboardItem)> {
        let needle = self.filter.to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| needle.is_empty() || item.text.to_lowercase().contains(&needle))
            .collect()
    }

    fn clamp_selection(&mut self) {
        let count = self.filtered().len();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    fn render(&mut self, ui: &Clipboard) {
        let filtered = self.filtered();
        let count = filtered.len();
        let start = (self.selected + 1).saturating_sub(VISIBLE);
        let entries: Vec<ClipEntry> = filtered
            .iter()
            .skip(start)
            .take(VISIBLE)
            .map(|(index, item)| ClipEntry {
                index: (*index + 1) as i32,
                text: single_line(&item.text).into(),
                age: age(item.created_at, self.lang).into(),
            })
            .collect();

        ui.set_entries(ModelRc::new(VecModel::from(entries)));
        ui.set_selected((self.selected.saturating_sub(start)) as i32);
        ui.set_filter(self.filter.as_str().into());
        ui.set_status(self.status.text(self.lang).into());
        ui.set_total(count as i32);
        ui.set_empty_hint(empty_hint(self.items.is_empty(), count == 0, self.lang).into());
    }

    fn paste(&mut self) {
        let Some(index) = self.filtered().get(self.selected).map(|(index, _)| *index) else {
            self.status = Status::NoEntry;
            return;
        };
        self.paste_at(index);
    }

    /// 按历史原始索引粘贴并退出
    fn paste_at(&mut self, index: usize) {
        if index >= self.items.len() {
            self.status = Status::NoEntry;
            return;
        }
        if let Some(client) = self.ipc.as_mut() {
            let _ = client.send(&Request::ClipboardPaste { index });
        }
        // 留出时间让合成器读走请求：带着未读广播直接退出会触发 RST，
        // 内核可能把刚写入的请求一并丢弃
        std::thread::sleep(std::time::Duration::from_millis(200));
        std::process::exit(0);
    }

    fn delete(&mut self) {
        let Some(index) = self.filtered().get(self.selected).map(|(index, _)| *index) else {
            return;
        };
        if let Some(client) = self.ipc.as_mut() {
            let _ = client.send(&Request::ClipboardDelete { index });
        }
        self.status = Status::Deleted;
        self.clamp_selection();
    }

    fn on_key(
        &mut self,
        ui: &Clipboard,
        keysym: Keysym,
        text: Option<String>,
        modifiers: Modifiers,
    ) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Up => {
                let count = self.filtered().len();
                if count > 0 {
                    self.selected = (self.selected + count - 1) % count;
                }
            }
            Keysym::Down => {
                let count = self.filtered().len();
                if count > 0 {
                    self.selected = (self.selected + 1) % count;
                }
            }
            Keysym::Return | Keysym::KP_Enter => self.paste(),
            Keysym::Delete => self.delete(),
            Keysym::BackSpace => {
                self.filter.pop();
                self.selected = 0;
                self.status = Status::None;
            }
            _ => {
                if modifiers.ctrl || modifiers.logo || modifiers.alt {
                    return ShellAction::Continue;
                }
                if let Some(text) = text {
                    if !text.is_empty() && !text.chars().any(|ch| ch.is_control()) {
                        self.filter.push_str(&text);
                        self.selected = 0;
                        self.status = Status::None;
                    }
                }
            }
        }
        self.render(ui);
        ShellAction::Continue
    }
}

/// 空列表提示：区分「历史为空」与「过滤无结果」
fn empty_hint(history_empty: bool, no_match: bool, lang: Lang) -> &'static str {
    if history_empty {
        pick(
            lang,
            "剪贴板历史为空，复制文本后再来",
            "Clipboard history is empty",
        )
    } else if no_match {
        pick(lang, "没有匹配项", "No match")
    } else {
        ""
    }
}

/// 多行文本折叠成一行，方便列表展示
fn single_line(text: &str) -> String {
    let mut result = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= 160 {
            result.push('…');
            break;
        }
        result.push(if ch == '\n' || ch == '\r' { '⏎' } else { ch });
    }
    result
}

fn age(created_at: u64, lang: Lang) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default();
    let minutes = now.saturating_sub(created_at) / 60_000;
    match minutes {
        0 => pick(lang, "刚刚", "just now").into(),
        1..=59 => {
            if lang.is_en() {
                format!("{minutes} min ago")
            } else {
                format!("{minutes} 分钟前")
            }
        }
        60..=1439 => {
            if lang.is_en() {
                format!("{} h ago", minutes / 60)
            } else {
                format!("{} 小时前", minutes / 60)
            }
        }
        _ => {
            if lang.is_en() {
                format!("{} d ago", minutes / 1440)
            } else {
                format!("{} 天前", minutes / 1440)
            }
        }
    }
}

impl ShellApp for PanelApp {
    type Ui = Clipboard;

    fn build_ui() -> Clipboard {
        let ui = Clipboard::new().expect("创建剪贴板 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-clipboard"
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

    fn on_event(&mut self, ui: &Clipboard, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => self.on_key(ui, keysym, text, modifiers),
            ShellEvent::Tick => {
                self.wire(ui);
                self.sync_lang(ui);
                self.ensure_ipc();
                self.poll_ipc(ui);
                self.request_list();
                while let Ok(index) = self.rx.try_recv() {
                    self.paste_at(index);
                }
                self.render(ui);
                ShellAction::Continue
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

    let mut app = PanelApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
