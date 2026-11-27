//! AOS Agent 对话后端：OpenCode 引擎桥
//!
//! 面板/工作台的提示词经 IPC 到达这里，转成 OpenCode 会话提示；引擎事件流
//! 再映射为步骤、授权、用量、排队与流式文本。协议细节在 `engine.rs`，
//! 事件映射在 `bridge.rs`，模型连接在 `settings.rs`。

mod bridge;
mod engine;
mod settings;

use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use aos_ipc::{Event, IpcClient, Request};
use tracing::{info, warn};

use bridge::BridgeState;
use engine::Engine;
use settings::ModelSettings;

const POLL: Duration = Duration::from_millis(150);
/// 排队上限：忙碌时最多暂存 8 条提示词，超出直接拒绝
const QUEUE_CAP: usize = 8;

/// 多槽排队：忙碌时按顺序暂存提示词，空闲后逐条派发。
/// 存全文，卡片只展示条数与首条前 60 字。
#[derive(Default)]
struct Queue {
    items: std::collections::VecDeque<String>,
}

impl Queue {
    /// 入队并返回面板卡片文本；队列已满时返回 None
    fn push(&mut self, text: String) -> Option<String> {
        if self.items.len() >= QUEUE_CAP {
            return None;
        }
        self.items.push_back(text);
        Some(self.card())
    }

    /// 面板卡片文本：空队列返回空串（收起卡片）
    fn card(&self) -> String {
        let head: String = self
            .items
            .front()
            .map(|text| text.chars().take(60).collect())
            .unwrap_or_default();
        if self.items.len() > 1 {
            format!("{} 条排队 · {head}", self.items.len())
        } else {
            head
        }
    }

    fn take(&mut self) -> Option<String> {
        self.items.pop_front()
    }

    fn clear(&mut self) {
        self.items.clear();
    }

