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
pub fn poll_headless(state: &mut crate::headless::HeadlessState) {
    for (client_id, request) in state.ipc.poll_with_sender() {
        match request {
            Request::Subscribe { name } => {
                tracing::info!(name, "Shell 进程订阅 headless 状态");
                // 新订阅者补发一次完整意志快照；无请求 id 的推送固定用 0
                let (generation, theme_package) = state.will().snapshot_event_payload();
                state.ipc.reply(
                    client_id,
                    &Event::WillSnapshot {
                        request_id: 0,
                        generation,
                        theme_package,
                    },
                );
            }
            Request::WillGet { request_id } => {
                let (generation, theme_package) = state.will().snapshot_event_payload();
                state.ipc.reply(
                    client_id,
                    &Event::WillSnapshot {
                        request_id,
                        generation,
                        theme_package,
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
                let generation = state.will().generation();
                match state.will_mut().patch(&path, &actor, new, &reason) {
                    Ok(mutation) => {
                        // 先广播通知所有订阅者，再定向回执发起方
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
                        // 状态变了就重投影陈述性知识，agent 下一轮读到的才是新快照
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
            Request::WillSnapshot { request_id, label } => {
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
            // agent-chat 把当前 provider/model 作为 Request 上报，headless 网关必须
            // 转成 Event 广播给订阅者（面板 / L3 探针），否则镜像内无法验证
            // 「换模型身份而知识不变」（G-L3-2 强形式）。缺了这两条，Request 会
            // 落进 `_ => {}` 被静默丢弃，与 D-L3-A 同类。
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
}
