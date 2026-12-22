//! AOS 纯文本交互前端（`aos-tui`）
//!
//! 绑定 framebuffer console 的 tty1（由 systemd unit 以 `StandardInput=tty`
//! 方式拉起），提供"开机即 Agent"的 txt 交互界面：
//!   * 读键盘一行 → 经 IPC 发 `AgentPrompt` → 等 `AgentReply` → 打印到屏幕；
//!   * 支持 `:help` / `:model` / `:quit` 本地命令；
//!   * 身份、知识、账本全部走 aos-ipc，与显示后端解耦（模型可换、状态不换）。
//!
//! 这是纯 Rust 静态件（crt-static），与 aos-comp-headless / aos-agent-chat /
//! aos-l3-probe 同一套静态工具链，随它们一起进严格链 rootfs，不依赖 Python、
//! 图形库、宿主 glibc。协议只有 aos-ipc（NDJSON over Unix socket），不引入新依赖。
//!
//! 用法：
//!   XDG_RUNTIME_DIR=/run/aos /usr/bin/aos-tui        # 正常运行（systemd 拉起）
//!   echo "报个到" | XDG_RUNTIME_DIR=/run/aos aos-tui  # 非交互管道（QEMU 验证用）

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use aos_ipc::{default_socket_path, Event, IpcClient, Request};

// 纯 ASCII UI：真机 framebuffer console 用固定 PSF 点阵字体（PSF2 最多 256
// 字形），无 CJK 字形，任何非 ASCII 字符都会显示成方块。UI 文案一律 ASCII。
// Agent 回执是数据层，保留原文（真实后端可能返回任意语言），显示层限制见 README。
const BANNER: &str = "\
+------------------------------------------------------------+
|  AOS  ::  Boot-to-Agent                                    |
|  Knowledge belongs to the OS.  Model swaps, state persists.|
+------------------------------------------------------------+";

const HELP: &str = "\
Commands:
  :help    show this help
  :model   show current model identity
  :quit    exit (systemd will restart me)
Any other text is sent to the Agent as a prompt.";


/// 当前模型身份快照（agent-chat 经 `AgentModel` 事件上报）。
#[derive(Debug, Clone)]
struct ModelIdentity {
    provider: String,
    model: String,
    state: String,
}

impl ModelIdentity {
    fn label(&self) -> String {
        format!("{}/{} [{}]", self.provider, self.model, self.state)
    }
}

/// 查询当前模型身份：发 `AgentModelQuery`，等 headless 网关转发的 `AgentModel`。
fn query_model(client: &mut IpcClient, seconds: u64) -> Option<ModelIdentity> {
    if client.send(&Request::AgentModelQuery).is_err() {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        for event in client.poll() {
            if let Event::AgentModel {
                provider,
                model,
                state,
                ..
            } = event
            {
                return Some(ModelIdentity {
                    provider,
                    model,
                    state,
                });
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    None
}

/// 发一条提示词并等待 `AgentReply`。返回收到的文本（可能多条，取第一条有效）。
fn ask(client: &mut IpcClient, prompt: &str, seconds: u64) -> Result<String, String> {
    client
        .send(&Request::AgentPrompt {
            text: prompt.to_string(),
        })
        .map_err(|e| format!("send AgentPrompt failed: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        for event in client.poll() {
            match event {
                Event::AgentReply { text } if !text.trim().is_empty() => {
                    return Ok(ascii_reply(&text));
                }
                // Agent 状态变化也顺手显示，让用户看到"思考中/忙碌"等反馈
                Event::AgentStatus { state, detail } => {
                    if !detail.is_empty() {
                        println!("  [{}] {}", ascii_reply(&state), ascii_reply(&detail));
                        let _ = io::stdout().flush();
                    }
                }
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("waiting for AgentReply timed out (is agent-chat running?)".to_string())
}

/// fbcon 无 CJK 字形：把 Agent 回执转成 ASCII 显示。
/// 只做显示层转写，不改数据（账本/知识层仍存原文）。
/// 已知离线回执短语按语义映射；其余非 ASCII 字符（含 CJK 汉字）折叠为 `.`，
/// 连续多个折叠为一个，避免满屏方块。
fn ascii_reply(text: &str) -> String {
    // agent-chat 离线回执的固定文案（离线 mock 后端下会原样出现）
    const RULES: &[(&str, &str)] = &[
        ("我是「", "I am "),
        ("」（", " ("),
        ("），引擎未运行，请检查 aos-opencode 服务。", "): engine not running, check aos-opencode service."),
        ("（离线状态下无法推理新问题；配置与知识仍可查询。）", "(offline: no inference; config and knowledge still queryable.)"),
        ("引擎未运行", "engine not running"),
        ("离线", "offline"),
    ];
    let mut out = text.to_string();
    for (from, to) in RULES {
        out = out.replace(from, to);
    }
    // 兜底：把任何剩余非 ASCII 字符折叠为单个 '.'（CJK 每字一个点，读起来是占位符而非方块）
    let mut folded = String::with_capacity(out.len());
    let mut last_was_dot = false;
    for ch in out.chars() {
        if ch.is_ascii() {
            folded.push(ch);
            last_was_dot = false;
        } else if !last_was_dot {
            folded.push('.');
            last_was_dot = true;
        }
    }
    folded
}

fn socket_path() -> PathBuf {
    default_socket_path()
}

fn main() {
    // 清屏 + 光标归位：把开机阶段的 systemd/内核日志从 framebuffer 冲掉，
    // 让交互界面独占屏幕（ANSI ESC 序列，fbcon 支持）。
    print!("\x1b[2J\x1b[H");
    let _ = io::stdout().flush();

    println!("{BANNER}");
    println!();

    let socket = socket_path();
    // agent-runtime（headless 网关）可能比本服务晚起，重试最多 30s
    let mut client = None;
    for _ in 0..120 {
        match IpcClient::connect(&socket) {
            Ok(c) => {
                client = Some(c);
                break;
            }
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    }
    let mut client = match client {
        Some(c) => c,
        None => {
            eprintln!("AOS-TUI_FAIL connect IPC {} timeout (30s)", socket.display());
            eprintln!("Check aos-comp-headless is up (aos-agent-runtime.service).");
            std::process::exit(1);
        }
    };

    if let Err(e) = client.send(&Request::Subscribe {
        name: "aos-tui".to_string(),
    }) {
        eprintln!("AOS-TUI_FAIL subscribe failed: {e}");
        std::process::exit(1);
    }
    thread::sleep(Duration::from_millis(200));
    let _ = client.poll(); // 清空订阅前的残留事件

    match query_model(&mut client, 3) {
        Some(id) => println!("Model: {}", id.label()),
        None => println!("Model: not reported (offline/chat not ready; knowledge+identity intact)"),
    }
    println!("Type :help for commands.");
    println!();

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        print!("aos> ");
        let _ = io::stdout().flush();

        let line = match lines.next() {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                eprintln!("read input failed: {e}");
                break;
            }
            None => break, // EOF（非交互管道场景正常退出）
        };
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        match text {
            ":quit" | ":q" | "exit" => {
                println!("Bye.");
                break;
            }
            ":help" | ":h" => {
                println!("{HELP}");
            }
            ":model" => {
                match query_model(&mut client, 3) {
                    Some(id) => println!("Model: {}", id.label()),
                    None => println!("Model: not ready."),
                }
            }
            _ => match ask(&mut client, text, 30) {
                Ok(reply) => {
                    println!("{reply}");
                }
                Err(e) => {
                    eprintln!("AOS-TUI_WARN {e}");
                }
            },
        }
    }
}