    fn len(&self) -> usize {
        self.items.len()
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    info!(url = %std::env::var("AOS_OPENCODE_URL").unwrap_or_else(|_| "http://127.0.0.1:4096".into()), "OpenCode 引擎桥启动");

    let engine = Engine::new();
    let events = engine.subscribe();
    let (job_tx, job_rx) = mpsc::channel();

    let mut ipc: Option<IpcClient> = None;
    let mut session: Option<String> = None;
    let mut bridge = BridgeState::new();
    let mut model = settings::load();
    bridge.model = model.pair();
    let mut queue = Queue::default();
    let mut copilot = Copilot::new();
    let mut needs_report = true;
    let mut engine_seen = false;
    let mut job_busy = false;

    loop {
        if ipc.is_none() {
            match connect() {
                Ok(client) => {
                    info!("已连接合成器 IPC");
                    ipc = Some(client);
                    needs_report = true;
                }
                Err(error) => warn!(%error, "连接合成器 IPC 失败，稍后重试"),
            }
        }

        // 引擎可能晚于桥启动；首次健康后统计会话数并补报模型状态
        if !engine_seen && engine.health() {
            engine_seen = true;
            bridge.sessions = engine.session_count();
            bridge.sessions = bridge.sessions.max(1);
            send(&mut ipc, &bridge.usage());
            report_model(&mut ipc, &model, "ready", "");
            info!(sessions = bridge.sessions, "OpenCode 引擎就绪");
            // 桥重启后恢复上次会话；引擎已丢弃该会话时回落到新建
            if let Some(saved) = load_session() {
                if engine.session_exists(&saved) {
                    info!(session = %saved, "已恢复上次会话");
                    bridge.session = Some(saved.clone());
                    session = Some(saved);
                    send(
                        &mut ipc,
                        &Request::AgentReply {
                            text: ":: 已恢复上次会话".into(),
                        },
                    );
                } else {
                    info!(session = %saved, "上次会话已不存在，将新建");
                }
            }
        }

        let incoming = ipc
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default();
        for event in incoming {
            match event {
                Event::AgentPrompt { text } => {
                    let text = text.trim().to_string();
                    if text.is_empty() {
                        continue;
                    }
                    if bridge.busy {
                        match queue.push(text) {
                            Some(task) => {
                                send(&mut ipc, &Request::AgentQueue { task });
                                copilot.detail = format!("队列 {} 条", queue.len());
                                copilot.report(&mut ipc);
                            }
                            None => send(
                                &mut ipc,
                                &Request::AgentReply {
                                    text: format!(":: 队列已满（最多 {QUEUE_CAP} 条），请等待当前任务结束。"),
                                },
                            ),
                        }
                        continue;
                    }
                    dispatch(
                        &engine,
                        &mut session,
                        &mut bridge,
                        &mut copilot,
                        &mut ipc,
                        &model,
                        &text,
                    );
                }
                Event::CopilotObserve { enabled } => {
                    copilot.observe = enabled;
                    if !bridge.busy {
                        copilot.mode = if enabled { "observe" } else { "idle" }.to_string();
                        copilot.task.clear();
                        copilot.detail = if enabled {
                            "观察已开启，可读取焦点窗口标题".into()
                        } else {
                            "观察已关闭".into()
                        };
                        copilot.report(&mut ipc);
                    }
                }
                Event::AgentControl { action } => {
                    apply_control(
                        &action,
                        &engine,
                        &session,
                        &mut bridge,
                        &mut queue,
                        &mut copilot,
                        &mut ipc,
                    );
                }
                Event::AgentPermissionReply { id, response } => {
                    match engine.reply_permission(&id, &response) {
                        Ok(()) => info!(%id, %response, "权限回复已提交"),
                        Err(error) => {
                            warn!(%error, "权限回复失败");
                            send(
                                &mut ipc,
                                &Request::AgentReply {
                                    text: format!(":: 授权提交失败：{error}"),
                                },
                            );
                        }
                    }
                }
                Event::AgentModelQuery => {
                    let state = if model.pair().is_some() { "ready" } else { "missing" };
                    report_model(&mut ipc, &model, state, "");
                }
                Event::AgentModelTest {
                    provider,
                    model: model_id,
                    base_url,
                    api_key,
                    preset,
                } => {
                    if job_busy {
                        continue;
                    }
                    job_busy = true;
                    let settings = ModelSettings {
                        preset,
                        provider,
                        model: model_id,
                        base_url,
                        api_key,
                    };
                    report_model(&mut ipc, &model, "saving", "正在测试连接…");
                    let engine = engine.clone();
                    let tx = job_tx.clone();
                    thread::spawn(move || {
                        let result = settings.test(&engine);
                        let _ = tx.send(Job::Test(result));
                    });
                }
                Event::AgentModelSave {
                    provider,
                    model: model_id,
                    base_url,
                    api_key,
                    preset,
                } => {
                    if job_busy {
                        continue;
                    }
                    // 重启引擎会结束当前任务，先中止并清空队列
                    if let Some(session) = session.as_deref() {
                        let _ = engine.abort(session);
                    }
                    bridge.busy = false;
                    bridge.paused = false;
                    queue.clear();
                    send(&mut ipc, &Request::AgentQueue { task: String::new() });
                    job_busy = true;
                    let settings = ModelSettings {
                        preset,
                        provider,
                        model: model_id,
                        base_url,
                        api_key,
                    };
                    report_model(&mut ipc, &model, "saving", "正在保存并重启引擎…");
                    let engine = engine.clone();
                    let tx = job_tx.clone();
                    thread::spawn(move || {
                        let result = settings.save(&engine).and_then(|reference| {
                            settings::wait_ready(&engine, &reference)?;
                            Ok(reference)
                        });
                        let _ = tx.send(Job::Save(result));
                    });
                }
                Event::SurfaceFocused { id, title, app_id } => {
                    copilot.context = if id == 0 || (title.is_empty() && app_id.is_empty()) {
                        None
                    } else {
                        Some((app_id, title))
                    };
                }
                _ => {}
            }
        }

        // 模型测试 / 保存的后台结果
        match job_rx.try_recv() {
            Ok(Job::Test(Ok(detail))) => {
                job_busy = false;
                report_model(&mut ipc, &model, "ready", &detail);
            }
            Ok(Job::Test(Err(error))) => {
                job_busy = false;
                report_model(&mut ipc, &model, "error", &error.to_string());
            }
            Ok(Job::Save(Ok(reference))) => {
                job_busy = false;
                model = settings::load();
                bridge.model = model.pair();
                report_model(&mut ipc, &model, "ready", &format!("已切换到 {reference}"));
                send(
                    &mut ipc,
                    &Request::AgentReply {
                        text: format!(":: 模型已切换为 {reference}"),
                    },
                );
            }
            Ok(Job::Save(Err(error))) => {
                job_busy = false;
                report_model(&mut ipc, &model, "error", &error.to_string());
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => job_busy = false,
        }

        // 引擎事件
        while let Ok(event) = events.try_recv() {
            let requests = bridge.apply(&event, copilot.observe);
            for request in requests {
                send(&mut ipc, &request);
            }
            if bridge.just_idled {
                bridge.just_idled = false;
                copilot.mode = if copilot.observe { "observe" } else { "idle" }.to_string();
                copilot.task.clear();
                copilot.detail = "回复已返回".into();
                copilot.report(&mut ipc);
                if let Some(text) = queue.take() {
                    // 卡片更新为剩余条数；空队列时下发空串收起卡片
                    send(&mut ipc, &Request::AgentQueue { task: queue.card() });
                    dispatch(
                        &engine,
                        &mut session,
                        &mut bridge,
                        &mut copilot,
                        &mut ipc,
                        &model,
                        &text,
                    );
                }
            }
        }

        // 合成器重启会让旧连接静默失效，必须主动重连，否则收不到提示词与控制指令
        if ipc.as_ref().map(IpcClient::is_closed).unwrap_or(false) {
            warn!("合成器 IPC 已断开，准备重连");
            ipc = None;
        }

        if needs_report {
            needs_report = false;
            copilot.report(&mut ipc);
            let state = if model.pair().is_some() { "ready" } else { "missing" };
            report_model(&mut ipc, &model, state, "");
        }

        thread::sleep(POLL);
    }
}

enum Job {
    Test(Result<String>),
    Save(Result<String>),
}

/// 上次会话 id 的持久化路径（跨桥重启恢复）
fn session_path() -> Option<std::path::PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(std::env::var_os("HOME")?).join(".local/state"),
    };
    Some(base.join("aos/agent-session"))
}

