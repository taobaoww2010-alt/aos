//! AOS Agent 工作台
//!
//! 三页：输出（完整对话）、执行过程（步骤/工具时间线）、模型连接。
//! 只通过 `aos-ipc` 读写，不直接调用引擎；关闭即退出，由合成器回收。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};

use aos_ipc::{AgentTraceItem, Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

const MAX_MESSAGES: usize = 200;
const MAX_TRACE: usize = 200;
/// 模型页字段数量：PROVIDER / BASE URL / MODEL / API KEY
const MODEL_FIELDS: usize = 4;

enum Out {
    Close,
    Send,
    Test,
    Save,
    Preset(String),
    SelectMessage(usize),
    SelectTrace(usize),
    Tab(i32),
    FocusField(usize),
}

struct ConsoleApp {
    ipc: Option<IpcClient>,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    lang: Lang,
    dirty: bool,
    tab: i32,

    messages: Vec<(String, String)>,
    selected: usize,
    stream_id: Option<String>,

    trace: Vec<AgentTraceItem>,
    trace_selected: usize,

    status: String,
    detail: String,
    usage: (u64, u64, f64, u32),
    closing: bool,

    preset: String,
    model_provider: String,
    model_base: String,
    model_id: String,
    model_state: String,
    model_detail: String,
    fill_form: bool,
    /// 模型页当前编辑的字段：0 provider / 1 base / 2 model / 3 key
    model_focus: usize,
}

impl ConsoleApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: None,
            tx,
            rx,
            wired: false,
            lang: i18n::current(),
            dirty: true,
            // 面板「模型」行可带初始页参数（AOS_CONSOLE_TAB=2 直接进模型连接页）
            tab: std::env::var("AOS_CONSOLE_TAB")
                .ok()
                .and_then(|value| value.parse::<i32>().ok())
                .filter(|tab| (0..3).contains(tab))
                .unwrap_or(0),
            messages: Vec::new(),
            selected: 0,
            stream_id: None,
            trace: Vec::new(),
            trace_selected: 0,
            status: "IDLE".to_string(),
            detail: String::new(),
            usage: (0, 0, 0.0, 0),
            closing: false,
            preset: "openai-compatible".to_string(),
            model_provider: String::new(),
            model_base: String::new(),
            model_id: String::new(),
            model_state: "missing".to_string(),
            model_detail: String::new(),
            fill_form: true,
            model_focus: 0,
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "agent-console".to_string(),
                });
                let _ = client.send(&Request::AgentModelQuery);
                self.ipc = Some(client);
            }
            Err(error) => tracing::warn!(%error, "连接合成器 IPC 失败，稍后重试"),
        }
    }

    fn wire(&mut self, ui: &Console) {
        if self.wired {
            return;
        }
        self.wired = true;
        let tx = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = tx.send(Out::Close);
        });
        let tx = self.tx.clone();
        ui.on_tab_changed(move |tab| {
            let _ = tx.send(Out::Tab(tab));
        });
        let tx = self.tx.clone();
        ui.on_send_prompt(move || {
            let _ = tx.send(Out::Send);
        });
        let tx = self.tx.clone();
        ui.on_test_model(move || {
            let _ = tx.send(Out::Test);
        });
        let tx = self.tx.clone();
        ui.on_save_model(move || {
            let _ = tx.send(Out::Save);
        });
        let tx = self.tx.clone();
        ui.on_preset_clicked(move |preset| {
            let _ = tx.send(Out::Preset(preset.to_string()));
        });
        let tx = self.tx.clone();
        ui.on_select_message(move |index| {
            let _ = tx.send(Out::SelectMessage(index.max(0) as usize));
        });
        let tx = self.tx.clone();
        ui.on_select_trace(move |index| {
            let _ = tx.send(Out::SelectTrace(index.max(0) as usize));
        });
        let tx = self.tx.clone();
        ui.on_focus_field(move |index| {
            let _ = tx.send(Out::FocusField(index.max(0) as usize));
        });
    }

    fn render(&mut self, ui: &Console) {
        ui.set_tab(self.tab);
        ui.set_status(self.status.clone().into());
        ui.set_detail(self.detail.clone().into());
        ui.set_usage(self.usage_text().into());
        ui.set_model_chip(format!("{}/{}", self.model_provider, self.model_id).into());
        ui.set_model_state(self.model_state.clone().into());
        ui.set_model_detail(self.model_detail.clone().into());
        ui.set_preset(self.preset.clone().into());
        ui.set_model_focus(self.model_focus as i32);

        if self.fill_form {
            self.fill_form = false;
            ui.set_model_provider(self.model_provider.clone().into());
            ui.set_model_base(self.model_base.clone().into());
            ui.set_model_id(self.model_id.clone().into());
            ui.set_preset(self.preset.clone().into());
        }

        let selected = self.selected.min(self.messages.len().saturating_sub(1));
        self.selected = selected;
        let rows: Vec<MessageRow> = self
            .messages
            .iter()
            .map(|(role, text)| MessageRow {
                role: role.as_str().into(),
                preview: preview(text).into(),
                state: "".into(),
            })
            .collect();
        ui.set_messages(ModelRc::new(VecModel::from(rows)));
        ui.set_selected(selected as i32);
        if let Some((role, text)) = self.messages.get(selected) {
            ui.set_sel_role(role.as_str().into());
            ui.set_sel_text(text.as_str().into());
            ui.set_sel_meta(format!("{}/{}", selected + 1, self.messages.len()).into());
        } else {
            ui.set_sel_role("".into());
            ui.set_sel_text("".into());
            ui.set_sel_meta("".into());
        }

        let trace_selected = self
            .trace_selected
            .min(self.trace.len().saturating_sub(1));
        self.trace_selected = trace_selected;
        let rows: Vec<TraceRow> = self
            .trace
            .iter()
            .map(|item| TraceRow {
                title: item.title.as_str().into(),
                state: item.state.as_str().into(),
                meta: if item.ms > 0 {
                    format!("{}ms", item.ms).into()
                } else {
                    "".into()
                },
            })
            .collect();
        ui.set_trace(ModelRc::new(VecModel::from(rows)));
        ui.set_trace_selected(trace_selected as i32);
        if let Some(item) = self.trace.get(trace_selected) {
            ui.set_trace_title(item.title.clone().into());
            ui.set_trace_state(item.state.clone().into());
            ui.set_trace_meta(self.trace_meta(item).into());
            ui.set_trace_detail(self.trace_detail(item).into());
        } else {
            ui.set_trace_title("".into());
            ui.set_trace_state("".into());
            ui.set_trace_meta("".into());
            ui.set_trace_detail("".into());
        }
    }

    fn usage_text(&self) -> String {
        let (input, output, cost, sessions) = self.usage;
        let mut text = format!("{} tok · {} sess", input + output, sessions);
        if cost > 0.0 {
            text.push_str(&format!(" · ${cost:.2}"));
        }
        text
    }

    fn trace_meta(&self, item: &AgentTraceItem) -> String {
        let mut parts = vec![item.kind.clone(), item.state.clone()];
        if item.ms > 0 {
            parts.push(format!("{}ms", item.ms));
        }
        if item.tokens > 0 {
            parts.push(format!("{} tok", item.tokens));
        }
        if item.cost > 0.0 {
            parts.push(format!("${:.4}", item.cost));
        }
        parts.join(" · ")
    }

    fn trace_detail(&self, item: &AgentTraceItem) -> String {
        if item.detail.is_empty() {
            item.title.clone()
        } else {
            item.detail.clone()
        }
    }

    fn submit(&mut self, ui: &Console) {
        let text = ui.get_query().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.ensure_ipc();
        if let Some(client) = self.ipc.as_mut() {
            if let Err(error) = client.send(&Request::AgentPrompt { text: text.clone() }) {
                tracing::warn!(%error, "发送提示词失败");
                self.detail = format!("IPC: {error}");
                return;
            }
        } else {
            self.detail = "IPC 未连接".to_string();
            return;
        }
        self.messages.push((">".to_string(), text));
        trim(&mut self.messages);
        self.selected = self.messages.len().saturating_sub(1);
        self.stream_id = None;
        ui.set_query("".into());
        self.fill_form = false;
        self.dirty = true;
    }

    fn model_request(&mut self, ui: &Console, save: bool) {
        let request = if save {
            Request::AgentModelSave {
                provider: ui.get_model_provider().to_string(),
                model: ui.get_model_id().to_string(),
                base_url: ui.get_model_base().to_string(),
                api_key: ui.get_model_key().to_string(),
                preset: self.preset.clone(),
            }
        } else {
            Request::AgentModelTest {
                provider: ui.get_model_provider().to_string(),
                model: ui.get_model_id().to_string(),
                base_url: ui.get_model_base().to_string(),
                api_key: ui.get_model_key().to_string(),
                preset: self.preset.clone(),
            }
        };
        if let Some(client) = self.ipc.as_mut() {
            let _ = client.send(&request);
        }
        self.model_state = "saving".to_string();
        self.model_detail = if save {
            "正在保存并重启引擎…".to_string()
        } else {
            "正在测试连接…".to_string()
        };
        self.dirty = true;
    }

    fn apply_preset(&mut self, preset: &str) {
        self.preset = preset.to_string();
        match preset {
            "opencode-free" => {
                self.model_provider = "opencode".to_string();
                if self.model_id.is_empty() {
                    self.model_id = "deepseek-v4.1-flash-free".to_string();
                }
            }
            "openai-compatible" => {
                if self.model_provider.is_empty() || self.model_provider == "opencode" {
                    self.model_provider = "aos-local".to_string();
                }
            }
            "anthropic" => {
                self.model_provider = "anthropic".to_string();
                if self.model_id.is_empty() {
                    self.model_id = "claude-sonnet-4-5".to_string();
                }
            }
            _ => {}
        }
        self.fill_form = true;
        self.dirty = true;
    }

    fn flush_actions(&mut self, ui: &Console) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::Close => self.closing = true,
                Out::Send => self.submit(ui),
                Out::Test => self.model_request(ui, false),
                Out::Save => self.model_request(ui, true),
                Out::Preset(preset) => self.apply_preset(&preset),
                Out::SelectMessage(index) => {
                    if index < self.messages.len() {
                        self.selected = index;
                        self.dirty = true;
                    }
                }
                Out::SelectTrace(index) => {
                    if index < self.trace.len() {
                        self.trace_selected = index;
                        self.dirty = true;
                    }
                }
                Out::Tab(tab) => {
                    self.tab = tab;
                    if tab == 2 {
                        // 进入模型页时用当前值重置表单，并把焦点放到第一个字段
                        self.model_focus = 0;
                        self.fill_form = true;
                    }
                    self.dirty = true;
                }
                Out::FocusField(index) => {
                    self.model_focus = index.min(MODEL_FIELDS - 1);
                    self.dirty = true;
                }
            }
        }
    }

    fn poll_ipc(&mut self, ui: &Console) -> bool {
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
                Event::CopilotState { mode, detail, .. } => {
                    self.status = mode.to_uppercase();
                    self.detail = detail;
                    dirty = true;
                }
                Event::AgentReply { text } => {
                    if self.stream_id.take().is_some() {
                        if let Some(last) = self.messages.last_mut() {
                            last.1 = text;
                        } else {
                            self.messages.push(("::".to_string(), text));
                        }
                    } else {
                        self.messages.push(("::".to_string(), text));
                    }
                    trim(&mut self.messages);
                    self.selected = self.messages.len().saturating_sub(1);
                    dirty = true;
                }
                Event::AgentDelta { id, text } => {
                    if self.stream_id.as_deref() == Some(id.as_str()) {
                        if let Some(last) = self.messages.last_mut() {
                            last.1.push_str(&text);
                        }
                    } else {
                        self.messages.push(("::".to_string(), text));
                        self.stream_id = Some(id);
                        trim(&mut self.messages);
                    }
                    self.selected = self.messages.len().saturating_sub(1);
                    dirty = true;
                }
                Event::AgentTrace { items } => {
                    self.trace = items;
                    if self.trace.len() > MAX_TRACE {
                        let drop = self.trace.len() - MAX_TRACE;
                        self.trace.drain(..drop);
                    }
                    self.trace_selected = self.trace.len().saturating_sub(1);
                    dirty = true;
                }
                Event::AgentUsage {
                    input,
                    output,
                    cost,
                    sessions,
                } => {
                    self.usage = (input, output, cost, sessions);
                    dirty = true;
                }
                Event::AgentModel {
                    provider,
                    model,
                    base_url,
                    state,
                    detail,
                } => {
                    self.model_state = state.clone();
                    self.model_detail = detail;
                    // saving 阶段回报的是旧设置，不能覆盖用户正在编辑的表单
                    if state != "saving" && !provider.is_empty() && !model.is_empty() {
                        self.model_provider = provider;
                        self.model_id = model;
                        self.model_base = base_url;
                        self.fill_form = true;
                    }
                    dirty = true;
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                _ => {}
            }
        }
        dirty
    }

    fn on_key(&mut self, ui: &Console, keysym: Keysym, modifiers: Modifiers) -> ShellAction {
        match keysym {
            Keysym::Escape => ShellAction::Exit,
            // 模型页键盘保存：Ctrl+S（AOS 以键盘操作为主，按钮不一定能点到）
            Keysym::S | Keysym::s if modifiers.ctrl && self.tab == 2 => {
                self.model_request(ui, true);
                ShellAction::Continue
            }
            Keysym::Return | Keysym::KP_Enter => {
                if self.tab == 0 {
                    self.submit(ui);
                } else if self.tab == 2 {
                    // 模型页回车 = 测试连接（不重启引擎）
                    self.model_request(ui, false);
                }
                ShellAction::Continue
            }
            Keysym::BackSpace => {
                if self.tab == 0 {
                    let mut query = ui.get_query().to_string();
                    query.pop();
                    ui.set_query(query.as_str().into());
                } else if self.tab == 2 {
                    let mut value = model_field_value(ui, self.model_focus);
                    value.pop();
                    set_model_field(ui, self.model_focus, &value);
                }
                ShellAction::Continue
            }
            Keysym::Tab if modifiers.ctrl => {
                self.tab = (self.tab + 1) % 3;
                if self.tab == 2 {
                    self.model_focus = 0;
                    self.fill_form = true;
                }
                self.dirty = true;
                ShellAction::Continue
            }
            Keysym::Tab if self.tab == 2 => {
                let step = if modifiers.shift { -1 } else { 1 };
                self.model_focus = step_focus(self.model_focus, step);
                self.dirty = true;
                ShellAction::Continue
            }
            Keysym::Up => {
                if self.tab == 0 && self.selected > 0 {
                    self.selected -= 1;
                    self.dirty = true;
                } else if self.tab == 1 && self.trace_selected > 0 {
                    self.trace_selected -= 1;
                    self.dirty = true;
                } else if self.tab == 2 {
                    self.model_focus = self.model_focus.saturating_sub(1);
                    self.dirty = true;
                }
                ShellAction::Continue
            }
            Keysym::Down => {
                if self.tab == 0 && self.selected + 1 < self.messages.len() {
                    self.selected += 1;
                    self.dirty = true;
                } else if self.tab == 1 && self.trace_selected + 1 < self.trace.len() {
                    self.trace_selected += 1;
                    self.dirty = true;
                } else if self.tab == 2 && self.model_focus + 1 < MODEL_FIELDS {
                    self.model_focus += 1;
                    self.dirty = true;
                }
                ShellAction::Continue
            }
            _ => ShellAction::Continue,
        }
    }
}

