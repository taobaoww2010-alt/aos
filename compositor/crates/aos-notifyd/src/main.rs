//! AOS 通知守护
//!
//! 常驻进程：后台线程提供 `org.freedesktop.Notifications` D-Bus 服务，
//! 主线程把通知渲染成右上角栈式卡片。支持应用图标、动作按钮、同应用折叠、
//! 勿扰模式，并在超时或关闭时回发 `NotificationClosed`。

slint::include_modules!();

mod history;
mod service;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::theme::{BAR_HEIGHT, NOTICE_MARGIN, NOTICE_SPACING, NOTICE_STACK, NOTICE_WIDTH};
use history::History;
use service::{Command, Incoming, Outgoing};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

/// `expire_timeout = 0` 时使用的默认停留时间
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// 同应用的重复通知在该时长内折叠成一张卡片
const GROUP_WINDOW: Duration = Duration::from_secs(20);

/// 通知层高度：顶栏 + 4 张带动作的卡片
const LAYER_WIDTH: u32 = (NOTICE_WIDTH + 2 + NOTICE_MARGIN * 2) as u32;

struct Card {
    id: u32,
    app: String,
    summary: String,
    body: String,
    icon: Image,
    /// 动作对（key, label）
    actions: Vec<(String, String)>,
    /// 默认动作的 key；没有时为空串
    default_key: String,
    /// 折叠了多少条同应用通知
    count: i32,
    /// 最近一次更新时间，用于判断是否继续折叠
    last_update: Instant,
    /// `None` 表示不自动消失
    deadline: Option<Instant>,
    /// 鼠标悬停时保存的剩余停留时长；`Some` 表示暂停计时
    paused: Option<Duration>,
}

/// 卡片按钮发往主循环的操作
enum UiAction {
    Invoke {
        id: u32,
        key: String,
    },
    Dismiss(u32),
    /// 指针进入 / 离开卡片
    Hover {
        id: u32,
        entered: bool,
    },
}

struct NotifyApp {
    rx: Receiver<Command>,
    /// 回发 D-Bus 信号（ActionInvoked / NotificationClosed）
    out_tx: Sender<Outgoing>,
    ui_tx: Sender<UiAction>,
    ui_rx: Receiver<UiAction>,
    cards: Vec<Card>,
    history: History,
    dirty: bool,
    /// 勿扰模式：只记历史，不弹卡片
    dnd: bool,
    /// 订阅合成器状态，用于跟随明暗主题与勿扰开关
    ipc: Option<IpcClient>,
    /// 图标路径 → 解码后的图片，避免重复读盘
    icons: HashMap<String, Image>,
    wired: bool,
    /// 界面语言（Tick 中与 `i18n::current()` 比较以便热切换）
    lang: Lang,
}

impl NotifyApp {
    fn new(rx: Receiver<Command>, out_tx: Sender<Outgoing>) -> Self {
        let (ui_tx, ui_rx) = mpsc::channel();
        Self {
            rx,
            out_tx,
            ui_tx,
            ui_rx,
            cards: Vec::new(),
            history: History::load(),
            dirty: false,
            dnd: false,
            ipc: None,
            icons: HashMap::new(),
            wired: false,
            lang: i18n::current(),
        }
    }

