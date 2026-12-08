//! AOS Agent 面板
//!
//! 只做展示与输入：提示词通过 `aos-ipc` 的 `AgentPrompt` 交给 Agent 核心进程，
//! 状态来自 `AgentStatus` 事件。本进程不调用模型，也不执行工具。
//! 用量来自 `aos-agentd` 写的 `<state>/agents/usage.json`（只读）。

slint::include_modules!();

mod settings;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::theme::{copilot_height, copilot_width, float_gap, BAR_HEIGHT, HUD_STATUS_HEIGHT};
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
    /// 界面语言：每个事件入口与 `~/.config/aos/locale` 比对一次，支持热切换
    lang: Lang,
    /// (角色, 文本)，角色为 `>` 或 `::`
    transcript: Vec<(String, String)>,
    query: String,
    status: String,
    detail: String,
    /// 副驾状态：idle / observe / busy / waiting / paused / manual / error
    copilot_mode: String,
    copilot_task: String,
    copilot_detail: String,
    observe: bool,
    /// Slint 回调发来的请求，主循环统一转给合成器
    tx: Sender<Request>,
    rx: Receiver<Request>,
    wired: bool,
    usage: Vec<UsageItem>,
    usage_note: String,
    /// 用量行签名，用来判断是否需要重绘
    usage_sig: String,
    usage_at: Option<Instant>,
    /// 任务卡：步骤 / 进度
    step_index: u32,
    step_total: u32,
    step_done: u32,
    step_title: String,
    /// 授权卡
    perm_id: String,
    perm_title: String,
    perm_detail: String,
    /// 排队卡
    queue_task: String,
    /// 真实计时
    runtime: String,
    busy_since: Option<Instant>,
    runtime_secs: u64,
    /// 引擎上报的用量，覆盖 TOKENS 行
    engine_usage: Option<(u64, u64, f64, u32)>,
    /// 流式回复的 part id
    stream_id: Option<String>,
    /// 授权按钮回调共享的 permission id
    perm_id_handle: Option<std::rc::Rc<std::cell::RefCell<String>>>,
    /// 副驾设置：观察 / 权限策略 / 每日预算，面板是唯一写入方
    settings: Rc<std::cell::RefCell<settings::CopilotSettings>>,
    /// 首次连上合成器后把本地设置推上去（只推一次）
    settings_published: bool,
    /// 当前模型：provider/model，初始值读引擎配置
    model: String,
    /// 模型连接状态：ready / missing / error / saving
    model_state: String,
    /// 语音回复开关（朗读由 aos-voiced 守护进程负责）
    voice_on: bool,
    toggle_tx: Sender<()>,
    toggle_rx: Receiver<()>,
}

