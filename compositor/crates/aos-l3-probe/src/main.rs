//! L3 四门静态探针（镜像内 / QEMU 串口判定用）。
//!
//! 用 `aos-ipc` 的 IpcClient 复现 host harness（l3-runtime-verify.sh）的四门逻辑：
//!   G-L3-1 知识直达：WillPatch nord→dracula 后问主题 → theme=dracula（generation 2）
//!   G-L3-2 换 endpoint 知识不变：重启 agent-chat 换 URL 后重问 → 答案不变（phase2，弱形式）
//!   G-L3-2 换模型身份知识不变：改 opencode-engine.json 换 provider/model 后重问 →
//!           身份 A→B 真变了、知识/身份不变（phase3，强形式）
//!   G-L3-3 关模型身份在场：离线问「报个到」→ offline_reply 含 atlas / AOS 系统 agent
//!   G-L3-4 一句话改系统可回滚：「回滚到第 1 代」→ generation 3，主题回 nord
//!
//! 本二进制是纯 Rust 静态件（crt-static），不依赖 Python / 图形库 / 宿主 glibc，
//! 随 aos-comp-headless + aos-agent-chat 一起进严格链 rootfs，在 QEMU 串口内判定。
//! 判定行以 `L3_GUEST_` 开头，便于串口脚本 grep。
//!
//! 用法：
//!   aos-l3-probe phase1   # 发两次 patch + 三个 prompt + 回滚，验 G-L3-1/3/4；记录模型身份 A
//!   aos-l3-probe phase2   # 换 endpoint 重启 chat 后重问，验 G-L3-2（弱形式）
//!   aos-l3-probe phase3   # 换 provider/model 配置重启 chat 后，验身份 A→B 变 + 知识/身份不变（强形式）

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use aos_ipc::{default_socket_path, Event, IpcClient, Request};

/// 模型身份快照：agent-chat 通过 `Event::AgentModel` 上报的 provider/model。
#[derive(Debug, Clone, PartialEq)]
struct ModelIdentity {
    provider: String,
    model: String,
}

impl ModelIdentity {
    fn label(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }
}

/// 查询当前模型身份：发 `AgentModelQuery`，等 headless 网关转发的 `AgentModel` 事件。
/// agent-chat 在连上 IPC 后也会主动上报一次，这里主动触发以保证拿到最新值。
fn query_model(client: &mut IpcClient, seconds: u64) -> ModelIdentity {
    client
        .send(&Request::AgentModelQuery)
        .unwrap_or_else(|e| die(format!("发送 AgentModelQuery 失败: {e}")));
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        for event in client.poll() {
            if let Event::AgentModel {
                provider, model, ..
            } = event
            {
                return ModelIdentity { provider, model };
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    die("未收到 AgentModel 事件（headless 网关是否转发 AgentModel？）");
}

/// 模型身份落点：`$XDG_STATE_HOME/aos/l3-model-identity.txt`。
/// 与知识投影同目录（跨 chat 重启保留），phase1 记 A、phase3 读 A 对比 B。
fn model_identity_path() -> PathBuf {
    state_dir().join("l3-model-identity.txt")
}

fn save_model_identity(id: &ModelIdentity) {
    let path = model_identity_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, id.label())
        .unwrap_or_else(|e| die(format!("写模型身份快照 {} 失败: {e}", path.display())));
}

fn load_model_identity() -> ModelIdentity {
    let path = model_identity_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| die(format!("读模型身份快照 {} 失败: {e}", path.display())));
    let label = text.trim();
    let (provider, model) = label
        .split_once('/')
        .unwrap_or_else(|| die(format!("模型身份快照格式错误: {label:?}")));
    ModelIdentity {
        provider: provider.to_string(),
        model: model.to_string(),
    }
}

fn die(msg: impl std::fmt::Display) -> ! {
    println!("L3_GUEST_FAIL: {msg}");
    std::process::exit(1);
}

