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

use std::fs;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::Command;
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
  :notify  show new notifications (proactive goals / aos-goald)
  :mind    show learned experiences and skill drafts (aos-distill / G4)
  :approve <name>  human-confirm a skill draft (APPROVED -> active)
  :caps    show capabilities and active leases (aos-caps)
  :grant <rule> <cap>  grant a capability lease to a goal rule
  :release <rule>  release all capability leases of a goal rule
  :read <http://url>  fetch an http page and print its text (aos-net read)
  :read <https://url> fetch an https page (TLS always verified; CA /etc/ssl/certs/ca-certificates.crt)
  :ask <query>  ask (NL -> search URL) and read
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
        ("磁盘剩余低于 200MB，请清理", "disk free below 200MB - clean up"),
        ("aos-goald 真机自检：主动感知触发", "aos-goald self-check fired"),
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

/// 主动目标守护状态目录（与 aos-goald service 的 `--state-dir` 一致；可覆盖）
fn goald_state_dir() -> PathBuf {
    std::env::var_os("AOS_GOALD_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/aos/goal"))
}

/// notify.jsonl 的已读游标（按字节偏移，只追加不改写）
fn notify_paths() -> (PathBuf, PathBuf) {
    let dir = goald_state_dir();
    (dir.join("notify.jsonl"), dir.join(".tui-notify-seen"))
}

/// 从一行扁平 JSON 取字符串字段（支持 \" \\ \n \r \t 转义）
fn json_field_str(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = line.find(&pat)? + pat.len();
    let bytes = line.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            out.push(match bytes[i] {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                other => other,
            });
            i += 1;
        } else if b == b'"' {
            return Some(String::from_utf8_lossy(&out).into_owned());
        } else {
            out.push(b);
            i += 1;
        }
    }
    None
}

/// 从一行扁平 JSON 取整数字段
fn json_field_ll(line: &str, key: &str) -> Option<i64> {
    let pat = format!("\"{key}\":");
    let start = line.find(&pat)? + pat.len();
    let rest = line[start..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

/// 显示并消费 aos-goald 尚未读过的通知（跨重启 / 跨会话的主动触发结果）。
/// 返回本次显示的条数；只消费完整行（半行留给下一轮），游标写回 `.tui-notify-seen`。
fn show_new_notifications() -> usize {
    let (notify, cursor_path) = notify_paths();
    let mut offset: u64 = fs::read_to_string(&cursor_path)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let mut file = match fs::File::open(&notify) {
        Ok(f) => f,
        Err(_) => return 0,
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if offset > len {
        offset = 0; /* 账本被轮转/重建：从头读 */
    }
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return 0;
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return 0;
    }
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        return 0; /* 还没有完整行 */
    };
    let complete = &buf[..=last_nl];
    let text = String::from_utf8_lossy(complete);
    let mut shown = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let id = json_field_str(line, "id").unwrap_or_else(|| "?".to_string());
        let sensor = json_field_str(line, "sensor").unwrap_or_default();
        let op = json_field_str(line, "op").unwrap_or_default();
        let action = json_field_str(line, "action").unwrap_or_default();
        let message = json_field_str(line, "message").unwrap_or_default();
        let value = json_field_ll(line, "value");
        let threshold = json_field_ll(line, "threshold");
        let ts = json_field_ll(line, "ts").unwrap_or(0);
        let mut detail = String::new();
        if !sensor.is_empty() {
            detail.push_str(&format!(" {sensor}"));
            if let Some(v) = value {
                detail.push_str(&format!("={v}"));
            }
            if !op.is_empty() {
                detail.push_str(&op);
            }
            if let Some(t) = threshold {
                detail.push_str(&format!("{t}"));
            }
        }
        if !action.is_empty() {
            detail.push_str(&format!(" action={action}"));
        }
        println!(
            "[NOTIFY] id={id}{detail} t={ts} msg={}",
            ascii_reply(&message)
        );
        shown += 1;
    }
    let new_offset = offset + complete.len() as u64;
    let _ = fs::write(&cursor_path, format!("{new_offset}\n"));
    let _ = io::stdout().flush();
    shown
}

