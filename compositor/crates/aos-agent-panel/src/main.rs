//! AOS Agent 面板
//!
//! 只做展示与输入：提示词通过 `aos-ipc` 的 `AgentPrompt` 交给 Agent 核心进程，
//! 状态来自 `AgentStatus` 事件。本进程不调用模型，也不执行工具。
//! 用量来自 `aos-agentd` 写的 `<state>/agents/usage.json`（只读）。

slint::include_modules!();

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 面板里保留的对话条数
const MAX_MESSAGES: usize = 24;
/// 用量快照刷新间隔
const USAGE_INTERVAL: Duration = Duration::from_secs(5);

struct PanelApp {
    ipc: Option<IpcClient>,
    /// (角色, 文本)，角色为 `>` 或 `::`
    transcript: Vec<(String, String)>,
    query: String,
    status: String,
    detail: String,
    had_focus: bool,
    usage: Vec<UsageItem>,
    usage_note: String,
    /// 用量行签名，用来判断是否需要重绘
    usage_sig: String,
    usage_at: Option<Instant>,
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
            usage: Vec::new(),
            usage_note: String::new(),
            usage_sig: String::new(),
            usage_at: None,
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
        ui.set_usage(ModelRc::new(VecModel::from(self.usage.clone())));
        ui.set_usage_note(self.usage_note.as_str().into());
    }

    /// 读取 agentd 的用量快照；返回是否需要重绘
    fn refresh_usage(&mut self) -> bool {
        if let Some(at) = self.usage_at {
            if at.elapsed() < USAGE_INTERVAL {
                return false;
            }
        }
        self.usage_at = Some(Instant::now());

        let text = state_dir()
            .map(|dir| dir.join("agents").join("usage.json"))
            .and_then(|path| std::fs::read_to_string(path).ok());

        let (mut usage, note) = match text.as_deref().and_then(|text| {
            serde_json::from_str::<Value>(text)
                .ok()
                .map(|report| usage_rows(&report))
        }) {
            Some((rows, note)) => (rows, note),
            None => (Vec::new(), "aos-agentd 未运行或尚未生成用量".to_string()),
        };
        if let Some(item) = crash_item() {
            usage.push(item);
        }

        let mut signature = note.clone();
        for row in &usage {
            signature.push_str(&format!("|{}={}", row.label, row.value));
        }
        if signature == self.usage_sig {
            return false;
        }
        self.usage_sig = signature;
        self.usage = usage;
        self.usage_note = note;
        true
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
        self.status = "SENT".to_string();
        self.detail = "等待 Agent 回复…".to_string();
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
                Event::AgentReply { text } => {
                    self.transcript.push(("::".to_string(), text));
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
                let usage_dirty = self.refresh_usage();
                if self.poll_ipc(ui) || usage_dirty {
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
    app.refresh_usage();
    aos_shell_kit::run(app)
}

/// 状态目录：与 agentd 一致
fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("aos"));
        }
    }
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".local/state/aos"))
}

/// 从 usage.json 取展示行：首启选择优先，其次第一个已安装的 Agent
fn usage_rows(report: &Value) -> (Vec<UsageItem>, String) {
    let selected = report
        .get("selected")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let empty = Vec::new();
    let agents = report
        .get("agents")
        .and_then(Value::as_array)
        .unwrap_or(&empty);

    let chosen = agents
        .iter()
        .find(|agent| selected != "none" && agent["id"] == selected)
        .or_else(|| {
            agents
                .iter()
                .find(|agent| agent["installed"].as_bool().unwrap_or(false))
        })
        .or_else(|| agents.first());

    let Some(agent) = chosen else {
        return (Vec::new(), "没有可用的 Agent 配置".to_string());
    };

    let installed = agent["installed"].as_bool().unwrap_or(false);
    let name = text_field(agent, "name");
    let account = text_field(agent, "account");
    let plan = text_field(agent, "plan");
    let account = if plan != "N/A" && plan != account {
        format!("{account} · {plan}")
    } else {
        account
    };
    let tokens = agent["tokens"].as_u64().unwrap_or(0);
    let sessions = agent["sessions"].as_u64().unwrap_or(0);
    let cost = agent["cost_usd"].as_f64().unwrap_or(0.0);
    let mut token_line = format!("{} · {sessions} SESS", format_tokens(tokens));
    if cost > 0.0 {
        token_line.push_str(&format!(" · ${cost:.2}"));
    }

    let mut rows = vec![
        usage_item(
            "AGENT",
            format!("{name} · {}", if installed { "READY" } else { "MISSING" }),
        ),
        usage_item("ACCOUNT", account),
        usage_item("TOKENS", token_line),
        usage_item("QUOTA", text_field(agent, "quota")),
        usage_item("RESET", text_field(agent, "resets_at")),
        usage_item("LAST", text_field(agent, "last_active")),
    ];
    if !installed {
        rows.push(usage_item("INSTALL", text_field(agent, "note")));
    }
    (rows, String::new())
}

fn usage_item(label: &str, value: String) -> UsageItem {
    UsageItem {
        label: label.into(),
        value: value.into(),
    }
}

/// 最近一次崩溃（`aos-crash` 写入的 latest.json）
fn crash_item() -> Option<UsageItem> {
    let path = state_dir()?.join("crash").join("latest.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let signal = value
        .get("signal")
        .and_then(Value::as_str)
        .unwrap_or("CRASH");
    let exe = value.get("exe").and_then(Value::as_str).unwrap_or("");
    let name = Path::new(exe)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(exe);
    Some(usage_item("CRASH", format!("{signal} · {name}")))
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or("N/A")
        .to_string()
}

/// token 数缩写：1234 → 1.2K
fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}