impl PanelApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (toggle_tx, toggle_rx) = mpsc::channel();
        let settings = Rc::new(std::cell::RefCell::new(settings::load()));
        let observe = settings.borrow().observe;
        Self {
            ipc: None,
            lang: i18n::current(),
            transcript: Vec::new(),
            query: String::new(),
            status: "OFFLINE".to_string(),
            detail: String::new(),
            copilot_mode: "idle".to_string(),
            copilot_task: String::new(),
            copilot_detail: String::new(),
            observe,
            tx,
            rx,
            wired: false,
            usage: Vec::new(),
            usage_note: String::new(),
            usage_sig: String::new(),
            usage_at: None,
            step_index: 0,
            step_total: 0,
            step_done: 0,
            step_title: String::new(),
            perm_id: String::new(),
            perm_title: String::new(),
            perm_detail: String::new(),
            queue_task: String::new(),
            runtime: "00:00".to_string(),
            busy_since: None,
            runtime_secs: 0,
            engine_usage: None,
            stream_id: None,
            perm_id_handle: None,
            settings,
            settings_published: false,
            model: model_from_config(),
            model_state: "missing".to_string(),
            voice_on: voice_flag(),
            toggle_tx,
            toggle_rx,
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
        ui.set_status_label(self.status_label().into());
        ui.set_detail(self.detail.as_str().into());
        ui.set_copilot_mode(self.copilot_mode.as_str().into());
        ui.set_copilot_label(self.copilot_label().into());
        ui.set_copilot_task(self.copilot_task.as_str().into());
        ui.set_copilot_detail(self.copilot_detail.as_str().into());
        ui.set_observe(self.observe);
        ui.set_usage(ModelRc::new(VecModel::from(self.usage.clone())));
        ui.set_usage_note(self.usage_note.as_str().into());
        ui.set_task_progress(if self.step_total > 0 {
            self.step_done as f32 / self.step_total as f32
        } else {
            0.0
        });
        ui.set_task_step(self.step_label().into());
        ui.set_perm_id(self.perm_id.as_str().into());
        ui.set_perm_title(self.perm_title.as_str().into());
        ui.set_perm_path(self.perm_detail.as_str().into());
        ui.set_queue_task(self.queue_task.as_str().into());
        ui.set_runtime(self.runtime.as_str().into());
        let settings = self.settings.borrow();
        ui.set_permissions(settings.permissions.as_str().into());
        ui.set_budget_text(settings.budget_label(self.lang.is_en()).into());
        ui.set_model_label(self.model.as_str().into());
        ui.set_model_state(self.model_state.as_str().into());
        ui.set_voice_on(self.voice_on);
    }

    /// 任务卡第二行：有步骤时显示「步骤 n/m · 标题」，否则显示副驾详情
    fn step_label(&self) -> String {
        // 暂停 / 接管 / 出错时展示控制结果，不保留上一轮的步骤文案
        if matches!(self.copilot_mode.as_str(), "paused" | "manual" | "error") {
            return self.copilot_detail.clone();
        }
        if self.step_total > 0 {
            format!(
                "{} {}/{} · {}",
                if self.lang.is_en() { "step" } else { "步骤" },
                self.step_index,
                self.step_total,
                self.step_title
            )
        } else if !self.step_title.is_empty() {
            self.step_title.clone()
        } else {
            self.copilot_detail.clone()
        }
    }

    /// 副驾模式的中英文标签
    fn copilot_label(&self) -> String {
        let en = self.lang.is_en();
        let label = match self.copilot_mode.as_str() {
            "observe" => {
                if en {
                    "OBSERVE"
                } else {
                    "观察"
                }
            }
            "busy" => {
                if en {
                    "RUNNING"
                } else {
                    "执行中"
                }
            }
            "waiting" => {
                if en {
                    "WAITING"
                } else {
                    "待授权"
                }
            }
            "paused" => {
                if en {
                    "PAUSED"
                } else {
                    "已暂停"
                }
            }
            "manual" => {
                if en {
                    "MANUAL"
                } else {
                    "你接管"
                }
            }
            "error" => {
                if en {
                    "ERROR"
                } else {
                    "错误"
                }
            }
            _ => {
                if en {
                    "IDLE"
                } else {
                    "空闲"
                }
            }
        };
        label.to_string()
    }

    /// 绑定侧坞按钮：只往 channel 里塞请求
    fn wire(&mut self, ui: &Panel) {
        if self.wired {
            return;
        }
        self.wired = true;
        // 设置项的点击回调统一走「改本地值 → 发请求」，落盘在 flush_actions
        let settings = self.settings.clone();
        let observe_tx = self.tx.clone();
        ui.on_set_observe(move |enabled| {
            let mut current = settings.borrow_mut();
            current.observe = enabled;
            let _ = observe_tx.send(current.request());
        });
        let settings = self.settings.clone();
        let permissions_tx = self.tx.clone();
        ui.on_set_permissions(move |permissions| {
            let mut current = settings.borrow_mut();
            current.set_permissions(permissions.as_str());
            let _ = permissions_tx.send(current.request());
        });
        let settings = self.settings.clone();
        let budget_tx = self.tx.clone();
        ui.on_bump_budget(move |delta| {
            let mut current = settings.borrow_mut();
            current.bump_budget(delta as f64);
            let _ = budget_tx.send(current.request());
        });
        let model_tx = self.tx.clone();
        ui.on_open_model(move || {
            let _ = model_tx.send(Request::ShowAgentModel);
        });
        let pause_tx = self.tx.clone();
        ui.on_pause_task(move || {
            let _ = pause_tx.send(Request::AgentControl {
                action: "pause".to_string(),
            });
        });
        let takeover_tx = self.tx.clone();
        ui.on_takeover_task(move || {
            let _ = takeover_tx.send(Request::AgentControl {
                action: "takeover".to_string(),
            });
        });
        let handback_tx = self.tx.clone();
        ui.on_handback_task(move || {
            let _ = handback_tx.send(Request::AgentControl {
                action: "handback".to_string(),
            });
        });
        let allow_tx = self.tx.clone();
        let allow_id = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let allow_id_ui = allow_id.clone();
        ui.on_allow_once(move || {
            let id = allow_id_ui.borrow().clone();
            if !id.is_empty() {
                let _ = allow_tx.send(Request::AgentPermissionReply {
                    id,
                    response: "once".to_string(),
                });
            }
        });
        let deny_tx = self.tx.clone();
        let deny_id = allow_id.clone();
        ui.on_deny_once(move || {
            let id = deny_id.borrow().clone();
            if !id.is_empty() {
                let _ = deny_tx.send(Request::AgentPermissionReply {
                    id,
                    response: "reject".to_string(),
                });
            }
        });
        let log_tx = self.tx.clone();
        ui.on_view_log(move || {
            let _ = log_tx.send(Request::ToggleAgentConsole);
        });
        // 语音回复开关：只改本地状态，Tick 里落盘并重绘
        let toggle_tx = self.toggle_tx.clone();
        ui.on_toggle_voice(move || {
            let _ = toggle_tx.send(());
        });
        // 把当前 permission id 同步给回调闭包
        self.perm_id_handle = Some(allow_id);
    }

    /// 语音开关：写盘后由 aos-voiced 决定是否朗读
    fn tick_voice(&mut self, ui: &Panel) -> bool {
        if self.toggle_rx.try_recv().is_err() {
            return false;
        }
        self.voice_on = !self.voice_on;
        save_voice_flag(self.voice_on);
        ui.set_voice_on(self.voice_on);
        true
    }

    fn flush_actions(&mut self) {
        while let Ok(request) = self.rx.try_recv() {
            // 设置项点击即落盘，再转发给合成器
            if matches!(request, Request::CopilotSettings { .. }) {
                if let Err(error) = self.settings.borrow().save() {
                    tracing::warn!(%error, "保存副驾设置失败");
                }
            }
            if let Some(client) = self.ipc.as_mut() {
                if let Err(error) = client.send(&request) {
                    tracing::warn!(%error, "发送侧坞请求失败");
                    self.ipc = None;
                    self.settings_published = false;
                    break;
                }
            }
        }
    }

    /// 连上合成器后把本地设置推一次，让 Agent 核心与工作台看到权威值
    fn publish_settings(&mut self) {
        if self.settings_published {
            return;
        }
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        let request = self.settings.borrow().request();
        if client.send(&request).is_ok() {
            self.settings_published = true;
        }
    }

    /// 状态标签按语言展示，原始状态保留给配色判断
    fn status_label(&self) -> String {
        let en = self.lang.is_en();
        let label = match self.status.as_str() {
            "OFFLINE" => {
                if en {
                    "OFFLINE"
                } else {
                    "离线"
                }
            }
            "READY" => {
                if en {
                    "READY"
                } else {
                    "就绪"
                }
            }
            "BUSY" => {
                if en {
                    "BUSY"
                } else {
                    "处理中"
                }
            }
            "ERROR" => {
                if en {
                    "ERROR"
                } else {
                    "错误"
                }
            }
            "SENT" => {
                if en {
                    "SENT"
                } else {
                    "已发送"
                }
            }
            other => other,
        };
        label.to_string()
    }

    /// 语言热切换：`~/.config/aos/locale` 变化后立即刷新界面
    fn sync_lang(&mut self, ui: &Panel) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
        // 用量提示与 READY/MISSING 也要跟着换语言，清掉缓存签名强制重建
        self.usage_at = None;
        self.usage_sig.clear();
        self.refresh_usage();
        self.render(ui);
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
                .map(|report| usage_rows(&report, self.lang))
        }) {
            Some((rows, note)) => (rows, note),
            None => (
                Vec::new(),
                if self.lang.is_en() {
                    "aos-agentd is not running or has not produced usage yet".to_string()
                } else {
                    "aos-agentd 未运行或尚未生成用量".to_string()
                },
            ),
        };
        if let Some(item) = crash_item() {
            usage.push(item);
        }
        // 引擎上报的用量优先覆盖 TOKENS 行
        if let Some((input, output, cost, sessions)) = self.engine_usage {
            let mut value = format!("{} · {sessions} SESS", format_tokens(input + output));
            if cost > 0.0 {
                value.push_str(&format!(" · ${cost:.2}"));
            }
            if let Some(row) = usage.iter_mut().find(|row| row.label.as_str() == "TOKENS") {
                row.value = value.into();
            } else {
                usage.push(usage_item("TOKENS", value));
            }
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
                    self.detail = if self.lang.is_en() {
                        "IPC send failed".to_string()
                    } else {
                        "IPC 发送失败".to_string()
                    };
                }
            },
            None => {
                self.detail = if self.lang.is_en() {
                    "IPC not connected".to_string()
                } else {
                    "IPC 未连接".to_string()
                };
                self.render(ui);
                return;
            }
        }

        self.transcript.push((">".to_string(), text));
        self.query.clear();
        self.status = "SENT".to_string();
        self.detail = if self.lang.is_en() {
            "Waiting for the agent reply…".to_string()
        } else {
            "等待 Agent 回复…".to_string()
        };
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

    /// 刷新真实计时；返回是否变化
    fn tick_runtime(&mut self) -> bool {
        let Some(since) = self.busy_since else {
            return false;
        };
        let secs = since.elapsed().as_secs();
        if secs == self.runtime_secs {
            return false;
        }
        self.runtime_secs = secs;
        self.runtime = format!("{:02}:{:02}", secs / 60, secs % 60);
        true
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
                    if self.stream_id.take().is_some() {
                        if let Some(last) = self.transcript.last_mut() {
                            last.1 = text;
                        } else {
                            self.transcript.push(("::".to_string(), text));
                        }
                    } else {
                        self.transcript.push(("::".to_string(), text));
                    }
                    trim_transcript(&mut self.transcript);
                    dirty = true;
                }
                Event::AgentDelta { id, text } => {
                    if self.stream_id.as_deref() == Some(id.as_str()) {
                        if let Some(last) = self.transcript.last_mut() {
                            last.1.push_str(&text);
                        }
                    } else {
                        self.transcript.push(("::".to_string(), text));
                        self.stream_id = Some(id);
                        trim_transcript(&mut self.transcript);
                    }
                    dirty = true;
                }
                Event::AgentStep {
                    index,
                    total,
                    done,
                    title,
                    state: _,
                } => {
                    self.step_index = index;
                    self.step_total = total;
                    self.step_done = done;
                    self.step_title = title;
                    dirty = true;
                }
                Event::AgentPermission { id, title, detail } => {
                    self.perm_id = id.clone();
                    self.perm_title = title;
                    self.perm_detail = detail;
                    if let Some(handle) = &self.perm_id_handle {
                        *handle.borrow_mut() = id;
                    }
                    dirty = true;
                }
                Event::AgentQueue { task } => {
                    self.queue_task = task;
                    dirty = true;
                }
                Event::AgentUsage {
                    input,
                    output,
                    cost,
                    sessions,
                } => {
                    self.engine_usage = Some((input, output, cost, sessions));
                    // 立即重建 USAGE 区块
                    self.usage_at = None;
                    self.usage_sig.clear();
                    dirty = true;
                }
                Event::CopilotState { mode, task, detail } => {
                    let busy = matches!(mode.as_str(), "busy" | "waiting" | "retry");
                    if busy && self.busy_since.is_none() {
                        self.busy_since = Some(Instant::now());
                        self.runtime_secs = 0;
                    } else if !busy {
                        self.busy_since = None;
                        self.runtime = "00:00".to_string();
                        self.runtime_secs = 0;
                    }
                    self.copilot_mode = mode;
                    self.copilot_task = task;
                    self.copilot_detail = detail;
                    dirty = true;
                }
                Event::CopilotSettings {
                    observe,
                    permissions,
                    budget,
                } => {
                    // 面板是设置的所有者：连上并推送过之后才接受回环值，
                    // 否则会把合成器缓存里的旧默认值写回本地文件
                    if self.settings_published {
                        let mut current = self.settings.borrow_mut();
                        if current.observe != observe
                            || current.permissions != permissions
                            || current.budget != budget
                        {
                            current.observe = observe;
                            current.permissions = permissions;
                            current.budget = budget;
                        }
                    }
                    self.observe = observe;
                    dirty = true;
                }
                Event::AgentModel {
                    provider,
                    model,
                    state,
                    ..
                } => {
                    self.model = if provider.is_empty() {
                        model
                    } else {
                        format!("{provider}/{model}")
                    };
                    self.model_state = state;
                    dirty = true;
                }
                Event::AgentPrompt { .. } => {
                    // 自己发出的提示词会回环，已在本地面板展示
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                _ => {}
            }
        }
        // 合成器重启会让旧连接静默失效：丢掉它，下一轮 Tick 重新订阅
        if self.ipc.as_ref().map(IpcClient::is_closed).unwrap_or(false) {
            tracing::warn!("合成器 IPC 已断开，准备重连");
            self.ipc = None;
            self.settings_published = false;
        }
        dirty
    }
}