/// 知识归纳命令输出：全部为 ASCII 键值行（aos-distill；framebuffer console 可直接显示）。
/// 状态目录与二进制可用 AOS_STATE_DIR / AOS_DISTILL_BIN 覆盖（测试用）。
fn distill_cmd(args: &[&str]) -> String {
    let bin = std::env::var("AOS_DISTILL_BIN")
        .unwrap_or_else(|_| "/usr/bin/aos-distill".to_string());
    let state = std::env::var("AOS_STATE_DIR")
        .unwrap_or_else(|_| "/var/lib/aos".to_string());
    match Command::new(&bin)
        .arg("--state-dir")
        .arg(&state)
        .args(args)
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            let err = String::from_utf8_lossy(&out.stderr);
            if !err.trim().is_empty() {
                text.push_str(err.trim_end());
                text.push('\n');
            }
            if !out.status.success() && text.trim().is_empty() {
                text = format!("aos-distill failed: exit={:?}\n", out.status.code());
            }
            text
        }
        Err(e) => format!("aos-distill unavailable: {e}\n"),
    }
}

/// 能力/授权命令输出（aos-caps；全部为 ASCII 键值行，framebuffer console 可直接显示）。
/// 状态目录与二进制可用 AOS_GOALD_STATE_DIR / AOS_CAPS_BIN 覆盖（与 agent-chat 的 goal 目录一致）。
fn caps_cmd(args: &[&str]) -> String {
    let bin = std::env::var("AOS_CAPS_BIN")
        .unwrap_or_else(|_| "/usr/bin/aos-caps".to_string());
    let state = std::env::var("AOS_GOALD_STATE_DIR")
        .unwrap_or_else(|_| "/var/lib/aos/goal".to_string());
    match Command::new(&bin)
        .arg("--state-dir")
        .arg(&state)
        .args(args)
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            let err = String::from_utf8_lossy(&out.stderr);
            if !err.trim().is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(err.trim_end());
                text.push('\n');
            }
            if !out.status.success() && text.trim().is_empty() {
                text = format!("aos-caps failed: exit={:?}\n", out.status.code());
            }
            text
        }
        Err(e) => format!("aos-caps unavailable: {e}\n"),
    }
}

fn socket_path() -> PathBuf {
    default_socket_path()
}

/// 取数方式：`:read` 走 `--url <url>`；包 H15 `:ask` 走 `--query <text>`（aos-net 内做 NL → 搜索 URL 解析）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetMode<'a> {
    Url(&'a str),
    Query(&'a str),
}

impl NetMode<'_> {
    fn flag(&self) -> &'static str {
        match self {
            NetMode::Url(_) => "--url",
            NetMode::Query(_) => "--query",
        }
    }

    fn value(&self) -> &str {
        match self {
            NetMode::Url(v) | NetMode::Query(v) => v,
        }
    }
}

/// 包 H1 `:read <url>` / 包 H15 `:ask <query>`：同步调用
/// `aos-net read <--url|--query> <v> --actor tui --rule web`。
/// 成功返回 `(stdout 原文, None)`；失败返回 `(空, Some(stderr 首行))`。
/// 二进制/状态目录可用 AOS_NET_BIN / AOS_GOALD_STATE_DIR 覆盖（与 :caps 同口径）。
fn net_read_cmd(mode: NetMode<'_>) -> (String, Option<String>) {
    let bin = std::env::var("AOS_NET_BIN").unwrap_or_else(|_| "/usr/bin/aos-net".to_string());
    let state = std::env::var("AOS_GOALD_STATE_DIR")
        .unwrap_or_else(|_| "/var/lib/aos/goal".to_string());
    let out = Command::new(&bin)
        .arg("--state-dir")
        .arg(&state)
        .arg("read")
        .arg(mode.flag())
        .arg(mode.value())
        .arg("--actor")
        .arg("tui")
        .arg("--rule")
        .arg("web")
        .output();
    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
            if o.status.success() {
                (stdout, None)
            } else {
                let err = String::from_utf8_lossy(&o.stderr);
                let first = err
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("aos-net read failed")
                    .to_string();
                (String::new(), Some(first))
            }
        }
        Err(_) => (String::new(), Some(format!("aos-net unavailable: {bin} not found"))),
    }
}

fn read_cmd(url: &str) -> (String, Option<String>) {
    net_read_cmd(NetMode::Url(url))
}

