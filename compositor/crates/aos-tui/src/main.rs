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

const BANNER: &str = "\
╔════════════════════════════════════════════════════════╗
║  AOS  ·  开机即 Agent                                 ║
║  知识属于 OS，模型可换，状态不换                       ║
╚════════════════════════════════════════════════════════╝";

const HELP: &str = "\
命令：
  :help    显示本帮助
  :model   显示当前模型身份
  :quit    退出（systemd 会自动重新拉起）
其他任意文字都会作为提示词发给 Agent。";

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
        .map_err(|e| format!("发送 AgentPrompt 失败: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        for event in client.poll() {
            match event {
                Event::AgentReply { text } if !text.trim().is_empty() => return Ok(text),
                // Agent 状态变化也顺手显示，让用户看到"思考中/忙碌"等反馈
                Event::AgentStatus { state, detail } => {
                    if !detail.is_empty() {
                        println!("  · [{state}] {detail}");
                        let _ = io::stdout().flush();
                    }
                }
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("等待 AgentReply 超时（agent-chat 是否在跑？）".to_string())
}

fn socket_path() -> PathBuf {
    default_socket_path()
}

fn main() {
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
            eprintln!("AOS-TUI_FAIL 连接 IPC {} 超时（30s）", socket.display());
            eprintln!("请确认 aos-comp-headless 已启动（aos-agent-runtime.service）。");
            std::process::exit(1);
        }
    };

    if let Err(e) = client.send(&Request::Subscribe {
        name: "aos-tui".to_string(),
    }) {
        eprintln!("AOS-TUI_FAIL 订阅失败: {e}");
        std::process::exit(1);
    }
    thread::sleep(Duration::from_millis(200));
    let _ = client.poll(); // 清空订阅前的残留事件

    match query_model(&mut client, 3) {
        Some(id) => println!("模型身份：{}", id.label()),
        None => println!("模型身份：未上报（离线或 chat 未就绪，不影响知识/身份）"),
    }
    println!("输入 :help 查看命令。");
    println!();

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        print!("aos> ");
        let _ = io::stdout().flush();

        let line = match lines.next() {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                eprintln!("读取输入失败: {e}");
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
                println!("再见。");
                break;
            }
            ":help" | ":h" => {
                println!("{HELP}");
            }
            ":model" => {
                match query_model(&mut client, 3) {
                    Some(id) => println!("当前模型身份：{}", id.label()),
                    None => println!("模型身份未就绪。"),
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
