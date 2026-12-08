//! `aos-show`：AI 交付内容的命令行入口
//!
//! 用法：
//!   aos-show file  <path> [--page N] [--highlight TEXT]
//!   aos-show media <path> [--play]
//!   aos-show web   <url>  [--fullscreen]
//!   aos-show close
//!   aos-show status
//!
//! 只负责把请求发给合成器；呈现位进程（aos-hud --region present）由合成器拉起。

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        usage();
        return ExitCode::from(2);
    };

    let mut client = match IpcClient::connect(aos_ipc::default_socket_path()) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("无法连接合成器 IPC：{error}");
            return ExitCode::FAILURE;
        }
    };

    let result = match command {
        "file" | "media" => {
            let Some(path) = args.get(1) else {
                usage();
                return ExitCode::from(2);
            };
            let path = absolute(path);
            send(
                &mut client,
                &Request::ShowPresent {
                    kind: command.to_string(),
                    path: path.clone(),
                },
            )
            .map(|()| println!("{command} → {path}"))
        }
        "web" => {
            let Some(url) = args.get(1) else {
                usage();
                return ExitCode::from(2);
            };
            let command = vec![
                "chromium-browser".to_string(),
                "--ozone-platform=wayland".to_string(),
                "--app".to_string(),
                url.clone(),
            ];
            send(&mut client, &Request::Launch { command }).map(|()| println!("web → {url}"))
        }
        "close" => send(&mut client, &Request::ClosePresent).map(|()| println!("closed")),
        "status" => match client.send(&Request::Subscribe {
            name: "aos-show".into(),
        }) {
            // 广播只推给已订阅客户端；订阅后再查询才能收到 PresentChanged
            Ok(()) => match send(&mut client, &Request::PresentStatus) {
                Ok(()) => {
                    print_status(&mut client);
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        },
        other => {
            eprintln!("未知命令：{other}");
            usage();
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("请求失败：{error}");
            ExitCode::FAILURE
        }
    }
}

fn send(client: &mut IpcClient, request: &Request) -> std::io::Result<()> {
    client.send(request)
}

/// 等待 `PresentChanged` 并打印一行 JSON
fn print_status(client: &mut IpcClient) {
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        for event in client.poll() {
            if let Event::PresentChanged {
                kind,
                path,
                layout,
            } = event
            {
                println!(
                    r#"{{"layout":"{layout}","kind":"{kind}","path":"{}"}}"#,
                    path.replace('\\', "\\\\").replace('"', "\\\"")
                );
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!(r#"{{"layout":"unknown","kind":"","path":""}}"#);
}

fn absolute(path: &str) -> String {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return candidate.display().to_string();
    }
    let base = std::env::current_dir().unwrap_or_else(|_| Path::new("/").to_path_buf());
    base.join(candidate).display().to_string()
}

fn usage() {
    eprintln!(
        "用法：
  aos-show file  <path> [--page N] [--highlight TEXT]
  aos-show media <path> [--play]
  aos-show web   <url>  [--fullscreen]
  aos-show close
  aos-show status"
    );
}
