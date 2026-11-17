//! AOS Agent 对话后端
//!
//! 订阅合成器广播的 `AgentPrompt`，调用首启选择的 Agent CLI（无则回退到本机已安装的
//! 第一个），把 stdout 通过 `AgentReply` 回传给 Agent 面板。CLI 在独立线程里执行，
//! 不阻塞 IPC 轮询；同一时间只处理一条提示词。

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use aos_ipc::{Event, IpcClient, Request};
use serde_json::Value;
use tracing::{info, warn};

const POLL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy)]
struct AgentSpec {
    id: &'static str,
    name: &'static str,
    binary: &'static str,
}

/// AOS 只集成 OpenCode：开源、可审计，本地保留完整会话用量
const AGENTS: [AgentSpec; 1] = [AgentSpec {
    id: "opencode",
    name: "OPENCODE",
    binary: "opencode",
}];

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Some(agent) = resolve_agent() {
        info!(agent = agent.id, binary = agent.binary, "对话后端就绪");
    } else {
        warn!("未找到 Agent CLI；面板提示会返回安装提示");
    }

    let mut ipc: Option<IpcClient> = None;
    let mut pending: Option<Receiver<std::result::Result<String, String>>> = None;

    loop {
        if ipc.is_none() {
            match connect() {
                Ok(client) => {
                    info!("已连接合成器 IPC");
                    ipc = Some(client);
                }
                Err(error) => warn!(%error, "连接合成器 IPC 失败，稍后重试"),
            }
        }

        let events = ipc.as_mut().map(|client| client.poll()).unwrap_or_default();
        for event in events {
            let Event::AgentPrompt { text } = event else {
                continue;
            };
            let text = text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            if pending.is_some() {
                send(
                    &mut ipc,
                    &Request::AgentReply {
                        text: ":: 上一条仍在处理，请稍候".to_string(),
                    },
                );
                continue;
            }
            match resolve_agent() {
                Some(agent) => {
                    info!(agent = agent.id, len = text.len(), "收到提示词");
                    pending = Some(spawn_agent(agent, text));
                    send(
                        &mut ipc,
                        &Request::AgentStatus {
                            state: "BUSY".to_string(),
                            detail: format!("{} 正在处理…", agent.name),
                        },
                    );
                }
                None => {
                    send(
                            &mut ipc,
                            &Request::AgentReply {
                                text: ":: 未找到可用的 Agent CLI。先运行 `aos-agentd --install opencode`。"
                                    .to_string(),
                            },
                        );
                    send(
                        &mut ipc,
                        &Request::AgentStatus {
                            state: "ERROR".to_string(),
                            detail: "未安装 Agent CLI".to_string(),
                        },
                    );
                }
            }
        }

        if let Some(receiver) = pending.as_ref() {
            match receiver.try_recv() {
                Ok(Ok(reply)) => {
                    info!(len = reply.len(), "Agent 回复已转发");
                    send(&mut ipc, &Request::AgentReply { text: reply });
                    send(
                        &mut ipc,
                        &Request::AgentStatus {
                            state: "READY".to_string(),
                            detail: "回复已返回".to_string(),
                        },
                    );
                    pending = None;
                }
                Ok(Err(error)) => {
                    warn!(%error, "Agent 调用失败");
                    send(
                        &mut ipc,
                        &Request::AgentReply {
                            text: format!(":: 调用失败：{error}"),
                        },
                    );
                    send(
                        &mut ipc,
                        &Request::AgentStatus {
                            state: "ERROR".to_string(),
                            detail: error.chars().take(120).collect(),
                        },
                    );
                    pending = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => pending = None,
            }
        }

        thread::sleep(POLL);
    }
}

fn connect() -> Result<IpcClient> {
    let mut client =
        IpcClient::connect(aos_ipc::default_socket_path()).context("连接合成器 IPC 失败")?;
    client
        .send(&Request::Subscribe {
            name: "agent-chat".to_string(),
        })
        .context("订阅 Agent 事件失败")?;
    Ok(client)
}

/// 发送失败即丢弃连接，下轮重连
fn send(ipc: &mut Option<IpcClient>, request: &Request) {
    if let Some(client) = ipc.as_mut() {
        if let Err(error) = client.send(request) {
            warn!(%error, "IPC 发送失败，稍后重连");
            *ipc = None;
        }
    }
}

/// 首启选择优先；未选择或未安装时回退到第一个在 PATH 中的 Agent
fn resolve_agent() -> Option<AgentSpec> {
    let selected = selected_agent().unwrap_or_default();
    AGENTS
        .iter()
        .find(|agent| agent.id == selected && which(agent.binary).is_some())
        .or_else(|| AGENTS.iter().find(|agent| which(agent.binary).is_some()))
        .copied()
}

fn spawn_agent(agent: AgentSpec, prompt: String) -> Receiver<std::result::Result<String, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(run_agent(agent, &prompt));
    });
    rx
}

fn run_agent(agent: AgentSpec, prompt: &str) -> std::result::Result<String, String> {
    let mut command = Command::new(agent.binary);
    command.args(args_for(agent.id, prompt));
    if let Some(home) = home_dir() {
        command.current_dir(home);
    }

    let output = command
        .output()
        .map_err(|error| format!("启动 {} 失败：{error}", agent.binary))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{} 退出码 {:?}：{}",
            agent.name,
            output.status.code(),
            stderr.trim().chars().take(300).collect::<String>()
        ));
    }
    if stdout.is_empty() {
        return Err("Agent 没有返回内容".to_string());
    }
    Ok(stdout)
}

fn args_for(id: &str, prompt: &str) -> Vec<String> {
    if id == "opencode" {
        // OpenCode 非交互模式：opencode run "<prompt>"
        vec!["run".to_string(), prompt.to_string()]
    } else {
        Vec::new()
    }
}

fn selected_agent() -> Option<String> {
    let text = std::fs::read_to_string(config_dir()?.join("aos").join("welcome.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get("agent")?.as_str().map(str::to_string)
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    home_dir().map(|home| home.join(".config"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

fn which(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_参数映射() {
        assert_eq!(
            args_for("opencode", "你好"),
            vec!["run".to_string(), "你好".to_string()]
        );
        assert!(args_for("unknown", "你好").is_empty());
    }
}