/// 包 H15 `:ask <query>`：`aos-net read --query <query> --actor tui --rule web`
fn ask_cmd(query: &str) -> (String, Option<String>) {
    net_read_cmd(NetMode::Query(query))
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
    let startup_notifications = show_new_notifications();
    if startup_notifications > 0 {
        println!();
    } else {
        println!();
    }

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        let _ = show_new_notifications();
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
            ":notify" | ":n" => {
                if show_new_notifications() == 0 {
                    println!("No new notifications.");
                }
            }
            ":mind" | ":m" => {
                let out = distill_cmd(&[]);
                print!("{out}");
            }
            ":approve" => {
                println!("Usage: :approve <skill-name>");
            }
            _ if text.starts_with(":approve ") => {
                let name = text.trim_start_matches(":approve ").trim();
                let out = distill_cmd(&["--approve", name]);
                print!("{out}");
            }
            ":caps" | ":c" => {
                print!("{}", caps_cmd(&["status"]));
            }
            ":release" => {
                println!("Usage: :release <rule>");
            }
            _ if text.starts_with(":release ") => {
                let rule = text.trim_start_matches(":release ").trim();
                if rule.is_empty() {
                    println!("Usage: :release <rule>");
                } else {
                    print!("{}", caps_cmd(&["release", "--for-rule", rule]));
                }
            }
            ":grant" => {
                println!("Usage: :grant <rule> <cap>");
            }
            _ if text.starts_with(":grant ") => {
                let rest: Vec<&str> = text.trim_start_matches(":grant ").split_whitespace().collect();
                if rest.len() < 2 {
                    println!("Usage: :grant <rule> <cap>");
                } else {
                    print!(
                        "{}",
                        caps_cmd(&[
                            "grant",
                            "--for-rule",
                            rest[0],
                            "--cap",
                            rest[1],
                            "--actor",
                            "agent",
                            "--reason",
                            "tui-grant",
                        ])
                    );
                }
            }
            ":read" => {
                println!("Usage: :read <http://url | https://url>");
            }
            _ if text.starts_with(":read ") => {
                let url = text.trim_start_matches(":read ").trim();
                if url.is_empty() {
                    println!("Usage: :read <http://url | https://url>");
                } else {
                    let (out, err) = read_cmd(url);
                    if let Some(e) = err {
                        println!("{e}");
                    } else {
                        print!("{out}");
                        if !out.is_empty() && !out.ends_with('\n') {
                            println!();
                        }
                    }
                    let _ = io::stdout().flush();
                }
            }
            ":ask" => {
                println!("Usage: :ask <query>");
            }
            _ if text.starts_with(":ask ") => {
                let query = text.trim_start_matches(":ask ").trim();
                if query.is_empty() {
                    println!("Usage: :ask <query>");
                } else {
                    let (out, err) = ask_cmd(query);
                    if let Some(e) = err {
                        println!("{e}");
                    } else {
                        print!("{out}");
                        if !out.is_empty() && !out.ends_with('\n') {
                            println!();
                        }
                    }
                    let _ = io::stdout().flush();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `AOS_NET_BIN` 是进程级环境变量：多个用例读写它，串行化防并行互相污染
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn fake_net(dir: &std::path::Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("fake-aos-net");
        std::fs::write(&p, body).unwrap();
        let mut perm = std::fs::metadata(&p).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&p, perm).unwrap();
        p
    }

    #[test]
    fn read_cmd_prints_stdout_and_reports_first_stderr_line() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("aos-tui-read-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 成功：stdout 原样返回；参数含 read --url <url> --actor tui --rule web
        let ok_bin = fake_net(
            &dir,
            "#!/bin/sh\nprintf 'ARGV: %s\\n' \"$*\"\nprintf 'TITLE\\n\\nbody 中文\\n'\n",
        );
        std::env::set_var("AOS_NET_BIN", &ok_bin);
        let (out, err) = read_cmd("http://127.0.0.1:9/x.html");
        assert!(err.is_none(), "err={err:?}");
        assert!(out.contains("read --url http://127.0.0.1:9/x.html"), "{out}");
        assert!(out.contains("--actor tui --rule web"), "argv 应传 --actor tui --rule web: {out}");
        assert!(out.contains("TITLE\n\nbody 中文"), "{out}");

        // 失败：返回 stderr 首行，不返回 stdout
        let bad_bin = fake_net(
            &dir,
            "#!/bin/sh\necho 'NET_DENY reason=no-lease cap=web.read rule=web actor=tui' >&2\necho second >&2\nexit 3\n",
        );
        std::env::set_var("AOS_NET_BIN", &bad_bin);
        let (out, err) = read_cmd("http://127.0.0.1:9/x.html");
        assert!(out.is_empty());
        assert_eq!(
            err.as_deref(),
            Some("NET_DENY reason=no-lease cap=web.read rule=web actor=tui")
        );

        // 二进制不存在：给出 unavailable
        std::env::set_var("AOS_NET_BIN", dir.join("no-such-bin"));
        let (out, err) = read_cmd("http://127.0.0.1:9/x.html");
        assert!(out.is_empty());
        assert!(err.as_deref().unwrap_or("").contains("aos-net unavailable"));

        let _ = std::env::remove_var("AOS_NET_BIN");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_cmd_passes_https_url_verbatim_and_help_mentions_https() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("aos-tui-https-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 包 H2：:read https://… 原样透传给 aos-net（TLS 校验/CA 由 aos-net 负责；TUI 不加 --insecure、不改 URL）
        let ok_bin = fake_net(
            &dir,
            "#!/bin/sh\nprintf 'ARGV: %s\\n' \"$*\"\nprintf 'TITLE\\n\\nhttps body\\n'\n",
        );
        std::env::set_var("AOS_NET_BIN", &ok_bin);
        let (out, err) = read_cmd("https://127.0.0.1:443/x.html");
        assert!(err.is_none(), "err={err:?}");
        assert!(out.contains("read --url https://127.0.0.1:443/x.html"), "{out}");
        assert!(out.contains("--actor tui --rule web"), "{out}");
        assert!(!out.contains("--insecure"), "不得传 --insecure: {out}");
        assert!(out.contains("https body"), "{out}");

        // 失败：原样回报 stderr 首行（slug/detail/scheme 由 aos-net 给出，TUI 不改写）
        let bad_bin = fake_net(
            &dir,
            "#!/bin/sh\necho 'NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 status=0 bytes=0 ms=3 scheme=https' >&2\necho second >&2\nexit 4\n",
        );
        std::env::set_var("AOS_NET_BIN", &bad_bin);
        let (out, err) = read_cmd("https://127.0.0.1:443/x.html");
        assert!(out.is_empty());
        assert_eq!(
            err.as_deref(),
            Some("NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 status=0 bytes=0 ms=3 scheme=https")
        );

        // 命令解析：:read https://… 归入 Url 模式并保留 https:// 前缀
        assert_eq!(NetMode::Url("https://a.test/p").flag(), "--url");
        assert_eq!(NetMode::Url("https://a.test/p").value(), "https://a.test/p");

        // HELP 提到 https（旧行仍在）
        assert!(HELP.contains(":read <https://url>"), "{HELP}");
        assert!(HELP.contains(":read <http://url>"), "{HELP}");

        let _ = std::env::remove_var("AOS_NET_BIN");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_mentions_read_command() {
        assert!(HELP.contains(":read <http://url>"));
    }

    #[test]
    fn help_mentions_ask_command() {
        assert!(HELP.contains(":ask <query>  ask (NL -> search URL) and read"), "{HELP}");
        assert!(HELP.contains(":read <http://url>"), "旧行不应丢: {HELP}");
    }

    #[test]
    fn ask_cmd_passes_query_with_actor_tui_and_rule_web() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("aos-tui-ask-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 成功：stdout 原样返回；argv 为 read --query <q> --actor tui --rule web（不带 --url）
        let ok_bin = fake_net(
            &dir,
            "#!/bin/sh\nprintf 'ARGV: %s\\n' \"$*\"\nprintf 'TITLE\\n\\nbody 夜航星图\\n'\n",
        );
        std::env::set_var("AOS_NET_BIN", &ok_bin);
        let (out, err) = ask_cmd("查一下 夜航星图");
        assert!(err.is_none(), "err={err:?}");
        assert!(out.contains(" read --query 查一下 夜航星图 --actor tui --rule web"), "argv 应传 --query 且 --actor tui --rule web: {out}");
        assert!(!out.contains("--url"), "ask 不应传 --url: {out}");
        assert!(out.contains("TITLE\n\nbody 夜航星图"), "{out}");

        // 失败：返回 stderr 首行（如无搜索模板），不返回 stdout
        let bad_bin = fake_net(
            &dir,
            "#!/bin/sh\necho 'NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=0' >&2\necho second >&2\nexit 4\n",
        );
        std::env::set_var("AOS_NET_BIN", &bad_bin);
        let (out, err) = ask_cmd("atlas");
        assert!(out.is_empty());
        assert_eq!(
            err.as_deref(),
            Some("NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=0")
        );

        // 二进制不存在：给出 unavailable
        std::env::set_var("AOS_NET_BIN", dir.join("no-such-bin"));
        let (out, err) = ask_cmd("atlas");
        assert!(out.is_empty());
        assert!(err.as_deref().unwrap_or("").contains("aos-net unavailable"));

        let _ = std::env::remove_var("AOS_NET_BIN");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn net_mode_flag_and_value() {
        assert_eq!(NetMode::Url("http://x/").flag(), "--url");
        assert_eq!(NetMode::Query("q").flag(), "--query");
        assert_eq!(NetMode::Query("查一下 x").value(), "查一下 x");
        assert_eq!(NetMode::Url("http://x/").value(), "http://x/");
    }
}