fn load_session() -> Option<String> {
    let text = std::fs::read_to_string(session_path()?).ok()?;
    let id = text.trim().to_string();
    (!id.is_empty()).then_some(id)
}

fn save_session(id: &str) {
    let Some(path) = session_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(error) = std::fs::write(&path, id) {
        warn!(%error, "保存会话 id 失败");
    }
}

fn connect() -> Result<IpcClient> {
    let mut client = IpcClient::connect(aos_ipc::default_socket_path())?;
    client.send(&Request::Subscribe {
        name: "agent-chat".to_string(),
    })?;
    Ok(client)
}

fn send(ipc: &mut Option<IpcClient>, request: &Request) {
    if let Some(client) = ipc.as_mut() {
        if let Err(error) = client.send(request) {
            warn!(%error, "发送 IPC 请求失败");
        }
    }
}

fn report_model(ipc: &mut Option<IpcClient>, model: &ModelSettings, state: &str, detail: &str) {
    send(
        ipc,
        &Request::AgentModel {
            provider: model.provider.clone(),
            model: model.model.clone(),
            state: state.to_string(),
            detail: detail.to_string(),
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    engine: &Engine,
    session: &mut Option<String>,
    bridge: &mut BridgeState,
    copilot: &mut Copilot,
    ipc: &mut Option<IpcClient>,
    model: &ModelSettings,
    text: &str,
) {
    if !engine.health() {
        bridge.busy = false;
        copilot.mode = "error".into();
        copilot.detail = "OpenCode 引擎未运行".into();
        copilot.report(ipc);
        send(
            ipc,
            &Request::AgentStatus {
                state: "ERROR".into(),
                detail: copilot.detail.clone(),
            },
        );
        send(
            ipc,
            &Request::AgentReply {
                text: ":: 引擎未运行，请检查 aos-opencode 服务。".into(),
            },
        );
        return;
    }

    if session.is_none() {
        match engine.create_session() {
            Ok(id) => {
                info!(session = %id, "已创建引擎会话");
                save_session(&id);
                bridge.session = Some(id.clone());
                *session = Some(id);
            }
            Err(error) => {
                bridge.busy = false;
                copilot.mode = "error".into();
                copilot.detail = error.to_string().chars().take(120).collect();
                copilot.report(ipc);
                send(
                    ipc,
                    &Request::AgentReply {
                        text: format!(":: 无法创建会话：{error}"),
                    },
                );
                return;
            }
        }
    }

    let prompt = augment_prompt(copilot.observe, copilot.context.as_ref(), text);
    let reference = session.clone().unwrap_or_default();
    let pair = model.pair();
    match engine.prompt(&reference, pair.as_ref(), &prompt) {
        Ok(()) => {
            bridge.note_prompt(text);
            bridge.session = Some(reference);
            copilot.mode = "busy".into();
            copilot.task = text.chars().take(60).collect();
            copilot.detail = "opencode 正在处理…".into();
            copilot.report(ipc);
            send(
                ipc,
                &Request::AgentStatus {
                    state: "BUSY".into(),
                    detail: "引擎执行中".into(),
                },
            );
            send(
                ipc,
                &Request::AgentStep {
                    index: 1,
                    total: 0,
                    done: 0,
                    title: "推理".into(),
                    state: "running".into(),
                },
            );
            info!(len = text.len(), "提示词已下发");
        }
        Err(error) => {
            bridge.busy = false;
            copilot.mode = "error".into();
            copilot.detail = error.to_string().chars().take(120).collect();
            copilot.report(ipc);
            send(
                ipc,
                &Request::AgentReply {
                    text: format!(":: 下发失败：{error}"),
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_control(
    action: &str,
    engine: &Engine,
    session: &Option<String>,
    bridge: &mut BridgeState,
    queue: &mut Queue,
    copilot: &mut Copilot,
    ipc: &mut Option<IpcClient>,
) {
    match action {
        "pause" | "takeover" => {
            if let Some(session) = session.as_deref() {
                if let Err(error) = engine.abort(session) {
                    warn!(%error, "中止引擎会话失败");
                }
            }
            bridge.busy = false;
            bridge.paused = true;
            queue.clear();
            send(ipc, &Request::AgentQueue { task: String::new() });
            if action == "pause" {
                copilot.mode = "paused".into();
                copilot.detail = "已暂停当前任务".into();
                copilot.report(ipc);
                send(
                    ipc,
                    &Request::AgentStatus {
                        state: "PAUSED".into(),
                        detail: copilot.detail.clone(),
                    },
                );
                send(
                    ipc,
                    &Request::AgentReply {
                        text: ":: 已暂停当前任务，对话记录保留。".into(),
                    },
                );
            } else {
                copilot.mode = "manual".into();
                copilot.task.clear();
                copilot.detail = "由你接管".into();
                copilot.report(ipc);
                send(
                    ipc,
                    &Request::AgentStatus {
                        state: "MANUAL".into(),
                        detail: copilot.detail.clone(),
                    },
                );
                send(
                    ipc,
                    &Request::AgentReply {
                        text: ":: 已停止 Agent，由你继续操作。".into(),
                    },
                );
            }
        }
        "handback" if !bridge.busy => {
            bridge.paused = false;
            copilot.mode = if copilot.observe { "observe" } else { "idle" }.to_string();
            copilot.task.clear();
            copilot.detail = "已交还给 Agent".into();
            copilot.report(ipc);
            send(
                ipc,
                &Request::AgentStatus {
                    state: "READY".into(),
                    detail: copilot.detail.clone(),
                },
            );
        }
        _ => {}
    }
}

fn augment_prompt(
    observe: bool,
    context: Option<&(String, String)>,
    text: &str,
) -> String {
    if !observe {
        return text.to_string();
    }
    match context {
        Some((app_id, title)) => {
            format!("[AOS 上下文] 应用：{app_id} 窗口：{title}\n{text}")
        }
        None => text.to_string(),
    }
}

struct Copilot {
    observe: bool,
    mode: String,
    task: String,
    detail: String,
    context: Option<(String, String)>,
}

impl Copilot {
    fn new() -> Self {
        Self {
            observe: false,
            mode: "idle".to_string(),
            task: String::new(),
            detail: String::new(),
            context: None,
        }
    }

    fn report(&self, ipc: &mut Option<IpcClient>) {
        send(
            ipc,
            &Request::CopilotState {
                mode: self.mode.clone(),
                task: self.task.clone(),
                detail: self.detail.clone(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Queue, QUEUE_CAP};

    #[test]
    fn queue_keeps_full_text_and_truncates_card() {
        let mut queue = Queue::default();
        let text = "写一段很长的说明".repeat(10);
        let card = queue.push(text.clone()).expect("入队成功");
        assert_eq!(card.chars().count(), 60, "卡片只展示前 60 字");
        assert_eq!(queue.take().as_deref(), Some(text.as_str()), "派发时必须用全文");
        assert!(queue.take().is_none(), "取走后清空");
    }

    #[test]
    fn clear_drops_pending_prompt() {
        let mut queue = Queue::default();
        queue.push("暂停前的任务".into());
        queue.clear();
        assert!(queue.take().is_none(), "暂停/接管后丢弃排队");
    }

    #[test]
    fn queue_holds_multiple_prompts_in_order() {
        let mut queue = Queue::default();
        queue.push("第一条".into()).expect("入队");
        let card = queue.push("第二条".into()).expect("入队");
        assert_eq!(card, "2 条排队 · 第一条", "卡片显示条数与首条");
        assert_eq!(queue.take().as_deref(), Some("第一条"));
        assert_eq!(queue.take().as_deref(), Some("第二条"), "按入队顺序派发");
        assert!(queue.card().is_empty(), "空队列卡片收起");
    }

    #[test]
    fn queue_rejects_when_full() {
        let mut queue = Queue::default();
        for i in 0..QUEUE_CAP {
            assert!(queue.push(format!("任务{i}")).is_some());
        }
        assert!(queue.push("超限".into()).is_none(), "满队列拒绝新任务");
        assert_eq!(queue.len(), QUEUE_CAP);
    }
}
