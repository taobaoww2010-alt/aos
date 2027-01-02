//! AOS Agent 对话后端：OpenCode 引擎桥
//!
//! 面板/工作台的提示词经 IPC 到达这里，转成 OpenCode 会话提示；引擎事件流
//! 再映射为步骤、授权、用量、排队与流式文本。协议细节在 `engine.rs`，
//! 事件映射在 `bridge.rs`，模型连接在 `settings.rs`。

mod bridge;
mod controller;
mod engine;
mod learn;
mod settings;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use aos_ipc::{Event, IpcClient, Request};
use tracing::{debug, info, warn};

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
    let mut spend = Spend::load();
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
                    // 知识直达：纯查询 / 已激活 skill / 已知坑都不经 LLM，
                    // 也不受预算与 busy 队列影响（设计文档 §6.4.3）。引擎停掉时
                    // 这三条分支仍能完成，这正是「知识在 OS 里」的验收形态。
                    let knowledge = load_knowledge();
                    let route = controller::classify(&text, &knowledge);
                    if route.is_direct() {
                        handle_direct(route, &mut ipc, &mut copilot);
                        continue;
                    }
                    let extra_context = match &route {
                        controller::Route::Llm { context } => context.clone(),
                        _ => String::new(),
                    };
                    // 每日预算到额后不再受理新任务；已在跑的任务不受影响
                    spend.roll();
                    if spend.blocked(copilot.budget) {
                        let limit = copilot.budget;
                        warn!(spent = spend.yuan, limit, "今日预算已用完，拒绝新任务");
                        send(
                            &mut ipc,
                            &Request::AgentReply {
                                text: format!(
                                    ":: 今日预算已用完（¥{:.2} / 上限 ¥{limit:.2}），请在面板调高预算后再试。",
                                    spend.yuan
                                ),
                            },
                        );
                        copilot.mode = "error".into();
                        copilot.task.clear();
                        copilot.detail = format!("预算已用完 ¥{:.2}", spend.yuan);
                        copilot.report(&mut ipc);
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
                        &extra_context,
                    );
                }
                Event::CopilotSettings {
                    observe,
                    permissions,
                    budget,
                } => {
                    info!(observe, %permissions, budget, "副驾设置已更新");
                    copilot.permissions = permissions;
                    copilot.budget = budget;
                    if copilot.observe != observe {
                        copilot.observe = observe;
                        if !bridge.busy {
                            copilot.mode = if observe { "observe" } else { "idle" }.to_string();
                            copilot.task.clear();
                            copilot.detail = if observe {
                                "观察已开启，可读取焦点窗口标题".into()
                            } else {
                                "观察已关闭".into()
                            };
                            copilot.report(&mut ipc);
                        }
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
                // 意志网关的定向回执：直达 skill 提交后的最终结果
                Event::WillApplied {
                    request_id,
                    generation,
                    ok,
                    error,
                } => {
                    info!(request_id, generation, ok, %error, "意志变更回执");
                    let text = if ok {
                        format!(":: 已生效（generation {generation}）")
                    } else {
                        format!(":: 变更被拒绝：{error}")
                    };
                    send(&mut ipc, &Request::AgentReply { text });
                    if bridge.busy {
                        bridge.busy = false;
                    }
                    copilot.mode = if ok { "idle" } else { "error" }.to_string();
                    copilot.task.clear();
                    copilot.detail = if ok {
                        format!("意志已落盘 generation {generation}")
                    } else {
                        "意志变更被拒".to_string()
                    };
                    copilot.report(&mut ipc);
                }
                // 广播事件由各 shell 消费，agent 侧无需处理
                Event::WillChanged { .. } | Event::WillSnapshot { .. } => {}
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
                // 一轮问答结束：把问题与结论沉淀进知识库，下次遇到同类问题直接用
                if let Request::AgentReply { text } = &request {
                    if learn::remember(&bridge.question, text) {
                        info!(chars = text.chars().count(), "已沉淀为知识");
                    }
                }
                // 权限策略：拒绝全部 / 只读自动允许，其余仍弹授权卡
                if let Request::AgentPermission { id, title, .. } = &request {
                    if !id.is_empty() {
                        if let Some(response) = auto_reply(&copilot.permissions, title) {
                            info!(%id, tool = %title, response, "权限策略自动处理");
                            if let Err(error) = engine.reply_permission(id, response) {
                                warn!(%error, "权限自动回复失败");
                            }
                            continue;
                        }
                    }
                }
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
                        // 排队任务在入队时已过知识分类，此处不再重复注入切片
                        "",
                    );
                }
            }
        }

        // 引擎累计花费变化时记账（预算按日累计）
        spend.sync(bridge.cost());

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

