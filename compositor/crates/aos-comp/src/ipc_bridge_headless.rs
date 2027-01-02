//! Headless IPC 网关：与显示后端共用一份逻辑，两个二进制 target 均编译本模块。
//!
//! 从 `ipc_bridge.rs` 抽出，避免 headless-only 静态内核为了几个函数拖进
//! smithay/AosState/窗口管理等显示依赖；D-L3-A 修复保留在此唯一副本。

use aos_ipc::{Event, IpcServer, Request};

// ---- 意志网关（headless 路径）------------------------------------------------
//
// 语义对齐 `baseline/aos_baseline.c:236-281`：读写 state.toml / will.jsonl
// 由 `aos_ipc::will::WillStore` 完成，这里只负责协议校验、定向回包与广播。

/// 处理 headless 内核本轮的 IPC 请求。
///
/// 定向回包（`WillSnapshot` / `WillApplied`）回传请求的 `request_id`；
/// `WillChanged` 是广播通知，按设计文档语义不携带 `request_id`。
///
/// 账本写权：`state.core_socket` 为 Some 时，`WillPatch` / `WillRollback` **必须**
/// 经 `aos-core` 落账（它是 v2 哈希链的唯一写方）；本进程只读兜底、负责回包与
/// 重投影。core 不可达时 fail-closed 回 `ok=false`，绝不回退本地写 v1 行——否则
/// 会把权威账本写坏（`aos-tools ledger-verify` 断链）。无 core 的独立环境
/// （单测 / L3 小环境）才走本地 `WillStore`。
pub fn poll_headless(state: &mut crate::headless::HeadlessState) {
    for (client_id, request) in state.ipc.poll_with_sender() {
        match request {
            Request::Subscribe { name } => {
                tracing::info!(name, "Shell 进程订阅 headless 状态");
                // 新订阅者补发一次完整意志快照；无请求 id 的推送固定用 0
                let snapshot = crate::headless::will_snapshot(state);
                state.ipc.reply(
                    client_id,
                    &Event::WillSnapshot {
                        request_id: 0,
                        generation: snapshot.generation,
                        theme_package: snapshot.theme_package,
                    },
                );
            }
            Request::WillGet { request_id } => {
                let snapshot = crate::headless::will_snapshot(state);
                state.ipc.reply(
                    client_id,
                    &Event::WillSnapshot {
                        request_id,
                        generation: snapshot.generation,
                        theme_package: snapshot.theme_package,
                    },
                );
            }
            Request::WillPatch {
                request_id,
                actor,
                path,
                new,
                reason,
            } => {
                let new_wire = json_value_to_wire(&new);
                if let Some(socket) = state.core_socket.clone() {
                    match crate::headless::core_will_patch(
                        &socket,
                        request_id,
                        &actor,
                        &path,
                        &new_wire,
                        &reason,
                    ) {
                        Ok((true, generation, _)) => {
                            // 先广播通知所有订阅者，再定向回执发起方
                            state.ipc.broadcast(&Event::WillChanged {
                                generation,
                                actor: actor.clone(),
                                path: path.clone(),
                                reason: reason.clone(),
                            });
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                true,
                                String::new(),
                            );
                            // 权威状态变了就重投影陈述性知识，agent 下一轮读到的才是新快照
                            crate::headless::project_mind(state);
                        }
                        Ok((false, generation, error)) => {
                            tracing::warn!(%error, request_id, "WillPatch 被 aos-core 拒绝");
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error,
                            );
                        }
                        Err(error) => {
                            tracing::warn!(%error, request_id, "WillPatch 无法送达 aos-core（fail-closed）");
                            let generation = state.will().generation();
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error,
                            );
                        }
                    }
                } else {
                    let generation = state.will().generation();
                    match state.will_mut().patch(&path, &actor, new, &reason) {
                        Ok(mutation) => {
                            state.ipc.broadcast(&Event::WillChanged {
                                generation: mutation.generation,
                                actor: mutation.actor.clone(),
                                path: mutation.path.clone(),
                                reason: mutation.reason.clone(),
                            });
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                mutation.generation,
                                true,
                                String::new(),
                            );
                            crate::headless::project_mind(state);
                        }
                        Err(error) => {
                            tracing::warn!(%error, request_id, "WillPatch 被拒绝");
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error.to_string(),
                            );
                        }
                    }
                }
            }
            Request::WillSnapshot { request_id, label } => {
                // 带标签的快照是本地 WillStore 的恢复点语义（写 v1 行）；权威账本由
                // aos-core 持有 v2 哈希链，不认这种行——core 模式下明确拒绝而不是
                // 往权威账本里塞异构行。
                if let Some(_socket) = state.core_socket.as_deref() {
                    let generation = state.will().generation();
                    reply_applied(
                        &mut state.ipc,
                        client_id,
                        request_id,
                        generation,
                        false,
                        "aos-core 模式下不支持本地标签快照（账本由 aos-core 唯一写入）".to_string(),
                    );
                    continue;
                }
                // 先取 generation，避免与 reply_applied(&mut state.ipc, ...) 的可变借用冲突
                let current_generation = state.will().generation();
                match state.will_mut().snapshot(&label) {
                    Ok(mutation) => reply_applied(
                        &mut state.ipc,
                        client_id,
                        request_id,
                        mutation.generation,
                        true,
                        String::new(),
                    ),
                    Err(error) => reply_applied(
                        &mut state.ipc,
                        client_id,
                        request_id,
                        current_generation,
                        false,
                        error.to_string(),
                    ),
                }
            }
            Request::WillRollback {
                request_id,
                to_generation,
            } => {
                if let Some(socket) = state.core_socket.clone() {
                    match crate::headless::core_will_rollback(&socket, request_id, to_generation) {
                        Ok((true, generation, _)) => {
                            state.ipc.broadcast(&Event::WillChanged {
                                generation,
                                actor: "system".to_string(),
                                path: "theme.package".to_string(),
                                reason: format!("rollback to generation {to_generation}"),
                            });
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                true,
                                String::new(),
                            );
                            crate::headless::project_mind(state);
                        }
                        Ok((false, generation, error)) => {
                            tracing::warn!(%error, request_id, "WillRollback 被 aos-core 拒绝");
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error,
                            );
                        }
                        Err(error) => {
                            tracing::warn!(%error, request_id, "WillRollback 无法送达 aos-core（fail-closed）");
                            let generation = state.will().generation();
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error,
                            );
                        }
                    }
                } else {
                    let generation = state.will().generation();
                    match state.will_mut().rollback(to_generation) {
                        Ok(mutation) => {
                            state.ipc.broadcast(&Event::WillChanged {
                                generation: mutation.generation,
                                actor: mutation.actor.clone(),
                                path: mutation.path.clone(),
                                reason: mutation.reason.clone(),
                            });
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                mutation.generation,
                                true,
                                String::new(),
                            );
                            // 回滚同样改变权威状态 → 重投影，避免 agent 读到旧主题
                            crate::headless::project_mind(state);
                        }
                        Err(error) => {
                            tracing::warn!(%error, request_id, "WillRollback 被拒绝");
                            reply_applied(
                                &mut state.ipc,
                                client_id,
                                request_id,
                                generation,
                                false,
                                error.to_string(),
                            );
                        }
                    }
                }
            }
            // ---- Agent 面板 ↔ Agent 核心（aos-agent-chat）的转发放行 ----
            //
            // 与显示后端 `poll()` 的 AgentPrompt/AgentStatus/AgentReply/CopilotState/
            // AgentStep 分支同义：面板只负责输入，提示词由订阅方（agent-chat）接收；
            // 核心进程的回复/状态再经 `broadcast` 推回订阅方（面板）。
            // 缺了这里，headless 路径下 AgentPrompt 会被 `_ => {}` 静默丢弃
            // （缺陷 D-L3-A：断模型时 offline_reply 永远无法经 IPC 观测）。
            Request::AgentPrompt { text } => {
                tracing::info!(len = text.len(), "转发 Agent 提示词（headless）");
                state.ipc.broadcast(&Event::AgentPrompt { text });
            }
            Request::AgentStatus {
                state: status,
                detail,
            } => {
                state.ipc.broadcast(&Event::AgentStatus {
                    state: status,
                    detail,
                });
            }
            Request::AgentReply { text } => {
                tracing::info!(len = text.len(), "转发 Agent 回复（headless）");
                state.ipc.broadcast(&Event::AgentReply { text });
            }
            Request::CopilotState { mode, task, detail } => {
                state.ipc.broadcast(&Event::CopilotState { mode, task, detail });
            }
            Request::AgentStep {
                index,
                total,
                done,
                title,
                state: step_state,
            } => {
                let event = Event::AgentStep {
                    index,
                    total,
                    done,
                    title,
                    state: step_state,
                };
                state.ipc.broadcast(&event);
            }
            // 模型身份可观测：与显示后端 ipc_bridge.rs 的 AgentModel 分支同义。
            Request::AgentModel {
                provider,
                model,
                base_url,
                state: model_state,
                detail,
            } => {
                state.ipc.broadcast(&Event::AgentModel {
                    provider,
                    model,
                    base_url,
                    state: model_state,
                    detail,
                });
            }
            Request::AgentModelQuery => {
                state.ipc.broadcast(&Event::AgentModelQuery);
            }
            // headless 内核不处理窗口/系统控制类请求
            _ => {}
        }
    }
}

