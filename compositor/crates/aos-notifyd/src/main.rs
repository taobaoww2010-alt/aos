//! AOS 通知守护
//!
//! 常驻进程：后台线程提供 `org.freedesktop.Notifications` D-Bus 服务，
//! 主线程把通知渲染成右上角栈式卡片，并在超时或 `CloseNotification` 后移除。

slint::include_modules!();

mod history;
mod service;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::theme::NOTICE_STACK;
use history::History;
use service::{Command, Incoming};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

/// `expire_timeout = 0` 时使用的默认停留时间
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

struct Card {
    id: u32,
    app: String,
    summary: String,
    body: String,
    /// `None` 表示不自动消失
    deadline: Option<Instant>,
}

struct NotifyApp {
    rx: Receiver<Command>,
    cards: Vec<Card>,
    history: History,
    dirty: bool,
    /// 订阅合成器状态，用于跟随明暗主题
    ipc: Option<IpcClient>,
}

impl NotifyApp {
    fn new(rx: Receiver<Command>) -> Self {
        Self {
            rx,
            cards: Vec::new(),
            history: History::load(),
            dirty: false,
            ipc: None,
        }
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

    /// 应用合成器下发的主题
    fn poll_ipc(&mut self, ui: &Notifyd) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            if let Event::ThemeChanged { dark } = event {
                ui.global::<Theme>().set_dark(dark);
            }
        }
    }

    fn push(&mut self, incoming: Incoming) {
        self.history.record(
            incoming.id,
            &incoming.app,
            &incoming.summary,
            &incoming.body,
        );

        let deadline = match incoming.expire_ms {
            -1 => None,
            0 => Some(Instant::now() + DEFAULT_TIMEOUT),
            ms => Some(Instant::now() + Duration::from_millis(ms.max(1) as u64)),
        };

        if let Some(card) = self.cards.iter_mut().find(|card| card.id == incoming.id) {
            card.app = incoming.app;
            card.summary = incoming.summary;
            card.body = incoming.body;
            card.deadline = deadline;
        } else {
            self.cards.push(Card {
                id: incoming.id,
                app: incoming.app,
                summary: incoming.summary,
                body: incoming.body,
                deadline,
            });
            if self.cards.len() > NOTICE_STACK {
                self.cards.remove(0);
            }
        }
        self.dirty = true;
    }

    fn close(&mut self, id: u32) {
        let before = self.cards.len();
        self.cards.retain(|card| card.id != id);
        if self.cards.len() != before {
            self.dirty = true;
        }
    }

    fn expire(&mut self) {
        let now = Instant::now();
        let before = self.cards.len();
        self.cards
            .retain(|card| card.deadline.is_none_or(|deadline| deadline > now));
        if self.cards.len() != before {
            self.dirty = true;
        }
    }

    fn drain_commands(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Command::Notify(incoming)) => self.push(incoming),
                Ok(Command::Close(id)) => self.close(id),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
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
            })
            .collect();
        ui.set_notices(ModelRc::new(VecModel::from(notices)));
        self.dirty = false;
    }
}

impl ShellApp for NotifyApp {
    type Ui = Notifyd;

    fn build_ui() -> Notifyd {
        Notifyd::new().expect("创建通知 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-notifyd"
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

    fn accept_pointer() -> bool {
        // 全屏透明层不能拦截点击
        false
    }

    fn on_event(&mut self, ui: &Notifyd, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Tick => {
                self.ensure_ipc();
                self.poll_ipc(ui);
                self.drain_commands();
                self.expire();
                if self.dirty {
                    self.render(ui);
                }
            }
            ShellEvent::Configure { .. } => {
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
    std::thread::spawn(move || {
        if let Err(error) = service::serve(tx) {
            tracing::error!(%error, "通知 D-Bus 服务未启动");
        }
    });

    aos_shell_kit::run(NotifyApp::new(rx))
}