impl ShellApp for PanelApp {
    type Ui = Panel;

    fn build_ui() -> Panel {
        let ui = Panel::new().expect("创建 Agent 面板 UI 失败");
        // UI 创建后立即套用界面语言
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-agent-panel"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        // 右侧常驻侧坞：上下都锚定，铺满顶栏与底栏之间的高度
        Anchor::TOP | Anchor::RIGHT | Anchor::BOTTOM
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        (copilot_width() as u32, copilot_height() as u32)
    }

    fn margin() -> (i32, i32, i32, i32) {
        (
            BAR_HEIGHT + float_gap(),
            float_gap(),
            HUD_STATUS_HEIGHT + float_gap(),
            0,
        )
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        // 副驾常驻在右上：点击后再取键盘，启动时不抢终端的输入焦点
        KeyboardInteractivity::OnDemand
    }

    fn on_event(&mut self, ui: &Panel, event: ShellEvent) -> ShellAction {
        // 事件入口统一比对语言文件，支持运行中热切换
        self.sync_lang(ui);
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => self.on_key(ui, keysym, text, modifiers),
            // 非模态侧坞失焦不退出：用户去操作别的窗口时它应继续待命
            ShellEvent::KeyboardFocus(_) => ShellAction::Continue,
            ShellEvent::Tick => {
                self.ensure_ipc();
                self.publish_settings();
                self.wire(ui);
                self.flush_actions();
                let usage_dirty = self.refresh_usage();
                let timed = self.tick_runtime();
                let voice_dirty = self.tick_voice(ui);
                if self.poll_ipc(ui) || usage_dirty || timed || voice_dirty {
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

/// 只保留最近的对话条，流式追加时也调用
fn trim_transcript(transcript: &mut Vec<(String, String)>) {
    if transcript.len() > MAX_MESSAGES {
        let drop = transcript.len() - MAX_MESSAGES;
        transcript.drain(..drop);
    }
}

/// 语音回复开关落盘位置：`~/.config/aos/voice`，内容为 on / off
fn voice_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("aos/voice"))
}

fn voice_flag() -> bool {
    match voice_path().and_then(|path| std::fs::read_to_string(path).ok()) {
        Some(text) => !text.trim().eq_ignore_ascii_case("off"),
        // 默认开启：语音是主要交互方式
        None => true,
    }
}

fn save_voice_flag(on: bool) {
    let Some(path) = voice_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, if on { "on\n" } else { "off\n" });
}

fn main() -> anyhow::Result<()> {    tracing_subscriber::fmt()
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

/// 引擎配置里的模型引用（`provider/model`），作为事件到达前的初始值
fn model_from_config() -> String {
    let path = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("aos/opencode-engine.json"),
        _ => match std::env::var_os("HOME") {
            Some(home) if !home.is_empty() => {
                PathBuf::from(home).join(".config/aos/opencode-engine.json")
            }
            _ => return String::new(),
        },
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|root| {
            root.get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// 从 usage.json 取展示行：首启选择优先，其次第一个已安装的 Agent
fn usage_rows(report: &Value, lang: Lang) -> (Vec<UsageItem>, String) {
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
        return (
            Vec::new(),
            if lang.is_en() {
                "No agent configuration available".to_string()
            } else {
                "没有可用的 Agent 配置".to_string()
            },
        );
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
            format!(
                "{name} · {}",
                if installed {
                    if lang.is_en() {
                        "READY"
                    } else {
                        "就绪"
                    }
                } else if lang.is_en() {
                    "MISSING"
                } else {
                    "未安装"
                }
            ),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn app_in(mode: &str, detail: &str) -> PanelApp {
        let mut app = PanelApp::new();
        app.copilot_mode = mode.to_string();
        app.copilot_detail = detail.to_string();
        app.step_total = 3;
        app.step_index = 2;
        app.step_title = "推理".to_string();
        app
    }

    #[test]
    fn paused_shows_control_result_not_stale_step() {
        let app = app_in("paused", "已暂停当前任务");
        assert_eq!(app.step_label(), "已暂停当前任务");
    }

    #[test]
    fn manual_shows_takeover_detail() {
        let app = app_in("manual", "由你接管");
        assert_eq!(app.step_label(), "由你接管");
    }

    #[test]
    fn busy_keeps_step_line() {
        let app = app_in("busy", "opencode 正在处理…");
        assert_eq!(app.step_label(), "步骤 2/3 · 推理");
    }

    #[test]
    fn paused_label_is_translated() {
        let mut app = PanelApp::new();
        app.copilot_mode = "paused".into();
        app.lang = Lang::Zh;
        assert_eq!(app.copilot_label(), "已暂停");
        app.copilot_mode = "manual".into();
        assert_eq!(app.copilot_label(), "你接管");
    }
}