/// IPC 的 JSON 值 → aos-core 行协议里的裸值字段（字符串取原文，其余取 JSON 文本）
fn json_value_to_wire(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// 定向回执一条 `WillApplied`，`request_id` 原样回传
fn reply_applied(
    ipc: &mut IpcServer,
    client_id: u64,
    request_id: u64,
    generation: u64,
    ok: bool,
    error: String,
) {
    if !ipc.reply(
        client_id,
        &Event::WillApplied {
            request_id,
            generation,
            ok,
            error,
        },
    ) {
        tracing::debug!(client_id, request_id, "WillApplied 回执失败，连接可能已断开");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::HeadlessState;
    use aos_ipc::{socket_path_in, IpcClient, SlotStore};
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::thread;
    use std::time::{Duration, Instant};

    static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn test_dir(tag: &str) -> std::path::PathBuf {
        let seq = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aos-headless-test-{}-{tag}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    /// 等待条件成立，避免测试依赖固定 sleep
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn headless_patch_applies_ledger_and_replies_with_request_id() {
        let dir = test_dir("patch");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
        };
        let mut client = IpcClient::connect(&socket).unwrap();

        client
            .send(&Request::WillPatch {
                request_id: 42,
                actor: "agent".into(),
                path: "theme.package".into(),
                new: serde_json::json!("Tokyo Night"),
                reason: "user requested".into(),
            })
            .unwrap();

        // headless 没有事件循环，在测试里手动驱动一轮
        let mut got = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            got = client.poll();
            !got.is_empty()
        });
        assert!(ok, "未收到 WillApplied");
        assert_eq!(
            got,
            vec![Event::WillApplied {
                request_id: 42,
                generation: 1,
                ok: true,
                error: String::new(),
            }]
        );
        assert_eq!(state.will().generation(), 1);
        assert_eq!(state.will().state().theme_package, "Tokyo Night");

        let ledger = fs::read_to_string(dir.join("state/will.jsonl")).unwrap();
        assert!(ledger.contains("\"generation\":1"), "账本内容: {ledger}");
        assert!(ledger.contains("\"actor\":\"agent\""), "账本内容: {ledger}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_rejects_illegal_path_and_reports_same_request_id() {
        let dir = test_dir("deny");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
        };
        let mut client = IpcClient::connect(&socket).unwrap();

        client
            .send(&Request::WillPatch {
                request_id: 77,
                actor: "agent".into(),
                path: "/usr/bin/evil".into(),
                new: serde_json::json!("bad"),
                reason: "must be rejected".into(),
            })
            .unwrap();

        let mut got = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            got = client.poll();
            !got.is_empty()
        });
        assert!(ok, "未收到拒绝回执");
        let applied = got.into_iter().next().unwrap();
        match applied {
            Event::WillApplied {
                request_id,
                generation,
                ok,
                error,
            } => {
                assert_eq!(request_id, 77);
                assert_eq!(generation, 0);
                assert!(!ok);
                assert!(error.contains("path not allowed"), "错误信息: {error}");
            }
            other => panic!("回包类型错误: {other:?}"),
        }
        assert_eq!(state.will().generation(), 0, "拒绝的 patch 不得记入账本");
        assert!(!dir.join("state/will.jsonl").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_broadcasts_will_changed_to_subscribers_only() {
        let dir = test_dir("broadcast");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
        };
        let mut subscriber = IpcClient::connect(&socket).unwrap();
        subscriber
            .send(&Request::Subscribe {
                name: "panel".into(),
            })
            .unwrap();
        let mut patcher = IpcClient::connect(&socket).unwrap();

        // 让 Subscribe 被 poll 一次，标记为订阅者
        let ok = wait_until(|| {
            poll_headless(&mut state);
            !subscriber.poll().is_empty()
        });
        assert!(ok, "订阅者未收到快照");
        let snapshot = subscriber.poll();
        assert!(
            snapshot.is_empty(),
            "快照只补发一次: {snapshot:?}"
        );

        patcher
            .send(&Request::WillPatch {
                request_id: 5,
                actor: "agent".into(),
                path: "theme.package".into(),
                new: serde_json::json!("Nord"),
                reason: "switch".into(),
            })
            .unwrap();

        let mut events = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            events.extend(subscriber.poll());
            !events.is_empty()
        });
        assert!(ok, "订阅者未收到 WillChanged");
        assert_eq!(
            events,
            vec![Event::WillChanged {
                generation: 1,
                actor: "agent".into(),
                path: "theme.package".into(),
                reason: "switch".into(),
            }]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（缺陷 D-L3-A）：headless 后端必须转发 AgentPrompt → 订阅方，
    /// 且订阅方经广播收到的 AgentReply / AgentStatus / CopilotState / AgentStep
    /// 必须能回到面板，否则断模型时 offline_reply 无法经 IPC 观测（G-L3-3）。
    #[test]
    fn headless_forwards_agent_prompt_and_reply_events() {
        let dir = test_dir("agent-forward");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
        };
        // 面板：发提示词 + 订阅回执；agent-chat：只订阅
        let mut panel = IpcClient::connect(&socket).unwrap();
        let mut chat = IpcClient::connect(&socket).unwrap();
        panel
            .send(&Request::Subscribe {
                name: "panel".into(),
            })
            .unwrap();
        chat.send(&Request::Subscribe {
            name: "agent-chat".into(),
        })
        .unwrap();

        let mut ok = wait_until(|| {
            poll_headless(&mut state);
            let _ = panel.poll();
            // chat 的首条 WillSnapshot 先取走，之后专门收 Agent 事件
            !chat.poll().is_empty()
        });
        assert!(ok, "订阅者未收到初始 WillSnapshot");

        // 1. 面板输入提示词 → headless 必须转发给订阅方（修复前被 `_ => {}` 丢弃）
        panel
            .send(&Request::AgentPrompt {
                text: "你好".into(),
            })
            .unwrap();
        let mut prompts = Vec::new();
        ok = wait_until(|| {
            poll_headless(&mut state);
            for event in chat.poll() {
                if let Event::AgentPrompt { text } = event {
                    prompts.push(text);
                }
            }
            !prompts.is_empty()
        });
        assert!(ok, "订阅方未收到 AgentPrompt（D-L3-A：headless 丢弃了提示词）");
        assert_eq!(prompts, vec!["你好".to_string()]);

        // 2. 核心进程回离线文案 → 经 headless 广播回到订阅方（面板）
        let offline = ":: 我是「atlas」（AOS 系统 agent），引擎未运行，请检查 aos-opencode 服务。";
        chat.send(&Request::AgentReply {
            text: offline.into(),
        })
        .unwrap();
        chat.send(&Request::AgentStatus {
            state: "offline".into(),
            detail: "engine down".into(),
        })
        .unwrap();
        chat.send(&Request::CopilotState {
            mode: "idle".into(),
            task: String::new(),
            detail: "离线".into(),
        })
        .unwrap();

        let mut replies = Vec::new();
        let mut statuses = Vec::new();
        let mut copilots = 0usize;
        let mut ok = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            poll_headless(&mut state);
            for event in panel.poll() {
                match event {
                    Event::AgentReply { text } => replies.push(text),
                    Event::AgentStatus { state, detail } => statuses.push((state, detail)),
                    Event::CopilotState { .. } => copilots += 1,
                    _ => {}
                }
            }
            if !replies.is_empty() && !statuses.is_empty() && copilots > 0 {
                ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ok, "面板未收到全部 Agent 回执事件（reply={replies:?} status={statuses:?} copilot={copilots}）");
        assert_eq!(replies, vec![offline.to_string()]);
        assert!(
            replies[0].contains("atlas") && replies[0].contains("AOS 系统 agent"),
            "离线回复应保留身份名/角色: {}",
            replies[0]
        );
        assert_eq!(statuses, vec![("offline".to_string(), "engine down".to_string())]);
        assert!(copilots > 0, "未转发 CopilotState");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（G-L3-2 强形式）：headless 网关必须把 agent-chat 上报的 AgentModel
    /// 广播给订阅者，并把 AgentModelQuery 转给 agent 侧，否则镜像内探针无法
    /// 观测「换模型身份而知识不变」。修复前这两条落进 `_ => {}` 被静默丢弃。
    #[test]
    fn headless_forwards_model_identity_events() {
        let dir = test_dir("model-identity");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            state_dir: dir.join("mind-state"),
            core_socket: None,
        };
        let mut panel = IpcClient::connect(&socket).unwrap();
        let mut chat = IpcClient::connect(&socket).unwrap();
        panel
            .send(&Request::Subscribe {
                name: "panel".into(),
            })
            .unwrap();
        chat.send(&Request::Subscribe {
            name: "agent-chat".into(),
        })
        .unwrap();

        // 1. 探针查询模型身份 → headless 必须把 AgentModelQuery 广播给 agent 侧
        panel.send(&Request::AgentModelQuery).unwrap();
        let mut queries = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            let _ = panel.poll();
            for event in chat.poll() {
                if matches!(event, Event::AgentModelQuery) {
                    queries.push(());
                }
            }
            !queries.is_empty()
        });
        assert!(ok, "agent 侧未收到 AgentModelQuery（headless 丢弃了查询）");

        // 2. agent-chat 上报模型身份 → headless 必须广播给订阅者（面板）
        chat.send(&Request::AgentModel {
            provider: "alt-provider".into(),
            model: "Trial-7B".into(),
            base_url: "http://127.0.0.1:3/v1".into(),
            state: "ready".into(),
            detail: String::new(),
        })
        .unwrap();
        let mut models = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            for event in panel.poll() {
                if let Event::AgentModel {
                    provider, model, ..
                } = event
                {
                    models.push((provider, model));
                }
            }
            !models.is_empty()
        });
        assert!(ok, "面板未收到 AgentModel（headless 丢弃了模型身份）");
        assert_eq!(
            models,
            vec![("alt-provider".to_string(), "Trial-7B".to_string())]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 模拟权威 `aos-core` 的行协议端（TAB 分隔、`\n` 结尾），维护 generation/theme。
    /// 循环 accept 短连接直到测试进程结束；返回收到的全部请求行（共享句柄）。
    fn spawn_mock_core(
        path: std::path::PathBuf,
    ) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
        let listener = UnixListener::bind(&path).expect("绑定 mock core");
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        thread::spawn(move || {
            let mut generation = 7u64;
            let mut theme = "Nord".to_string();
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_string();
                seen_clone.lock().unwrap().push(line.clone());
                let fields: Vec<&str> = line.split('\t').collect();
                let reply = match fields.first().copied().unwrap_or("") {
                    "WillGet" => format!("Event|WillSnapshot|{generation}|theme.package|{theme}\n"),
                    "WillPatch" if fields.len() >= 6 => {
                        generation += 1;
                        theme = fields[4].to_string();
                        format!("Event|WillApplied|{}|1|{generation}|\n", fields[1])
                    }
                    "WillRollback" if fields.len() >= 3 => {
                        generation += 1;
                        theme = "Dusk".to_string();
                        format!("Event|WillApplied|{}|1|{generation}|\n", fields[1])
                    }
                    _ => "Event|WillApplied|?|0|0|bad request\n".to_string(),
                };
                let mut writer = stream;
                let _ = writer.write_all(reply.as_bytes());
                let _ = writer.flush();
            }
        });
        seen
    }

    /// core 在场时：WillPatch 必须经权威账本落账（行协议原样送达、回执 generation 来自
    /// core、广播 WillChanged），且**不得**在本地 state/will.jsonl 追加 Rust v1 行。
    #[test]
    fn headless_patch_goes_through_authority_core_when_present() {
        let dir = test_dir("core-patch");
        let socket = socket_path_in(&dir);
        let core_path = dir.join("core.sock");
        let seen = spawn_mock_core(core_path.clone());
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            state_dir: dir.join("mind-state"),
            core_socket: Some(core_path),
        };
        let mut subscriber = IpcClient::connect(&socket).unwrap();
        subscriber
            .send(&Request::Subscribe { name: "panel".into() })
            .unwrap();
        let mut initial = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            initial = subscriber.poll();
            !initial.is_empty()
        });
        assert!(ok, "订阅者未收到初始快照");
        assert_eq!(
            initial,
            vec![Event::WillSnapshot {
                request_id: 0,
                generation: 7,
                theme_package: "Nord".into(),
            }],
            "Subscribe 快照必须来自 core"
        );

        let mut client = IpcClient::connect(&socket).unwrap();
        client
            .send(&Request::WillPatch {
                request_id: 9,
                actor: "agent".into(),
                path: "theme.package".into(),
                new: serde_json::json!("Tokyo Night"),
                reason: "user requested".into(),
            })
            .unwrap();

        let mut got = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            got = client.poll();
            !got.is_empty()
        });
        assert!(ok, "未收到 WillApplied");
        assert_eq!(
            got,
            vec![Event::WillApplied {
                request_id: 9,
                generation: 8,
                ok: true,
                error: String::new(),
            }],
            "core 回执的 generation 必须原样回传"
        );
        assert!(
            !dir.join("state/will.jsonl").exists(),
            "core 在场时不得写本地 v1 账本（会破坏 v2 哈希链）"
        );

        // 订阅者收到 WillChanged（来自 core 落账后的代与字段）
        let changed: Vec<_> = subscriber
            .poll()
            .into_iter()
            .filter(|e| matches!(e, Event::WillChanged { .. }))
            .collect();
        assert_eq!(
            changed,
            vec![Event::WillChanged {
                generation: 8,
                actor: "agent".into(),
                path: "theme.package".into(),
                reason: "user requested".into(),
            }]
        );

        // 投影快照应体现 core 的权威 generation / theme
        let mind = fs::read_to_string(dir.join("mind-state/mind/current.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&mind).unwrap();
        assert_eq!(value["generation"], 8, "投影 generation: {mind}");
        assert_eq!(value["config"]["theme"], "Tokyo Night", "投影 theme: {mind}");

        let lines = seen.lock().unwrap().clone();
        assert_eq!(
            lines,
            vec![
                "WillGet".to_string(),
                "WillPatch\tagent-9\tagent\ttheme.package\tTokyo Night\tuser requested"
                    .to_string(),
                "WillGet".to_string(),
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// core 在场时：WillRollback 也经 core；广播的 WillChanged 用 core 落账后的语义
    /// （actor=system / path=theme.package / reason 记录目标代数）。
    #[test]
    fn headless_rollback_goes_through_authority_core_when_present() {
        let dir = test_dir("core-rollback");
        let socket = socket_path_in(&dir);
        let core_path = dir.join("core.sock");
        let seen = spawn_mock_core(core_path.clone());
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            state_dir: dir.join("mind-state"),
            core_socket: Some(core_path),
        };
        let mut subscriber = IpcClient::connect(&socket).unwrap();
        subscriber
            .send(&Request::Subscribe { name: "panel".into() })
            .unwrap();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            !subscriber.poll().is_empty()
        });
        assert!(ok, "订阅者未收到初始快照");

        let mut patcher = IpcClient::connect(&socket).unwrap();
        patcher
            .send(&Request::WillRollback {
                request_id: 3,
                to_generation: 4,
            })
            .unwrap();
        let mut applied = Vec::new();
        let mut changed = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            applied.extend(patcher.poll());
            changed.extend(
                subscriber
                    .poll()
                    .into_iter()
                    .filter(|e| matches!(e, Event::WillChanged { .. })),
            );
            !applied.is_empty() && !changed.is_empty()
        });
        assert!(ok, "未收到回滚回执/广播");
        assert_eq!(
            applied,
            vec![Event::WillApplied {
                request_id: 3,
                generation: 8,
                ok: true,
                error: String::new(),
            }]
        );
        assert_eq!(
            changed,
            vec![Event::WillChanged {
                generation: 8,
                actor: "system".into(),
                path: "theme.package".into(),
                reason: "rollback to generation 4".into(),
            }]
        );
        let lines = seen.lock().unwrap().clone();
        assert_eq!(
            lines,
            vec![
                "WillGet".to_string(),
                "WillRollback\tagent-3\t4".to_string(),
                "WillGet".to_string(),
            ]
        );
        assert!(!dir.join("state/will.jsonl").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// core 不可达时 fail-closed：回 ok=false 且绝不回退本地写账本
    #[test]
    fn headless_patch_fails_closed_when_core_unreachable() {
        let dir = test_dir("core-down");
        let socket = socket_path_in(&dir);
        let mut state = HeadlessState {
            ipc: IpcServer::bind(&socket).unwrap(),
            slots: SlotStore::open(dir.join("state")).unwrap(),
            state_dir: dir.join("mind-state"),
            core_socket: Some(dir.join("no-such-core.sock")),
        };
        let mut client = IpcClient::connect(&socket).unwrap();
        client
            .send(&Request::WillPatch {
                request_id: 11,
                actor: "agent".into(),
                path: "theme.package".into(),
                new: serde_json::json!("Tokyo Night"),
                reason: "user requested".into(),
            })
            .unwrap();
        let mut got = Vec::new();
        let ok = wait_until(|| {
            poll_headless(&mut state);
            got = client.poll();
            !got.is_empty()
        });
        assert!(ok, "未收到失败回执");
        match &got[0] {
            Event::WillApplied {
                request_id,
                ok,
                error,
                ..
            } => {
                assert_eq!(*request_id, 11);
                assert!(!ok, "core 不可达必须失败");
                assert!(error.contains("连接"), "错误信息: {error}");
            }
            other => panic!("回包类型错误: {other:?}"),
        }
        assert!(
            !dir.join("state/will.jsonl").exists(),
            "fail-closed：不得回退本地写账本"
        );
        assert_eq!(state.will().generation(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