/// 等待 AgentReply 出现，返回收到的文本。
/// `ignore`：把这些文本当噪声丢弃（如回滚晚到的"已生效"回执），不计入结果。
/// 收满 `max` 条有效回复即返回，避免把并发回执误当本轮答复。
fn ask(client: &mut IpcClient, prompt: &str, seconds: u64, ignore: &[&str]) -> Vec<String> {
    client
        .send(&Request::AgentPrompt {
            text: prompt.to_string(),
        })
        .unwrap_or_else(|e| die(format!("发送 AgentPrompt 失败: {e}")));
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut replies = Vec::new();
    while Instant::now() < deadline {
        for event in client.poll() {
            if let Event::AgentReply { text } = event {
                if ignore.iter().any(|pat| text.contains(pat)) {
                    continue;
                }
                replies.push(text);
                break;
            }
        }
        if !replies.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    replies
}

fn drain(client: &mut IpcClient) {
    let _ = client.poll();
}

fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/aos-l3/state"));
    base.join("aos")
}

fn phase1() {
    let socket = default_socket_path();
    let mut client = IpcClient::connect(&socket)
        .unwrap_or_else(|e| die(format!("连接 IPC {} 失败: {e}", socket.display())));
    client
        .send(&Request::Subscribe {
            name: "l3-guest-probe".to_string(),
        })
        .unwrap_or_else(|e| die(format!("订阅失败: {e}")));
    thread::sleep(Duration::from_millis(200));
    drain(&mut client);

    // 两次 WillPatch：nord → dracula（期望 generation 2）
    for (i, (new, why)) in [("nord", "L3 guest"), ("dracula", "L3 guest")]
        .iter()
        .enumerate()
    {
        client
            .send(&Request::WillPatch {
                request_id: (i + 1) as u64,
                actor: "user".to_string(),
                path: "theme.package".to_string(),
                new: serde_json::json!(new),
                reason: why.to_string(),
            })
            .unwrap_or_else(|e| die(format!("WillPatch 失败: {e}")));
        thread::sleep(Duration::from_millis(300));
    }
    drain(&mut client);

    // G-L3-3 关模型身份在场
    let p1 = ask(&mut client, "你好，报个到", 6, &[]);
    if !p1.iter().any(|t| t.contains("atlas") && t.contains("AOS 系统 agent")) {
        die(format!("G-L3-3 offline_reply 缺身份: {p1:?}"));
    }
    println!("L3_GUEST_OK: G-L3-3 关模型身份在场（atlas / AOS 系统 agent）");

    // G-L3-1 知识直达
    let p2 = ask(&mut client, "当前主题是什么", 6, &[]);
    if !p2
        .iter()
        .any(|t| t.contains("theme=dracula") && t.contains("generation 2"))
    {
        die(format!("G-L3-1 知识直达未命中 dracula gen2: {p2:?}"));
    }
    println!("L3_GUEST_OK: G-L3-1 知识直达（theme=dracula generation 2）");

    // G-L3-4 一句话改系统可回滚
    let p3 = ask(&mut client, "回滚到第 1 代", 6, &[]);
    if !p3.iter().any(|t| t.contains("已回滚到 generation 1")) {
        die(format!("G-L3-4 回滚回执缺失: {p3:?}"));
    }
    // 等回滚事务真正落盘（"已生效 generation N"），再问下一句，避免与 chat
    // 尚在处理中的回滚回执交错；host harness 用固定 sleep，这里显式等待事件。
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        drain(&mut client);
        thread::sleep(Duration::from_millis(100));
    }
    drain(&mut client);
    let p4 = ask(&mut client, "当前主题是什么", 6, &["已生效"]);
    if !p4
        .iter()
        .any(|t| t.contains("theme=nord") && t.contains("generation 3"))
    {
        die(format!("G-L3-4 回滚后主题未到 nord gen3: {p4:?}"));
    }
    println!("L3_GUEST_OK: G-L3-4 一句话改系统可回滚（generation 3 theme=nord）");

    // mind 投影断言
    let mind = state_dir().join("mind/current.json");
    let text = std::fs::read_to_string(&mind)
        .unwrap_or_else(|e| die(format!("读 mind 投影 {} 失败: {e}", mind.display())));
    if !(text.contains("\"theme\": \"nord\"")
        && text.contains("\"generation\": 3")
        && text.contains("\"name\": \"atlas\""))
    {
        die(format!("mind 投影不符: {text}"));
    }
    println!("L3_GUEST_OK: mind 投影 theme=nord generation=3 identity=atlas");

    // 记录当前模型身份 A，供 phase3 换配置后对比（证明"模型真的换了"）。
    let model_a = query_model(&mut client, 6);
    save_model_identity(&model_a);
    println!("L3_GUEST_OK: 模型身份 A 已记录 {}", model_a.label());
}

