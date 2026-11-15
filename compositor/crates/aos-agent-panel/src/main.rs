//! AOS Agent 面板
//!
//! 只做展示与输入：提示词通过 `aos-ipc` 的 `AgentPrompt` 交给 Agent 核心进程，
//! 状态来自 `AgentStatus` 事件。本进程不调用模型，也不执行工具。

slint::include_modules!();

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 面板里保留的对话条数
const MAX_MESSAGES: usize = 24;

struct PanelApp {
    ipc: Option<IpcClient>,
    /// (角色, 文本)，角色为 `>` 或 `::`
    transcript: Vec<(String, String)>,
    query: String,
    status: String,
    detail: String,
    had_focus: bool,
}

impl PanelApp {
    fn new() -> Self {
        Self {
            ipc: None,
            transcript: Vec::new(),
            query: String::new(),
            status: "OFFLINE".to_string(),
            detail: String::new(),
            had_focus: false,
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "agent-panel".to_string(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::warn!(%error, "连接合成器 IPC 失败，稍后重试"),
        }
    }

    fn render(&self, ui: &Panel) {
        let start = self.transcript.len().saturating_sub(MAX_MESSAGES);
        let items: Vec<MessageItem> = self.transcript[start..]
            .iter()
            .map(|(role, text)| MessageItem {
                role: role.as_str().into(),
                text: text.as_str().into(),
            })
            .collect();
        ui.set_messages(ModelRc::new(VecModel::from(items)));
        ui.set_query(self.query.as_str().into());
        ui.set_status(self.status.as_str().into());
        ui.set_detail(self.detail.as_str().into());
    }

    fn submit(&mut self, ui: &Panel) {
        let text = self.query.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.ensure_ipc();
        let request = Request::AgentPrompt { text: text.clone() };
        match self.ipc.as_mut() {
            Some(client) => match client.send(&request) {
                Ok(()) => tracing::info!(len = text.len(), "发送 Agent 提示词"),
                Err(error) => {
                    tracing::warn!(%error, "发送提示词失败");
                    self.detail = "IPC 发送失败".to_string();
                }
            },
            None => {
                self.detail = "IPC 未连接".to_string();
                self.render(ui);
                return;
            }
        }

        self.transcript.push((">".to_string(), text));
        self.query.clear();
        self.render(ui);
    }

    fn on_key(
        &mut self,
        ui: &Panel,
        keysym: Keysym,
        text: Option<String>,
        modifiers: Modifiers,
    ) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Return | Keysym::KP_Enter => self.submit(ui),
            Keysym::BackSpace => {
                if self.query.pop().is_some() {
                    self.render(ui);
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
                        self.render(ui);
                    }
                }
            }
        }
        ShellAction::Continue
    }

    /// 拉取 IPC 事件，返回是否需要重绘
    fn poll_ipc(&mut self, ui: &Panel) -> bool {
        let Some(client) = self.ipc.as_mut() else {
            return false;
        };
        let mut dirty = false;
        for event in client.poll() {
            match event {
                Event::AgentStatus { state, detail } => {
                    self.status = state;
                    self.detail = detail;
                    dirty = true;
                }
                Event::AgentPrompt { .. } => {
                    // 自己发出的提示词会回环，已在本地面板展示
                }
                Event::ThemeChanged { dark } => {
                    ui.global::<Theme>().set_dark(dark);
                }
                _ => {}
            }
        }
        dirty
    }
}

impl ShellApp for PanelApp {
    type Ui = Panel;

    fn build_ui() -> Panel {
        Panel::new().expect("创建 Agent 面板 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-agent-panel"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        // 宽度固定，高度由合成器补全
        (420, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::Exclusive
    }

    fn on_event(&mut self, ui: &Panel, event: ShellEvent) -> ShellAction {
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
                // 失焦即关闭，避免面板压在应用上
                if self.had_focus {
                    ShellAction::Exit
                } else {
                    ShellAction::Continue
                }
            }
            ShellEvent::Tick => {
                self.ensure_ipc();
                if self.poll_ipc(ui) {
                    self.render(ui);
                }
                ShellAction::Continue
            }
            ShellEvent::Configure { .. } => {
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

    let mut app = PanelApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