/// 意志账本目录：生产 `/var/lib/aos`，`AOS_WILL_DIR` 可覆盖（容器/测试）
fn will_dir() -> std::path::PathBuf {
    std::env::var_os("AOS_WILL_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(aos_ipc::will::DEFAULT_STATE_DIR))
}

/// 知识库目录：生产 /var/lib/aos（与 distill/skills-drafts/账本同域；包 G4 修正——
/// 旧实现读 $XDG_STATE_HOME/aos，在 agent-runtime unit（XDG_STATE_HOME=/var/lib/aos/agent）
/// 下错位为 /var/lib/aos/agent/aos，导致 distill 沉淀的技能永不可直达消费）。
/// AOS_KNOWLEDGE_DIR 可覆盖（测试）。
fn knowledge_dir() -> std::path::PathBuf {
    aos_ipc::mind::knowledge_dir()
}

/// 加载知识库；缺 `mind/current.json` 时用意志账本兜底，保证无 LLM 也能答纯查询
fn load_knowledge() -> aos_ipc::mind::KnowledgeStore {
    let knowledge = aos_ipc::mind::KnowledgeStore::load(knowledge_dir());
    if knowledge.mind.is_some() {
        return knowledge;
    }
    match aos_ipc::will::WillStore::open(will_dir()) {
        Ok(store) => knowledge.with_will_fallback(&store),
        Err(error) => {
            debug!(%error, "读取意志账本失败，知识库保持空");
            knowledge
        }
    }
}

/// 意志请求的关联 id：进程内单调递增
fn next_request_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// 引擎（LLM）不可用时的兜底答复。
///
/// 验收口径「关模型身份仍在场」：模型掉线不等于 agent 消失。身份（`AgentIdentity`）
/// 与已沉淀知识（`KnowledgeStore`）仍在，能在本地答的仍然答；答不了才明确说明
/// 需要引擎。纯文本、无副作用，不调用任何外部服务。
fn offline_reply(
    identity: &aos_ipc::mind::AgentIdentity,
    knowledge: &aos_ipc::mind::KnowledgeStore,
    text: &str,
) -> String {
    let mut lines = vec![format!(
        ":: 我是「{}」（{}），引擎未运行，请检查 aos-opencode 服务。",
        identity.name, identity.role
    )];

    // 知识可读可答：能直达的仍然直达（纯查询 / 已沉淀问答 / 回滚），不依赖模型
    let route = controller::classify(text, knowledge);
    match route {
        controller::Route::DirectAnswer { reply } | controller::Route::KnownAnswer { reply } => {
            lines.push(reply);
        }
        controller::Route::Pitfall { reply } => lines.push(reply),
        controller::Route::Rollback { to_generation, .. } => {
            // 回滚是本地账本操作，离线同样可执行（同样不调用模型）
            lines.push(format!(
                "已回滚到 generation {to_generation}（账本追加新条目，可再回滚）。"
            ));
        }
        controller::Route::Goal { command } => {
            // 长期目标是本地守护进程操作，离线（引擎不可用）同样可执行
            lines.push(execute_goal(command));
        }
        controller::Route::Capability { command } => {
            // 能力/授权是本地 aos-caps 操作，离线同样可执行（包 F）
            lines.push(execute_cap(command));
        }
        controller::Route::PlanRun {
            id,
            title,
            steps,
            reply,
        } => {
            // G5 多步计划是本地 aos-plan 操作，离线（引擎不可用）同样可执行
            lines.push(execute_plan(&id, &title, &steps, &reply));
        }
        _ => {
            lines.push("（离线状态下无法推理新问题；配置与知识仍可查询。）".to_string());
        }
    }
    lines.join("\n")
}

/// 长期目标状态目录（与 aos-goald.service 的 `--state-dir` 一致；可用环境变量覆盖）
fn goald_state_dir() -> String {
    std::env::var("AOS_GOALD_STATE_DIR").unwrap_or_else(|_| "/var/lib/aos/goal".to_string())
}

/// 执行 aos-goald 子命令（纯本地进程，不经过 LLM / 网络）
fn run_goald(args: &[&str]) -> std::result::Result<String, String> {
    let bin = std::env::var("AOS_GOALD_BIN").unwrap_or_else(|_| "/usr/bin/aos-goald".to_string());
    let output = std::process::Command::new(&bin)
        .arg("--state-dir")
        .arg(goald_state_dir())
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 {bin}：{error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

/// 把自然语言解析出的长期目标指令落到 aos-goald，并返回给用户看的回执
fn execute_goal(command: controller::GoalCommand) -> String {
    use controller::GoalCommand;
    match command {
        GoalCommand::Add {
            id,
            sensor,
            op,
            threshold,
            for_s,
            cooldown_s,
            action,
            message,
            reply,
        } => {
            let threshold_s = threshold.to_string();
            let for_s_s = for_s.to_string();
            let cooldown_s_s = cooldown_s.to_string();
            // --actor/--reason：规则增删改写入 aos-core will 账本时留下「谁为了什么改了哪条目标」
            let args = [
                "add",
                "--id",
                &id,
                "--sensor",
                &sensor,
                "--op",
                &op,
                "--threshold",
                &threshold_s,
                "--for",
                &for_s_s,
                "--cooldown",
                &cooldown_s_s,
                "--action",
                &action,
                "--message",
                &message,
                "--actor",
                "agent",
                "--reason",
                "nl-goal",
            ];
            match run_goald(&args) {
                Ok(_) => reply,
                Err(error) if error.contains("duplicate id") => {
                    // 同一目标再说一次 = 更新：先移除旧规则再写入新参数
                    let _ = run_goald(&[
                        "remove",
                        &id,
                        "--actor",
                        "agent",
                        "--reason",
                        "nl-goal-update",
                    ]);
                    match run_goald(&args) {
                        Ok(_) => reply.replacen("已设置", "已更新", 1),
                        Err(error) => format!("更新长期目标失败：{error}"),
                    }
                }
                Err(error) => format!("设置长期目标失败：{error}"),
            }
        }
        GoalCommand::List => match run_goald(&["list"]) {
            Ok(out) if !out.is_empty() => format!("当前长期目标：\n{out}"),
            Ok(_) => "当前没有任何长期目标。".to_string(),
            Err(error) => format!("读取长期目标失败：{error}"),
        },
        GoalCommand::Remove { id, reply } => match run_goald(&[
            "remove",
            &id,
            "--actor",
            "agent",
            "--reason",
            "nl-goal-remove",
        ]) {
            Ok(_) => reply,
            Err(error) => format!("取消长期目标失败：{error}"),
        },
    }
}

/// 能力/授权状态目录（aos-caps 的 `--state-dir`，与 aos-goald 的 goal 目录一致；可覆盖）
fn caps_goal_dir() -> String {
    std::env::var("AOS_GOALD_STATE_DIR").unwrap_or_else(|_| "/var/lib/aos/goal".to_string())
}

/// aos-caps 二进制路径（可用 AOS_CAPS_BIN 覆盖，测试用）
fn caps_bin() -> String {
    std::env::var("AOS_CAPS_BIN").unwrap_or_else(|_| "/usr/bin/aos-caps".to_string())
}

/// 执行 aos-caps 子命令（纯本地进程，不经过 LLM / 网络）
fn run_caps(args: &[&str]) -> std::result::Result<String, String> {
    let bin = caps_bin();
    let output = std::process::Command::new(&bin)
        .arg("--state-dir")
        .arg(caps_goal_dir())
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 {bin}：{error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

/// 把自然语言解析出的能力/授权指令落到 aos-caps，并返回给用户看的回执（包 F）
fn execute_cap(command: controller::CapCommand) -> String {
    use controller::CapCommand;
    match command {
        CapCommand::List => match run_caps(&["status"]) {
            Ok(out) if !out.is_empty() => format!("能力与授权状态：\n{out}"),
            Ok(_) => "当前没有能力记录。".to_string(),
            Err(error) => format!("读取能力状态失败：{error}"),
        },
        CapCommand::Grant { rule, cap, reply } => match run_caps(&[
            "grant",
            "--for-rule",
            &rule,
            "--cap",
            &cap,
            "--actor",
            "agent",
            "--reason",
            "nl-cap-grant",
        ]) {
            // 回执带上 aos-caps 的 ASCII 结果行（CAP_GRANT ...），既是用户确认也是门禁/审计证据
            Ok(out) if !out.is_empty() => format!("{reply}\n{out}"),
            Ok(_) => reply,
            Err(error) => format!("授权失败：{error}"),
        },
        CapCommand::Release { rule, reply } => match run_caps(&["release", "--for-rule", &rule]) {
            Ok(_) => reply,
            Err(error) => format!("释放授权失败：{error}"),
        },
    }
}

/// G5 计划状态目录（aos-plan 的 `--state-dir`；默认 /var/lib/aos，可覆盖）
fn plan_state_dir() -> String {
    std::env::var("AOS_PLAN_STATE_DIR").unwrap_or_else(|_| "/var/lib/aos".to_string())
}

/// aos-plan 二进制路径（可用 AOS_PLAN_BIN 覆盖，测试/门禁用）
fn plan_bin() -> String {
    std::env::var("AOS_PLAN_BIN").unwrap_or_else(|_| "/usr/bin/aos-plan".to_string())
}

/// 执行 aos-plan 子命令（纯本地进程，不经过 LLM / 网络）
fn run_plan(args: &[&str]) -> std::result::Result<String, String> {
    let bin = plan_bin();
    let output = std::process::Command::new(&bin)
        .arg("--state-dir")
        .arg(plan_state_dir())
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 {bin}：{error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        // cmd_run 对 failed 计划返回 1，但诊断全在 stdout；两者都带回，不吞证据
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("{stderr}\n{stdout}").trim().to_string())
    }
}

/// 把确定性解析出的多步计划落到 aos-plan（new → run），返回带 ASCII 结果行的回执。
///
/// 回执既给用户确认，也作为 QEMU/真机门禁的审计证据；失败不包装成成功。
fn execute_plan(
    id: &str,
    title: &str,
    steps: &[controller::PlanStep],
    reply: &str,
) -> String {
    let mut args: Vec<String> = vec![
        "new".into(),
        "--id".into(),
        id.into(),
        "--title".into(),
        title.into(),
    ];
    for step in steps {
        args.extend([
            "--step-kind".into(),
            step.kind.into(),
            "--step-target".into(),
            step.target.clone(),
            "--step-verify".into(),
            step.verify.clone(),
        ]);
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut out = vec![reply.to_string()];
    if let Err(error) = run_plan(&refs) {
        out.push(format!("PLAN_NEW_FAILED: {error}"));
        return out.join("\n");
    }
    match run_plan(&["run", id]) {
        Ok(result) => out.push(result),
        Err(error) => out.push(format!("PLAN_RUN_FAILED: {error}")),
    }
    out.join("\n")
}

/// 知识直达分支的落地：只发 IPC 回复 / WillPatch，完全不触碰引擎
fn handle_direct(
    route: controller::Route,
    ipc: &mut Option<IpcClient>,
    copilot: &mut Copilot,
) {
    match route {
        controller::Route::DirectAnswer { reply } => {
            info!("知识直达：纯查询");
            send(ipc, &Request::AgentReply { text: reply });
            copilot.mode = "idle".into();
            copilot.task.clear();
            copilot.detail = "知识直达（未调用模型）".into();
            copilot.report(ipc);
        }
        controller::Route::KnownAnswer { reply } => {
            info!("知识直达：已沉淀问答");
            send(ipc, &Request::AgentReply { text: reply });
            copilot.mode = "idle".into();
            copilot.task.clear();
            copilot.detail = "知识直达（已沉淀问答）".into();
            copilot.report(ipc);
        }
        controller::Route::DirectSkill {
            skill,
            will_path,
            new_value,
            reply,
        } => {
            let request_id = next_request_id();
            info!(
                skill = %skill.name,
                %will_path,
                %new_value,
                request_id,
                "知识直达：执行技能"
            );
            send(
                ipc,
                &Request::WillPatch {
                    request_id,
                    actor: "agent".to_string(),
                    path: will_path,
                    new: serde_json::json!(new_value),
                    reason: format!("skill:{}", skill.name),
                },
            );
            send(ipc, &Request::AgentReply { text: reply });
            send(
                ipc,
                &Request::AgentStatus {
                    state: "BUSY".into(),
                    detail: format!("技能 {} 已提交", skill.name),
                },
            );
            copilot.mode = "busy".into();
            copilot.task = format!("技能 {}", skill.name);
            copilot.detail = format!("直达执行 {new_value}");
            copilot.report(ipc);
        }
        controller::Route::Pitfall { reply } => {
            info!("知识直达：已知坑拦截");
            send(ipc, &Request::AgentReply { text: reply });
            copilot.mode = "error".into();
            copilot.task.clear();
            copilot.detail = "命中已知坑，已拦截".into();
            copilot.report(ipc);
        }
        controller::Route::Rollback {
            to_generation,
            reply,
        } => {
            let request_id = next_request_id();
            info!(to_generation, request_id, "知识直达：回滚");
            send(
                ipc,
                &Request::WillRollback {
                    request_id,
                    to_generation,
                },
            );
            send(ipc, &Request::AgentReply { text: reply });
            send(
                ipc,
                &Request::AgentStatus {
                    state: "BUSY".into(),
                    detail: format!("回滚到 generation {to_generation} 已提交"),
                },
            );
            copilot.mode = "busy".into();
            copilot.task = format!("回滚 generation {to_generation}");
            copilot.detail = format!("回滚到 generation {to_generation}");
            copilot.report(ipc);
        }
        controller::Route::Goal { command } => {
            info!("知识直达：长期目标（aos-goald）");
            let reply = execute_goal(command);
            send(ipc, &Request::AgentReply { text: reply });
            copilot.mode = "idle".into();
            copilot.task.clear();
            copilot.detail = "长期目标（未调用模型）".into();
            copilot.report(ipc);
        }
        controller::Route::Capability { command } => {
            info!("知识直达：能力/授权（aos-caps）");
            let reply = execute_cap(command);
            send(ipc, &Request::AgentReply { text: reply });
            copilot.mode = "idle".into();
            copilot.task.clear();
            copilot.detail = "能力/授权（未调用模型）".into();
            copilot.report(ipc);
        }
        controller::Route::PlanRun {
            id,
            title,
            steps,
            reply,
        } => {
            info!(%id, steps = steps.len(), "知识直达：多步计划（aos-plan）");
            let text = execute_plan(&id, &title, &steps, &reply);
            send(ipc, &Request::AgentReply { text });
            copilot.mode = "idle".into();
            copilot.task.clear();
            copilot.detail = format!("多步计划 {} 步（未调用模型）", steps.len());
            copilot.report(ipc);
        }
        // 非直达路由不会走到这里
        controller::Route::Llm { .. } => {}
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
            base_url: model.base_url.clone(),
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
    extra_context: &str,
) {
    if !engine.health() {
        bridge.busy = false;
        // 验收口径「关模型身份仍在场」：引擎（LLM）不可用时，agent 的身份
        // 与已沉淀知识不随之消失。此处仍给出身份与可答内容，而不是只剩一句报错。
        let knowledge = load_knowledge();
        let identity = knowledge
            .mind
            .as_ref()
            .map(|mind| mind.identity.clone())
            .unwrap_or_default();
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
                text: offline_reply(&identity, &knowledge, text),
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

    let system = build_system_prompt(copilot.observe, copilot.context.as_ref(), text, extra_context);
    let reference = session.clone().unwrap_or_default();
    let pair = model.pair();
    match engine.prompt(&reference, pair.as_ref(), Some(system.as_str()), text) {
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

/// 组装系统提示（独立于用户文本）：身份 + 这台机器的真实运行态 + 已沉淀知识 +
/// 焦点窗口观察。用户原文单独作为 user 消息送给推理服务，不再和上下文拼在一起——
/// 旧实现把上下文前置到 user 文本里，模型会把 `[这台机器] …` 原样复述。
fn build_system_prompt(
    observe: bool,
    context: Option<&(String, String)>,
    text: &str,
    extra_context: &str,
) -> String {
    let mut prompt = String::from(
        "你是 AOS 操作系统的主体智能体，始终用简体中文简洁、直接地回答。\n\
         下面方括号块给出这台机器的真实状态与已沉淀的知识；回答时优先采用，\
         不要复述原始字段名，也不要编造不存在的状态。\n",
    );
    // 控制循环给的相关切片（[这台机器]/[系统状态]/[可用做法]/[我记得]），不放全量
    if !extra_context.trim().is_empty() {
        prompt.push_str(extra_context);
        if !extra_context.ends_with('\n') {
            prompt.push('\n');
        }
    }
    // 先放进知识库里最相关的条目：这是「学会的东西」在下一轮生效的地方
    if let Some(block) = learn::context_block(text) {
        info!(lines = block.lines().count() - 2, "注入已知知识");
        prompt.push_str(&block);
    }
    if observe {
        if let Some((app_id, title)) = context {
            prompt.push_str(&format!("[AOS 上下文] 应用：{app_id} 窗口：{title}\n"));
        }
    }
    prompt
}

struct Copilot {
    observe: bool,
    /// 权限策略：ask / read-only / deny
    permissions: String,
    /// 每日预算上限（元），0 表示不限
    budget: f64,
    mode: String,
    task: String,
    detail: String,
    context: Option<(String, String)>,
}

impl Copilot {
    fn new() -> Self {
        let (observe, permissions, budget) = load_settings();
        Self {
            observe,
            permissions,
            budget,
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

/// 权限策略：返回 `Some(reply)` 表示自动回复，`None` 表示仍弹授权卡
fn auto_reply(policy: &str, tool: &str) -> Option<&'static str> {
    match policy {
        "deny" => Some("reject"),
        "read-only" if is_read_only(tool) => Some("once"),
        _ => None,
    }
}

/// 只读工具白名单：`read-only` 策略下自动允许，其余仍弹授权卡
///
/// 联网工具（webfetch / websearch）不在白名单内，避免绕过授权卡访问外网。
fn is_read_only(tool: &str) -> bool {
    matches!(
        tool.trim().to_lowercase().as_str(),
        "read" | "list" | "glob" | "grep" | "todoread"
    )
}

/// 面板保存的副驾设置：`~/.config/aos/copilot.json`（面板是唯一写入方）
///
/// 读不到时用默认值：不观察 / 每次询问 / 每日 2 元。
fn load_settings() -> (bool, String, f64) {
    let path = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::PathBuf::from(dir).join("aos/copilot.json"))
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config/aos/copilot.json"))
        });
    let root: serde_json::Value = path
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    let observe = root
        .get("observe")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let permissions = root
        .get("permissions")
        .and_then(serde_json::Value::as_str)
        .filter(|value| matches!(*value, "ask" | "read-only" | "deny"))
        .unwrap_or("ask")
        .to_string();
    let budget = root
        .get("budget")
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(2.0);
    (observe, permissions, budget)
}

/// 引擎按美元上报花费，预算按人民币口径限制（近似汇率，只用于上限提醒）
const USD_CNY: f64 = 7.2;

/// 每日花费账本：`<state>/aos/copilot-spend.json`
///
/// 引擎的累计花费是进程内累加的，这里只把增量折成人民币记到当天。
struct Spend {
    day: String,
    /// 当天已花费（元）
    yuan: f64,
    /// 上次看到的引擎累计花费（美元）
    seen: f64,
    /// 已落盘的值（day, yuan, seen），避免每轮重复写文件
    written: Option<(String, f64, f64)>,
}

impl Spend {
    fn load() -> Self {
        let mut spend = Self {
            day: today(),
            yuan: 0.0,
            seen: 0.0,
            written: None,
        };
        if let Some(root) = spend_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        {
            spend.restore(&root);
        }
        spend
    }

    /// 从账本 JSON 恢复当天数据；旧格式没有 `seen` 时按 0 处理。
    fn restore(&mut self, root: &serde_json::Value) {
        let day = root
            .get("day")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if day == self.day {
            self.yuan = root
                .get("yuan")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            // 桥重启、引擎未重启时必须恢复 seen，否则会把引擎累计当增量重复计费
            self.seen = root
                .get("seen")
                .and_then(serde_json::Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(0.0);
        }
    }

    /// 跨天时清零（受理新任务与记账变化前调用）
    fn roll(&mut self) {
        let today = today();
        if today != self.day {
            self.day = today;
            self.yuan = 0.0;
            self.written = None;
            self.save();
        }
    }

    /// 引擎累计花费变化时把增量记到今天
    fn sync(&mut self, cost_usd: f64) {
        if cost_usd > self.seen {
            self.roll();
            self.yuan += (cost_usd - self.seen) * USD_CNY;
            self.seen = cost_usd;
            self.save();
        } else if cost_usd < self.seen {
            // 引擎重启后累计值归零：必须落盘，否则桥随后重启会读到过期的旧 seen，
            // 低于旧 seen 的新增花费会被静默漏记
            self.seen = cost_usd;
            self.save();
        }
    }

    /// 预算为 0 表示不限
    fn blocked(&self, budget: f64) -> bool {
        budget > 0.0 && self.yuan >= budget
    }

    /// 是否需要落盘：yuan / seen 任一变化超过阈值都要写，避免 seen 变了却不持久化
    fn dirty(&self) -> bool {
        match &self.written {
            Some((day, yuan, seen)) => {
                *day != self.day
                    || (*yuan - self.yuan).abs() >= 0.005
                    || (*seen - self.seen).abs() >= 0.005
            }
            None => true,
        }
    }

    fn save(&mut self) {
        if !self.dirty() {
            return;
        }
        let Some(path) = spend_path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let body = serde_json::json!({ "day": self.day, "yuan": self.yuan, "seen": self.seen });
        match serde_json::to_string(&body) {
            Ok(text) => {
                if let Err(error) = std::fs::write(&path, text) {
                    warn!(%error, "写入预算账本失败");
                    return;
                }
                self.written = Some((self.day.clone(), self.yuan, self.seen));
            }
            Err(error) => warn!(%error, "序列化预算账本失败"),
        }
    }
}

fn spend_path() -> Option<std::path::PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(std::env::var_os("HOME")?).join(".local/state"),
    };
    Some(base.join("aos/copilot-spend.json"))
}

/// 本地日期（YYYY-MM-DD），账本按它切天
fn today() -> String {
    std::process::Command::new("date")
        .arg("+%F")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard};

    use super::{
        auto_reply, build_system_prompt, is_read_only, today, Copilot, Queue, Spend, USD_CNY,
        QUEUE_CAP,
    };
    use aos_ipc::Request;

    /// 账本依赖进程级环境变量，单测串行化并重定向到临时目录，避免污染真实 state
    static SPEND_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct SpendSandbox {
        _guard: MutexGuard<'static, ()>,
        dir: PathBuf,
        prev: Option<OsString>,
    }

    impl SpendSandbox {
        fn new() -> Self {
            let guard = SPEND_ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let dir = std::env::temp_dir().join(format!("aos-spend-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::create_dir_all(&dir);
            let prev = std::env::var_os("XDG_STATE_HOME");
            std::env::set_var("XDG_STATE_HOME", &dir);
            Self {
                _guard: guard,
                dir,
                prev,
            }
        }

        fn path(&self) -> PathBuf {
            self.dir.join("aos/copilot-spend.json")
        }

        fn write(&self, body: &str) {
            let path = self.path();
            let _ = std::fs::create_dir_all(path.parent().expect("账本路径有父目录"));
            std::fs::write(path, body).expect("写测试账本成功");
        }

        fn read_seen(&self) -> f64 {
            let text = std::fs::read_to_string(self.path()).expect("账本已落盘");
            let root: serde_json::Value = serde_json::from_str(&text).expect("账本是合法 JSON");
            root["seen"].as_f64().expect("账本含 seen 字段")
        }
    }

    impl Drop for SpendSandbox {
        fn drop(&mut self) {
            match &self.prev {
                Some(value) => std::env::set_var("XDG_STATE_HOME", value),
                None => std::env::remove_var("XDG_STATE_HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// 验收：引擎停掉时，纯知识查询仍能完成（知识与身份在 OS 的账本里）
    #[test]
    fn known_query_is_answered_without_engine() {
        let guard = SPEND_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("aos-mind-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let will_dir = dir.join("will");
        std::fs::create_dir_all(&will_dir).expect("创建临时账本目录");

        let prev_state = std::env::var_os("XDG_STATE_HOME");
        let prev_will = std::env::var_os("AOS_WILL_DIR");
        std::env::set_var("XDG_STATE_HOME", &dir);
        std::env::set_var("AOS_WILL_DIR", &will_dir);

        // 先在账本里落一条意志（模拟合成器网关已提交）
        {
            let mut store = aos_ipc::will::WillStore::open(&will_dir).expect("打开账本");
            store
                .patch(
                    "theme.package",
                    "agent",
                    serde_json::json!("Tokyo Night"),
                    "user requested",
                )
                .expect("patch 成功");
        }

        // 不构造 Engine、不联网，直接走控制循环
        let route = {
            let knowledge = super::load_knowledge();
            super::controller::classify("当前主题是什么", &knowledge)
        };

        match &prev_state {
            Some(value) => std::env::set_var("XDG_STATE_HOME", value),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        match &prev_will {
            Some(value) => std::env::set_var("AOS_WILL_DIR", value),
            None => std::env::remove_var("AOS_WILL_DIR"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        drop(guard);

        match route {
            super::controller::Route::DirectAnswer { reply } => {
                assert!(reply.contains("Tokyo Night"), "应读回账本值: {reply}");
                assert!(reply.contains("generation 1"), "应含 generation: {reply}");
            }
            other => panic!("引擎缺席时应直达回答，实际 {other:?}"),
        }
    }

    /// 引擎完全缺席时，直达路由仍要把回复真正下发到 IPC（不经 Engine）
    #[test]
    fn direct_routes_deliver_reply_without_engine() {
        let guard = SPEND_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("aos-direct-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        let prev_state = std::env::var_os("XDG_STATE_HOME");
        std::env::set_var("XDG_STATE_HOME", &dir);

        let socket = aos_ipc::socket_path_in(&dir);
        let mut server = aos_ipc::IpcServer::bind(&socket).expect("绑定测试 socket");
        let client = aos_ipc::IpcClient::connect(&socket).expect("连接测试 socket");
        let mut ipc = Some(client);
        let mut copilot = Copilot::new();

        // 不构造 Engine：直达分支本就不应依赖它
        super::handle_direct(
            super::controller::Route::KnownAnswer {
                reply: "根据已沉淀的知识：备份配置=复制 ~/.config/aos".into(),
            },
            &mut ipc,
            &mut copilot,
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut requests = Vec::new();
        while std::time::Instant::now() < deadline && requests.is_empty() {
            requests = server.poll();
            if requests.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        match &prev_state {
            Some(value) => std::env::set_var("XDG_STATE_HOME", value),
            None => std::env::remove_var("XDG_STATE_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        drop(guard);

        assert!(
            requests.iter().any(|request| matches!(
                request,
                Request::AgentReply { text } if text.contains("备份配置")
            )),
            "直达回复未下发: {requests:?}"
        );
    }

    #[test]
    fn auto_reply_follows_policy() {
        assert_eq!(auto_reply("ask", "bash"), None);
        assert_eq!(auto_reply("ask", "read"), None);
        assert_eq!(auto_reply("deny", "read"), Some("reject"));
        assert_eq!(auto_reply("deny", "bash"), Some("reject"));
        assert_eq!(auto_reply("read-only", "grep"), Some("once"));
        assert_eq!(auto_reply("read-only", "bash"), None, "写类工具仍弹卡");
        assert_eq!(
            auto_reply("read-only", "webfetch"),
            None,
            "联网工具仍弹卡"
        );
    }

    #[test]
    fn read_only_whitelist_covers_lookup_tools() {
        for tool in ["read", "list", "glob", "grep", "Grep"] {
            assert!(is_read_only(tool), "{tool} 应自动允许");
        }
        for tool in [
            "bash",
            "write",
            "edit",
            "patch",
            "webfetch",
            "websearch",
            "",
        ] {
            assert!(!is_read_only(tool), "{tool} 应仍弹授权卡");
        }
    }

    #[test]
    fn bridge_restart_does_not_double_count_engine_cost() {
        let sandbox = SpendSandbox::new();
        let day = today();
        // 上次桥退出前落盘：当天已记 ¥1.20，引擎累计 $0.50
        sandbox.write(&format!(r#"{{"day":"{day}","yuan":1.2,"seen":0.5}}"#));

        let mut spend = Spend::load();
        assert!((spend.yuan - 1.2).abs() < 1e-9);
        assert!((spend.seen - 0.5).abs() < 1e-9, "桥重启后必须恢复 seen");

        // 桥重启、引擎未重启：累计仍是 $0.50，不应重复计费
        spend.sync(0.5);
        assert!((spend.yuan - 1.2).abs() < 1e-9, "同额 sync 不重复累加");

        // 引擎累计涨到 $0.70：只记 $0.20 增量
        spend.sync(0.7);
        let expected = 1.2 + 0.2 * USD_CNY;
        assert!((spend.yuan - expected).abs() < 1e-9, "只计增量");
        assert!((sandbox.read_seen() - 0.7).abs() < 1e-9, "seen 必须落盘");

        // 引擎重启累计归零：seen 重置但不扣费
        spend.sync(0.0);
        assert!((spend.seen - 0.0).abs() < 1e-9, "引擎归零后 seen 重置");
        assert!((spend.yuan - expected).abs() < 1e-9);
        // 归零后的新增量正常计费
        spend.sync(0.1);
        assert!((spend.yuan - (expected + 0.1 * USD_CNY)).abs() < 1e-9);
    }

    #[test]
    fn engine_reset_survives_bridge_restart() {
        let sandbox = SpendSandbox::new();
        let day = today();
        sandbox.write(&format!(r#"{{"day":"{day}","yuan":3.6,"seen":0.5}}"#));

        // 引擎重启累计归零：归零后的 seen 必须落盘
        let mut spend = Spend::load();
        spend.sync(0.0);
        assert_eq!(spend.seen, 0.0);
        assert!(
            (sandbox.read_seen() - 0.0).abs() < 1e-9,
            "归零必须落盘，否则桥重启后读到过期 seen 会漏记"
        );

        // 桥随后也重启：新进程读到归零后的 seen，新增量正常计费
        let mut spend = Spend::load();
        let before = spend.yuan;
        spend.sync(0.1);
        assert!(
            (spend.yuan - before - 0.1 * USD_CNY).abs() < 1e-9,
            "归零后 $0.10 增量应计 ¥0.72"
        );
    }

    #[test]
    fn spend_load_tolerates_legacy_and_invalid_seen() {
        let sandbox = SpendSandbox::new();
        let day = today();

        // 旧格式没有 seen：兼容回退 0.0
        sandbox.write(&format!(r#"{{"day":"{day}","yuan":0.8}}"#));
        let spend = Spend::load();
        assert!((spend.yuan - 0.8).abs() < 1e-9);
        assert_eq!(spend.seen, 0.0, "旧账本无 seen 时回退 0");

        // 异常 seen：回退 0.0
        for bad in ["\"oops\"", "-1.0", "null"] {
            sandbox.write(&format!(r#"{{"day":"{day}","yuan":0.8,"seen":{bad}}}"#));
            let spend = Spend::load();
            assert_eq!(spend.seen, 0.0, "异常 seen={bad} 回退 0");
        }

        // 非当天账本：yuan / seen 都不恢复
        sandbox.write(r#"{"day":"1970-01-01","yuan":9.9,"seen":9.9}"#);
        let spend = Spend::load();
        assert_eq!(spend.yuan, 0.0);
        assert_eq!(spend.seen, 0.0);
    }

    #[test]
    fn spend_save_dirty_tracks_seen() {
        let mut spend = Spend {
            day: "2026-01-01".into(),
            yuan: 1.0,
            seen: 0.5,
            written: Some(("2026-01-01".into(), 1.0, 0.5)),
        };
        assert!(!spend.dirty(), "未变化不落盘");
        spend.seen = 0.6;
        assert!(spend.dirty(), "seen 变化也要落盘");
        spend.written = Some((spend.day.clone(), spend.yuan, spend.seen));
        assert!(!spend.dirty());
        spend.yuan = 1.01;
        assert!(spend.dirty(), "yuan 变化仍要落盘");
    }

    #[test]
    fn budget_blocks_only_when_reached() {
        let mut spend = Spend {
            day: "2026-01-01".into(),
            yuan: 1.99,
            seen: 0.0,
            written: None,
        };
        assert!(!spend.blocked(2.0));
        spend.yuan = 2.0;
        assert!(spend.blocked(2.0), "到额后拒绝新任务");
        assert!(!spend.blocked(0.0), "0 表示不限");
    }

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

    /// 缺口 5：引擎（模型）掉线时，身份仍在场，知识仍可读可答。
    #[test]
    fn offline_reply_keeps_identity_and_knowledge() {
        let identity = aos_ipc::mind::AgentIdentity::default();
        let knowledge = aos_ipc::mind::KnowledgeStore::empty();
        let reply = super::offline_reply(&identity, &knowledge, "帮我写个排序算法");
        assert!(
            reply.contains(&identity.name),
            "离线回复应含身份名: {reply}"
        );
        assert!(
            reply.contains("引擎未运行"),
            "离线回复应说明引擎状态: {reply}"
        );
        assert!(
            reply.contains("离线"),
            "无知识可答时应说明离线局限: {reply}"
        );
    }

    #[test]
    fn system_prompt_carries_context_but_not_user_text() {
        let system = build_system_prompt(
            true,
            Some(&("aos-term".into(), "终端".into())),
            "你好",
            "[这台机器] theme=Nord\n[系统状态] 主机 aos-base\n",
        );
        assert!(system.contains("简体中文"), "system: {system}");
        assert!(system.contains("[这台机器] theme=Nord"));
        assert!(system.contains("[系统状态] 主机 aos-base"));
        assert!(system.contains("[AOS 上下文] 应用：aos-term 窗口：终端"));
        assert!(!system.contains("你好"), "用户原文不应进 system: {system}");
        // observe=false 时不带焦点窗口
        let hidden = build_system_prompt(false, Some(&("aos-term".into(), "终端".into())), "hi", "");
        assert!(!hidden.contains("[AOS 上下文]"), "hidden: {hidden}");
    }
}