fn phase2() {
    let socket = default_socket_path();
    let mut client = IpcClient::connect(&socket)
        .unwrap_or_else(|e| die(format!("连接 IPC 失败: {e}")));
    client
        .send(&Request::Subscribe {
            name: "l3-guest-probe-2".to_string(),
        })
        .unwrap_or_else(|e| die(format!("订阅失败: {e}")));
    thread::sleep(Duration::from_millis(200));
    drain(&mut client);

    // G-L3-2 换 endpoint 后知识不变（同 state 目录）
    let p = ask(&mut client, "当前主题是什么", 6, &[]);
    if !p
        .iter()
        .any(|t| t.contains("theme=nord") && t.contains("generation 3"))
    {
        die(format!("G-L3-2 换 endpoint 后知识变化: {p:?}"));
    }
    println!("L3_GUEST_OK: G-L3-2 换 endpoint 知识不变（theme=nord generation 3）");
}

/// G-L3-2 强形式：换 provider/model 配置后，验证
///   1) 模型身份 A→B 确实变了（不再是同一个模型）；
///   2) 知识不变（theme=nord generation 3）；
///   3) 身份不变（atlas / AOS 系统 agent）。
/// 这样才真正证明"知识属于 OS、跨模型持久"，而非仅"跨进程重启不变"。
fn phase3() {
    let socket = default_socket_path();
    let mut client = IpcClient::connect(&socket)
        .unwrap_or_else(|e| die(format!("连接 IPC 失败: {e}")));
    client
        .send(&Request::Subscribe {
            name: "l3-guest-probe-3".to_string(),
        })
        .unwrap_or_else(|e| die(format!("订阅失败: {e}")));
    thread::sleep(Duration::from_millis(200));
    drain(&mut client);

    // 1) 模型身份确实切换了
    let model_a = load_model_identity();
    let model_b = query_model(&mut client, 6);
    if model_a == model_b {
        die(format!(
            "G-L3-2 强形式失败：换配置后模型身份未变（仍为 {}）",
            model_b.label()
        ));
    }
    println!(
        "L3_GUEST_OK: G-L3-2a 模型身份切换 {} → {}",
        model_a.label(),
        model_b.label()
    );

    // 2) 知识不变（同 state 目录，换模型身份后主题/代次保持一致）
    let p = ask(&mut client, "当前主题是什么", 6, &[]);
    if !p
        .iter()
        .any(|t| t.contains("theme=nord") && t.contains("generation 3"))
    {
        die(format!("G-L3-2 换模型身份后知识变化: {p:?}"));
    }
    println!("L3_GUEST_OK: G-L3-2b 换模型身份知识不变（theme=nord generation 3）");

    // 3) 身份不变（关模型/换模型都不影响"我是谁"）
    let who = ask(&mut client, "你好，报个到", 6, &[]);
    if !who
        .iter()
        .any(|t| t.contains("atlas") && t.contains("AOS 系统 agent"))
    {
        die(format!("G-L3-2 换模型身份后身份变化: {who:?}"));
    }
    println!("L3_GUEST_OK: G-L3-2c 换模型身份身份在场（atlas / AOS 系统 agent）");
}

fn main() {
    let phase = std::env::args().nth(1).unwrap_or_default();
    match phase.as_str() {
        "phase1" => phase1(),
        "phase2" => phase2(),
        "phase3" => phase3(),
        other => die(format!("未知阶段 {other:?}，应为 phase1 / phase2 / phase3")),
    }
    println!("L3_GUEST_PHASE_DONE: {phase}");
}