    /// 语言热切换：`Super+I` 改写 locale 后下一轮生效
    fn sync_lang(&mut self, ui: &Notifyd) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
    }

    /// 绑定 Slint 回调；回调只往 channel 里塞操作
    fn wire(&mut self, ui: &Notifyd) {
        if self.wired {
            return;
        }
        self.wired = true;
        let invoke_tx = self.ui_tx.clone();
        ui.on_action_invoked(move |id, key| {
            let _ = invoke_tx.send(UiAction::Invoke {
                id: id.max(0) as u32,
                key: key.to_string(),
            });
        });
        let dismiss_tx = self.ui_tx.clone();
        ui.on_dismiss(move |id| {
            let _ = dismiss_tx.send(UiAction::Dismiss(id.max(0) as u32));
        });
        let hover_tx = self.ui_tx.clone();
        ui.on_notify_hover(move |id, entered| {
            let _ = hover_tx.send(UiAction::Hover {
                id: id.max(0) as u32,
                entered,
            });
        });
        tracing::debug!("通知卡片回调已绑定");
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-notifyd".into(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    /// 应用合成器下发的主题与勿扰状态
    fn poll_ipc(&mut self, ui: &Notifyd) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                Event::DndChanged { enabled } => {
                    self.dnd = enabled;
                    tracing::info!(enabled, "通知勿扰状态更新");
                }
                Event::InvokeLatestNotification => self.invoke_latest(),
                _ => {}
            }
        }
    }

    /// 解析并缓存应用图标
    fn icon_for(&mut self, name: &str) -> Image {
        if name.is_empty() {
            return Image::default();
        }
        if let Some(image) = self.icons.get(name) {
            return image.clone();
        }
        let image = resolve_icon(name)
            .and_then(|path| match load_icon(&path) {
                Some(image) => {
                    tracing::debug!(path = %path.display(), "已加载通知图标");
                    Some(image)
                }
                None => {
                    tracing::debug!(path = %path.display(), "解码通知图标失败");
                    None
                }
            })
            .unwrap_or_default();
        self.icons.insert(name.to_string(), image.clone());
        image
    }

    fn push(&mut self, incoming: Incoming) {
        self.history.record(
            incoming.id,
            &incoming.app,
            &incoming.summary,
            &incoming.body,
        );

        // 勿扰模式只进历史
        if self.dnd {
            tracing::debug!(id = incoming.id, "勿扰模式：仅记录通知");
            return;
        }

        let icon = self.icon_for(&incoming.icon);
        let default_key = if incoming.actions.iter().any(|(key, _)| key == "default") {
            "default".to_string()
        } else {
            String::new()
        };
        let deadline = deadline_for(incoming.expire_ms);

        // replaces_id：替换同一条通知，折叠计数保持不变
        if let Some(card) = self.cards.iter_mut().find(|card| card.id == incoming.id) {
            card.app = incoming.app;
            card.summary = incoming.summary;
            card.body = incoming.body;
            card.icon = icon;
            card.actions = incoming.actions;
            card.default_key = default_key;
            if card.paused.is_none() {
                card.deadline = deadline;
            }
            card.last_update = Instant::now();
            self.dirty = true;
            return;
        }

        // 同应用在 20 秒内的重复通知折叠
        let now = Instant::now();
        if let Some(card) = self.cards.iter_mut().rev().find(|card| {
            card.app == incoming.app && now.duration_since(card.last_update) < GROUP_WINDOW
        }) {
            card.summary = incoming.summary;
            card.body = incoming.body;
            card.icon = icon;
            card.actions = incoming.actions;
            card.default_key = default_key;
            if card.paused.is_none() {
                card.deadline = deadline;
            }
            card.last_update = now;
            card.count += 1;
            self.dirty = true;
            return;
        }

        self.cards.push(Card {
            id: incoming.id,
            app: incoming.app,
            summary: incoming.summary,
            body: incoming.body,
            icon,
            actions: incoming.actions,
            default_key,
            count: 1,
            last_update: now,
            deadline,
            paused: None,
        });
        while self.cards.len() > NOTICE_STACK {
            self.cards.remove(0);
        }
        self.dirty = true;
    }

    /// 客户端调用 `CloseNotification`：关闭原因 3（显式调用）
    fn close(&mut self, id: u32) {
        self.dismiss(id, 3);
    }

    fn dismiss(&mut self, id: u32, reason: u32) {
        let before = self.cards.len();
        self.cards.retain(|card| card.id != id);
        if self.cards.len() != before {
            self.dirty = true;
            let _ = self.out_tx.send(Outgoing::Closed { id, reason });
        }
    }

    fn expire(&mut self) {
        let now = Instant::now();
        let mut expired = Vec::new();
        self.cards.retain(|card| {
            if card.deadline.is_some_and(|deadline| deadline <= now) {
                expired.push(card.id);
                false
            } else {
                true
            }
        });
        for id in expired {
            self.dirty = true;
            let _ = self.out_tx.send(Outgoing::Closed { id, reason: 1 });
        }
    }

    fn drain_commands(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Command::Notify(incoming)) => self.push(incoming),
                Ok(Command::Close(id)) => self.close(id),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    /// 处理卡片上的动作/关闭点击
    fn drain_ui_actions(&mut self) {
        loop {
            match self.ui_rx.try_recv() {
                Ok(UiAction::Invoke { id, key }) => {
                    tracing::info!(id, action = %key, "通知动作");
                    let _ = self
                        .out_tx
                        .send(Outgoing::ActionInvoked { id, action: key });
                    self.dismiss(id, 2);
                }
                Ok(UiAction::Dismiss(id)) => {
                    self.dismiss(id, 2);
                }
                Ok(UiAction::Hover { id, entered }) => self.set_hover(id, entered),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    /// 悬停时暂停自动消失，移开后按剩余时长恢复
    fn set_hover(&mut self, id: u32, entered: bool) {
        let Some(card) = self.cards.iter_mut().find(|card| card.id == id) else {
            return;
        };
        if entered {
            if let Some(deadline) = card.deadline.take() {
                card.paused = Some(deadline.saturating_duration_since(Instant::now()));
                tracing::debug!(id, "通知悬停，暂停计时");
            }
        } else if let Some(remaining) = card.paused.take() {
            card.deadline = Some(Instant::now() + remaining);
            tracing::debug!(id, "通知移开，恢复计时");
        }
    }

    /// 顶栏「通知」入口：触发最新一条通知的默认动作
    fn invoke_latest(&mut self) {
        let Some(card) = self.cards.last() else {
            return;
        };
        let key = if !card.default_key.is_empty() {
            card.default_key.clone()
        } else if let Some((key, _)) = card.actions.first() {
            key.clone()
        } else {
            return;
        };
        let id = card.id;
        tracing::info!(id, action = %key, "触发最新通知动作");
        let _ = self
            .out_tx
            .send(Outgoing::ActionInvoked { id, action: key });
        self.dismiss(id, 2);
    }

    fn render(&mut self, ui: &Notifyd) {
        // 新通知排在最上面
        let notices: Vec<Notice> = self
            .cards
            .iter()
            .rev()
            .map(|card| Notice {
                id: card.id as i32,
                app: card.app.as_str().into(),
                summary: card.summary.as_str().into(),
                body: card.body.as_str().into(),
                icon: card.icon.clone(),
                count: card.count,
                default_key: card.default_key.as_str().into(),
                actions: ModelRc::new(VecModel::from(
                    card.actions
                        .iter()
                        .map(|(key, label)| NoticeAction {
                            key: key.as_str().into(),
                            label: label.as_str().into(),
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        ui.set_notices(ModelRc::new(VecModel::from(notices)));
        self.dirty = false;
    }
}

/// 通知卡片高度，与 `notifyd.slint` 的 Card 保持一致
fn card_height(card: &Card) -> i32 {
    let mut height = 62;
    if !card.body.is_empty() {
        height += 34;
    }
    if !card.actions.is_empty() {
        height += 34;
    }
    height
}

/// 把 `expire_timeout` 换算成截止时间
fn deadline_for(expire_ms: i32) -> Option<Instant> {
    match expire_ms {
        -1 => None,
        0 => Some(Instant::now() + DEFAULT_TIMEOUT),
        ms => Some(Instant::now() + Duration::from_millis(ms.max(1) as u64)),
    }
}

/// 按图标名解析出文件路径
///
/// 优先绝对路径；否则在 hicolor 与 pixmaps 中按常见尺寸查找 PNG/SVG。
fn resolve_icon(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(name);
    if path.is_absolute() {
        return path.exists().then_some(path);
    }
    let stem = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".svg"))
        .unwrap_or(name);

    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/icons/hicolor/64x64/apps"));
        roots.push(home.join(".local/share/icons/hicolor/scalable/apps"));
    }
    for root in [
        "/usr/share/icons/hicolor/64x64/apps",
        "/usr/share/icons/hicolor/48x48/apps",
        "/usr/share/icons/hicolor/32x32/apps",
        "/usr/share/icons/hicolor/scalable/apps",
        "/usr/share/pixmaps",
    ] {
        roots.push(PathBuf::from(root));
    }

    for root in roots {
        for ext in ["png", "jpg"] {
            let candidate = root.join(format!("{stem}.{ext}"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 解码并缩放到卡片上的 16×16 图标
fn load_icon(path: &Path) -> Option<Image> {
    let decoded = image::open(path).ok()?;
    let rgba = decoded
        .resize_exact(16, 16, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Some(Image::from_rgba8(buffer))
}

impl ShellApp for NotifyApp {
    type Ui = Notifyd;

    fn build_ui() -> Notifyd {
        let ui = Notifyd::new().expect("创建通知 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-notifyd"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        // 纵向铺满：不同分辨率下通讯坞始终贴住右上角
        Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        // 高度交给合成器补全，宽度由卡片宽度决定
        (LAYER_WIDTH, 0)
    }

    /// 只有卡片所在列接收指针，其余透明区域交给下层窗口
    fn input_region(&self) -> Option<(i32, i32, i32, i32)> {
        if self.cards.is_empty() {
            return Some((0, 0, 0, 0));
        }
        let shown = self.cards.len().min(NOTICE_STACK) as i32;
        let height: i32 = self
            .cards
            .iter()
            .rev()
            .take(NOTICE_STACK)
            .map(card_height)
            .sum::<i32>()
            + (shown - 1).max(0) * NOTICE_SPACING;
        Some((
            NOTICE_MARGIN,
            BAR_HEIGHT + 12,
            NOTICE_WIDTH + 2,
            height.max(1),
        ))
    }

    fn on_event(&mut self, ui: &Notifyd, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Tick => {
                self.wire(ui);
                self.sync_lang(ui);
                self.ensure_ipc();
                self.poll_ipc(ui);
                self.drain_commands();
                self.drain_ui_actions();
                self.expire();
                if self.dirty {
                    self.render(ui);
                }
            }
            ShellEvent::Configure { .. } => {
                self.wire(ui);
                self.render(ui);
            }
            ShellEvent::Quit => return ShellAction::Exit,
            _ => {}
        }
        ShellAction::Continue
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let (tx, rx) = mpsc::channel();
    let (out_tx, out_rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(error) = service::serve(tx, out_rx) {
            tracing::error!(%error, "通知 D-Bus 服务未启动");
        }
    });

    aos_shell_kit::run(NotifyApp::new(rx, out_tx))
}