impl ShellApp for ConsoleApp {
    type Ui = Console;

    fn build_ui() -> Console {
        let ui = Console::new().expect("创建工作台 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-agent-console"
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

    fn on_event(&mut self, ui: &Console, event: ShellEvent) -> ShellAction {
        let lang = i18n::current();
        if lang != self.lang {
            self.lang = lang;
            ui.global::<Tr>().set_en(lang.is_en());
            self.dirty = true;
        }
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => {
                if !modifiers.ctrl && !modifiers.alt {
                    if let Some(text) = text {
                        let typed: String = text.chars().filter(|ch| !ch.is_control()).collect();
                        if !typed.is_empty() {
                            if self.tab == 0 {
                                let mut query = ui.get_query().to_string();
                                query.push_str(&typed);
                                ui.set_query(query.as_str().into());
                            } else if self.tab == 2 {
                                let mut value = model_field_value(ui, self.model_focus);
                                value.push_str(&typed);
                                set_model_field(ui, self.model_focus, &value);
                            }
                        }
                    }
                }
                self.on_key(ui, keysym, modifiers)
            }
            ShellEvent::KeyboardFocus(false) => ShellAction::Continue,
            ShellEvent::KeyboardFocus(true) => ShellAction::Continue,
            ShellEvent::Tick => {
                self.ensure_ipc();
                self.wire(ui);
                self.flush_actions(ui);
                if self.closing {
                    return ShellAction::Exit;
                }
                if self.poll_ipc(ui) || self.dirty {
                    self.dirty = false;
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

fn preview(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    line.chars().take(48).collect()
}

fn trim(messages: &mut Vec<(String, String)>) {
    if messages.len() > MAX_MESSAGES {
        let drop = messages.len() - MAX_MESSAGES;
        messages.drain(..drop);
    }
}

/// 模型页字段焦点循环（Tab / Shift+Tab）
fn step_focus(current: usize, step: i32) -> usize {
    (current as i32 + step).rem_euclid(MODEL_FIELDS as i32) as usize
}

/// 读取当前聚焦字段的值
fn model_field_value(ui: &Console, index: usize) -> String {
    match index {
        0 => ui.get_model_provider().to_string(),
        1 => ui.get_model_base().to_string(),
        2 => ui.get_model_id().to_string(),
        _ => ui.get_model_key().to_string(),
    }
}

/// 写回当前聚焦字段
fn set_model_field(ui: &Console, index: usize, value: &str) {
    match index {
        0 => ui.set_model_provider(value.into()),
        1 => ui.set_model_base(value.into()),
        2 => ui.set_model_id(value.into()),
        _ => ui.set_model_key(value.into()),
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let mut app = ConsoleApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_wraps_model_fields() {
        assert_eq!(step_focus(0, 1), 1);
        assert_eq!(step_focus(2, 1), 3);
        assert_eq!(step_focus(3, 1), 0);
        assert_eq!(step_focus(0, -1), 3);
        assert_eq!(step_focus(1, -1), 0);
    }

    #[test]
    fn preview_keeps_first_line() {
        assert_eq!(preview("第一行\n第二行"), "第一行");
        assert_eq!(preview(""), "");
    }
}
