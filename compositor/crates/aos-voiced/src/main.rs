//! AOS 语音守护
//!
//! 常驻订阅 IPC 事件，副驾回复完成（`AgentReply`）时调用本地语音引擎朗读。
//! 副驾坞默认不打开，朗读因此放在独立进程里，和界面是否可见无关。
//! 开关状态与副驾坞共用 `~/.config/aos/voice`。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use aos_ipc::{Event, IpcClient, Request};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // 等合成器与语音引擎就绪
    std::thread::sleep(Duration::from_millis(900));
    tracing::info!("AOS 语音守护启动");

    let mut ipc: Option<IpcClient> = None;
    let mut child: Option<Child> = None;

    loop {
        let disconnected = ipc.as_ref().map(IpcClient::is_closed).unwrap_or(true);
        if disconnected {
            ipc = None;
            if let Ok(mut client) = IpcClient::connect(aos_ipc::default_socket_path()) {
                if client
                    .send(&Request::Subscribe {
                        name: "aos-voiced".to_string(),
                    })
                    .is_ok()
                {
                    tracing::info!("已订阅副驾事件");
                    ipc = Some(client);
                }
            }
        }

        if let Some(client) = ipc.as_mut() {
            for event in client.poll() {
                match event {
                    Event::AgentReply { text } => {
                        if voice_on() {
                            speak(&mut child, &text);
                        }
                    }
                    // 快捷键唤起的一次语音输入：录音 → 识别 → 直接提问
                    Event::VoiceListen { seconds } => {
                        tracing::info!(seconds, "开始聆听");
                        toast("正在聆听", "说完就发，不用按回车");
                        let text = listen(&mut child, seconds);
                        if text.is_empty() {
                            toast("没有听清", "再说一次试试");
                        } else {
                            tracing::info!(%text, "语音提问");
                            toast("已发送", &text);
                            let _ = client.send(&Request::AgentPrompt { text });
                        }
                    }
                    _ => {}
                }
            }
        }

        // 朗读结束就回收子进程，避免僵尸
        if let Some(process) = child.as_mut() {
            if matches!(process.try_wait(), Ok(Some(_))) {
                child = None;
            }
        }

        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 弹一条系统通知，作为"在听 / 没听清 / 已发送"的即时反馈
fn toast(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "AOS", "-t", "2200", title, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// 录一段并识别成文字；失败或静音返回空串
///
/// 识别是阻塞调用（约等于录音时长 + 几百毫秒），这里同步等待，
/// 期间不处理其它事件：一次只允许一段语音输入。
fn listen(child: &mut Option<Child>, seconds: u32) -> String {
    if let Some(mut previous) = child.take() {
        let _ = previous.kill();
    }
    let output = Command::new("/usr/libexec/aos/aos-voice")
        .arg("listen")
        .arg(seconds.clamp(1, 30).to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout)
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string(),
        Err(error) => {
            tracing::warn!(%error, "启动语音识别失败");
            String::new()
        }
    }
}

/// 朗读一段回复：打断上一段，再把纯文本交给本地语音引擎
fn speak(child: &mut Option<Child>, text: &str) {
    let spoken = speakable(text);
    if spoken.is_empty() {
        return;
    }
    if let Some(mut previous) = child.take() {
        let _ = previous.kill();
    }
    let mut process = match Command::new("/usr/libexec/aos/aos-voice")
        .arg("speak")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(process) => process,
        Err(error) => {
            tracing::warn!(%error, "启动语音合成失败");
            return;
        }
    };
    // 写入后立刻关闭 stdin：语音进程以 EOF 判断文本结束
    if let Some(mut stdin) = process.stdin.take() {
        let _ = stdin.write_all(spoken.as_bytes());
    }
    *child = Some(process);
}


/// `[文字](链接)` → `文字`
fn strip_links(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let Some(mid) = rest[start..].find("](") else {
            out.push_str(&rest[start..]);
            return out;
        };
        out.push_str(&rest[start + 1..start + mid]);
        let after = &rest[start + mid + 2..];
        let Some(end) = after.find(')') else {
            return out;
        };
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 去掉裸链接，保留链接前后的正文
fn strip_urls(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(index) = rest.find("http") {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        let end = tail
            .find(|ch: char| ch.is_whitespace() || matches!(ch, '，' | '。' | '、' | '；' | '）' | ')'))
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// 语音开关落盘位置：`~/.config/aos/voice`，内容为 on / off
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

fn voice_on() -> bool {
    match voice_path().and_then(|path| std::fs::read_to_string(path).ok()) {
        Some(text) => !text.trim().eq_ignore_ascii_case("off"),
        // 默认开启：语音是主要交互方式
        None => true,
    }
}

/// 把回复整理成适合朗读的纯文本：去掉代码块、链接与标记，限制长度
fn speakable(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.is_empty() {
            continue;
        }
        // 标题、列表、引用、表格的标记去掉，只留正文
        let line = trimmed
            .trim_start_matches(['#', '>', '-', '*', '+', '|', ' '])
            .to_string();
        let line = strip_urls(&strip_links(&line)).replace("**", "").replace('`', "");
        let line = line.trim().to_string();
        if line.is_empty() || line.starts_with("::") {
            continue;
        }
        out.push_str(&line);
        out.push('。');
        if out.chars().count() > 420 {
            break;
        }
    }
    let trimmed: String = out.chars().take(420).collect();
    trimmed.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 代码块与链接不进朗读() {
        let text = "先看这里\n```sh\nrm -rf /\n```\n[文档](https://example.com) 完成";
        let spoken = speakable(text);
        assert!(!spoken.contains("rm -rf"));
        assert!(spoken.contains("文档"));
        assert!(spoken.contains("完成"));
    }

    #[test]
    fn 朗读长度有上限() {
        let long = "测".repeat(1000);
        assert!(speakable(&long).chars().count() <= 420);
    }
}
