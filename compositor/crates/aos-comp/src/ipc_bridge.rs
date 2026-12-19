//! IPC 接入层
//!
//! 合成器只在这里与 `aos-ipc` 交互，其他模块不直接碰 socket。

use aos_ipc::{Event, IpcServer, Request, SurfaceInfo};

use crate::input;
use crate::keybindings::Action;
use crate::launch;
use crate::state::AosState;
use crate::workspace::{Window, WORKSPACE_COUNT};

pub fn broadcast_workspace(state: &mut AosState) {
    let index = state.workspace.current();
    state.ipc.broadcast(&Event::WorkspaceChanged {
        index,
        count: WORKSPACE_COUNT,
    });
}

pub fn broadcast_focus(state: &mut AosState, window: &Window) {
    state.ipc.broadcast(&Event::SurfaceFocused {
        id: window.id,
        title: window.title().unwrap_or_default(),
        app_id: window.app_id().unwrap_or_default(),
    });
}

pub fn broadcast_focus_cleared(state: &mut AosState) {
    // id = 0 表示当前没有焦点窗口
    state.ipc.broadcast(&Event::SurfaceFocused {
        id: 0,
        title: String::new(),
        app_id: String::new(),
    });
}

pub fn broadcast_launcher(state: &mut AosState, visible: bool) {
    state.ipc.broadcast(&Event::LauncherToggled { visible });
}

pub fn broadcast_locked(state: &mut AosState) {
    state.ipc.broadcast(&Event::SessionLocked);
}

pub fn broadcast_unlocked(state: &mut AosState) {
    state.ipc.broadcast(&Event::SessionUnlocked);
}

/// 空闲调暗：切换遮罩开关，缓冲 commit 变化会让合成器重绘
pub fn set_dim(state: &mut AosState, enabled: bool) {
    if state.dimmed == enabled {
        return;
    }
    state.dimmed = enabled;
    tracing::info!(enabled, "空闲调暗");
}

pub fn broadcast_output(state: &mut AosState, width: i32, height: i32, scale: f64) {
    state.ipc.broadcast(&Event::OutputResized {
        width,
        height,
        scale,
    });
}

pub fn broadcast_theme(state: &mut AosState) {
    let theme = Box::new(state.active_theme());
    state.ipc.broadcast(&Event::ThemeChanged { theme });
}

/// 主题变化后的系统联动：终端配色与输入法候选窗
fn apply_theme_side_effects(state: &AosState) {
    if let Err(error) = aos_ipc::theme::apply_terminal(&state.theme, state.theme_dark) {
        tracing::warn!(%error, "写入终端配色失败");
    }
    crate::locale::sync_theme();
}

/// 应用指定主题包并持久化
pub fn apply_theme(state: &mut AosState, name: &str) {
    let Some(theme) = aos_ipc::theme::load(name) else {
        tracing::warn!(name, "主题不存在，忽略切换");
        return;
    };
    tracing::info!(name, "应用主题");
    state.theme = theme;
    state.reload_wallpaper();
    if let Err(error) = aos_ipc::theme::set_current_name(name) {
        tracing::warn!(%error, "写入当前主题失败");
    }
    apply_theme_side_effects(state);
    broadcast_theme(state);
}

/// 广播界面语言，新订阅者据此初始化文案
pub fn broadcast_locale(state: &mut AosState) {
    state.ipc.broadcast(&Event::LocaleChanged {
        lang: state.locale.as_str().to_string(),
    });
}

/// 生效的勿扰值：用户勿扰 || 当前工作区有全屏窗口
fn effective_dnd(state: &AosState) -> bool {
    state.dnd || state.workspace.visible().any(|window| window.fullscreen)
}

/// 广播勿扰模式（生效值；全屏窗口会强制开启）
pub fn broadcast_dnd(state: &mut AosState) {
    let enabled = effective_dnd(state);
    state.dnd_effective = enabled;
    state.ipc.broadcast(&Event::DndChanged { enabled });
}

/// 广播呈现位状态；`both` 表示浏览器已占满舞台、正与坞并排（各占一半）
pub fn broadcast_present(state: &mut AosState) {
    let open = state.present.is_some();
    let browser_open = state
        .workspace
        .workspace_windows(crate::workspace::BROWSER_WORKSPACE)
        .next()
        .is_some();
    let layout = if !open {
        "none"
    } else if browser_open {
        "both"
    } else {
        "dock"
    };
    state.ipc.broadcast(&Event::PresentChanged {
        kind: state.present_kind.clone(),
        path: state.present_path.clone(),
        layout: layout.to_string(),
    });
}

/// 呈现位进程自行退出（点 ✕ 之外的情况）时清掉缓存并广播
pub fn sync_present(state: &mut AosState) {
    let exited = match state.present.as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(Some(_))),
        None => false,
    };
    if exited {
        state.present = None;
        state.present_kind.clear();
        broadcast_present(state);
    }
}

/// 比较生效值，变化才广播；由 IPC 轮询每个周期调用
pub fn sync_dnd(state: &mut AosState) {
    if effective_dnd(state) != state.dnd_effective {
        broadcast_dnd(state);
    }
}

/// 切换勿扰模式并持久化
pub fn toggle_dnd(state: &mut AosState) {
    state.dnd = !state.dnd;
    tracing::info!(enabled = state.dnd, "勿扰模式");
    state.save_dnd();
    broadcast_dnd(state);
}

/// 广播缓存的副驾状态
pub fn broadcast_copilot(state: &mut AosState) {
    let mode = state.copilot_mode.clone();
    let task = state.copilot_task.clone();
    let detail = state.copilot_detail.clone();
    state
        .ipc
        .broadcast(&Event::CopilotState { mode, task, detail });
}

/// 请求通知守护触发最新一条通知的默认动作
pub fn invoke_latest_notification(state: &mut AosState) {
    state.ipc.broadcast(&Event::InvokeLatestNotification);
}

/// 把剪贴板历史发给面板（新的在前）
pub fn broadcast_clipboard(state: &mut AosState) {
    let items = state
        .clipboard
        .lock()
        .map(|history| history.items())
        .unwrap_or_default();
    state.ipc.broadcast(&Event::ClipboardList { items });
}

/// 把历史里的文本重新放回剪贴板（合成器作为数据源）
fn paste_clipboard(state: &mut AosState, index: usize) {
    let Some(text) = state
        .clipboard
        .lock()
        .ok()
        .and_then(|history| history.get(index))
    else {
        return;
    };
    let mime_types = vec![
        "text/plain;charset=utf-8".to_string(),
        "text/plain".to_string(),
        "UTF8_STRING".to_string(),
    ];
    smithay::wayland::selection::data_device::set_data_device_selection(
        &state.display_handle,
        &state.seat,
        mime_types,
        std::sync::Arc::new(text),
    );
    tracing::info!(index, "剪贴板历史已放回剪贴板");
}

fn delete_clipboard(state: &mut AosState, index: usize) {
    if let Ok(mut history) = state.clipboard.lock() {
        history.remove(index);
    }
    broadcast_clipboard(state);
}

/// 切换明暗主题，持久化后广播给所有 Shell 进程
pub fn toggle_theme(state: &mut AosState) {
    state.theme_dark = !state.theme_dark;
    state.save_theme();
    tracing::info!(dark = state.theme_dark, "切换明暗");
    apply_theme_side_effects(state);
    broadcast_theme(state);
}

pub fn broadcast_surface_list(state: &mut AosState) {
    let items: Vec<SurfaceInfo> = state
        .workspace
        .all()
        .map(|window| SurfaceInfo {
            id: window.id,
            title: window.title().unwrap_or_default(),
            app_id: window.app_id().unwrap_or_default(),
            workspace: window.workspace,
        })
        .collect();
    state.ipc.broadcast(&Event::SurfaceList { items });
}

/// 广播焦点窗口的几何（相对其输出左上角），没有焦点时全部为 0
fn broadcast_focused_geometry(state: &mut AosState) {
    let rect = focused_window_rect(state);
    let (x, y, width, height) = match rect {
        Some((output, rect)) => {
            let origin = state
                .output_rect(&output)
                .map(|rect| rect.loc)
                .unwrap_or_default();
            (
                rect.loc.x - origin.x,
                rect.loc.y - origin.y,
                rect.size.w,
                rect.size.h,
            )
        }
        None => (0, 0, 0, 0),
    };
    state.ipc.broadcast(&Event::FocusedWindowGeometry {
        x,
        y,
        width,
        height,
    });
}

/// 焦点窗口及其布局矩形（虚拟桌面坐标）
fn focused_window_rect(
    state: &AosState,
) -> Option<(
    String,
    smithay::utils::Rectangle<i32, smithay::utils::Logical>,
)> {
    // 截图菜单会拿走键盘焦点，这里用最近一次聚焦的普通窗口
    let id = state.last_focused_window?;
    let window = state.workspace.all().find(|window| window.id == id)?;
    let output = window.output.clone();
    let area = crate::input::usable_area(state, &output);
    state
        .workspace
        .arrange(&output, area)
        .into_iter()
        .find(|(candidate, _)| candidate.id == window.id)
        .map(|(_, rect)| (output, rect))
}

/// 处理本轮的 IPC 请求
pub fn poll(state: &mut AosState) {
    launch::reap_children(state);
    crate::clipboard::flush_pending(state);
    crate::xwayland::poll(state);
    crate::system::poll(state);
    // 全屏窗口出现 / 消失后同步生效的勿扰值
    sync_dnd(state);
    // 呈现位进程已退出（含点 ✕ 关闭）时同步状态
    sync_present(state);

    let requests = state.ipc.poll();
    for request in requests {
        // 系统控制请求（音量/网络/蓝牙/亮度/电源）统一交给 system 模块
        if crate::system::handle_request(state, &request) {
            continue;
        }
        match request {
            Request::SwitchWorkspace { index } => {
                input::apply_action(state, Action::SwitchWorkspace(index));
            }
            Request::CloseSurface { id } => {
                if let Some(window) = state.workspace.get(id) {
                    window.surface.send_close();
                }
            }
            Request::FocusSurface { id } => {
                if let Some(window) = state.workspace.get(id).cloned() {
                    input::focus_window(state, &window);
                }
            }
            Request::ToggleLauncher => launch::toggle_launcher(state),
            Request::Lock => input::apply_action(state, Action::Lock),
            Request::VoiceListen { seconds } => {
                let seconds = seconds.clamp(1, 30);
                state.ipc.broadcast(&Event::VoiceListen { seconds });
            }
            Request::SetDim { enabled } => set_dim(state, enabled),
            Request::QueryFocusedWindow => broadcast_focused_geometry(state),
            Request::ClipboardHistory => broadcast_clipboard(state),
            Request::ClipboardPaste { index } => paste_clipboard(state, index),
            Request::ClipboardDelete { index } => delete_clipboard(state, index),
            Request::ToggleDnd => toggle_dnd(state),
            Request::InvokeLatestNotification => {
                state.ipc.broadcast(&Event::InvokeLatestNotification);
            }
            Request::ToggleAgentPanel => launch::toggle_agent_panel(state),
            Request::ShowAgentPanel => launch::show_agent_panel(state),
            Request::ToggleAgentConsole => launch::toggle_agent_console(state),
            Request::ShowAgentModel => launch::show_agent_console_model(state),
            Request::ActivateApp { app } => activate_app(state, &app),
            Request::ToggleFilesDrawer => launch::toggle_files_drawer(state),
            Request::ShowPresent { kind, path } => launch::show_present(state, &kind, &path),
            Request::ClosePresent => launch::close_present(state, true),
            Request::PresentStatus => broadcast_present(state),
            Request::ToggleControlCenter => launch::toggle_control_center(state),
            Request::ToggleGlance => launch::toggle_glance(state),
            Request::ToggleTheme => toggle_theme(state),
            Request::ApplyTheme { name } => apply_theme(state, &name),
            Request::TypeText { text } => input::inject_text(state, &text),
            Request::PressKey { key } => input::press_named(state, &key),
            Request::Launch { command } => launch::launch_command(&command),
            Request::LaunchFullscreen { command } => {
                // 下一个新窗口按全屏摆放（媒体全屏观看）
                state.fullscreen_pending = true;
                launch::launch_command(&command);
            }
            Request::OpenPortal => launch::launch_command(&[
                "chromium-browser".to_string(),
                "--ozone-platform=wayland".to_string(),
                "http://nmcheck.gnome.org/check_network_status.txt".to_string(),
            ]),
            Request::AgentPrompt { text } => {
                // 面板只负责输入，提示词由 Agent 核心进程（订阅方）接收
                tracing::info!(len = text.len(), "转发 Agent 提示词");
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
                tracing::info!(len = text.len(), "转发 Agent 回复");
                state.ipc.broadcast(&Event::AgentReply { text });
            }
            Request::CopilotState { mode, task, detail } => {
                state.copilot_mode = mode;
                state.copilot_task = task;
                state.copilot_detail = detail;
                broadcast_copilot(state);
            }
            Request::CopilotSettings {
                observe,
                permissions,
                budget,
            } => {
                state.copilot_observe = observe;
                state.copilot_permissions = permissions.clone();
                state.copilot_budget = budget;
                tracing::info!(observe, %permissions, budget, "副驾设置");
                state.ipc.broadcast(&Event::CopilotSettings {
                    observe,
                    permissions,
                    budget,
                });
            }
            Request::AgentControl { action } => {
                tracing::info!(%action, "副驾任务控制");
                state.ipc.broadcast(&Event::AgentControl { action });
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
                state.agent_step = Some(event.clone());
                state.ipc.broadcast(&event);
            }
            Request::AgentPermission { id, title, detail } => {
                let event = Event::AgentPermission { id, title, detail };
                state.agent_permission = if matches!(&event, Event::AgentPermission { id, .. } if id.is_empty())
                {
                    None
                } else {
                    Some(event.clone())
                };
                state.ipc.broadcast(&event);
            }
            Request::AgentUsage {
                input,
                output,
                cost,
                sessions,
            } => {
                let event = Event::AgentUsage {
                    input,
                    output,
                    cost,
                    sessions,
                };
                state.agent_usage = Some(event.clone());
                state.ipc.broadcast(&event);
            }
            Request::AgentQueue { task } => {
                let event = Event::AgentQueue { task };
                state.agent_queue = if matches!(&event, Event::AgentQueue { task } if task.is_empty()) {
                    None
                } else {
                    Some(event.clone())
                };
                state.ipc.broadcast(&event);
            }
            Request::AgentDelta { id, text } => {
                state.ipc.broadcast(&Event::AgentDelta { id, text });
            }
            Request::AgentTrace { items } => {
                let event = Event::AgentTrace { items };
                state.agent_trace = Some(event.clone());
                state.ipc.broadcast(&event);
            }
            Request::AgentModel {
                provider,
                model,
                base_url,
                state: model_state,
                detail,
            } => {
                let event = Event::AgentModel {
                    provider,
                    model,
                    base_url,
                    state: model_state,
                    detail,
                };
                state.agent_model = Some(event.clone());
                state.ipc.broadcast(&event);
            }
            Request::AgentPermissionReply { id, response } => {
                tracing::info!(%id, %response, "转发权限回复");
                state
                    .ipc
                    .broadcast(&Event::AgentPermissionReply { id, response });
            }
            Request::AgentModelQuery => {
                state.ipc.broadcast(&Event::AgentModelQuery);
            }
            Request::AgentModelTest {
                provider,
                model,
                base_url,
                api_key,
                preset,
            } => {
                state.ipc.broadcast(&Event::AgentModelTest {
                    provider,
                    model,
                    base_url,
                    api_key,
                    preset,
                });
            }
            Request::AgentModelSave {
                provider,
                model,
                base_url,
                api_key,
                preset,
            } => {
                state.ipc.broadcast(&Event::AgentModelSave {
                    provider,
                    model,
                    base_url,
                    api_key,
                    preset,
                });
            }
            Request::Subscribe { name } => {
                tracing::info!(name, "Shell 进程订阅状态");
                // 新订阅者补发一次完整状态
                broadcast_workspace(state);
                broadcast_surface_list(state);
                broadcast_theme(state);
                broadcast_locale(state);
                broadcast_dnd(state);
                broadcast_copilot(state);
                state.ipc.broadcast(&Event::CopilotSettings {
                    observe: state.copilot_observe,
                    permissions: state.copilot_permissions.clone(),
                    budget: state.copilot_budget,
                });
                let cached: Vec<Event> = [
                    state.agent_step.clone(),
                    state.agent_permission.clone(),
                    state.agent_usage.clone(),
                    state.agent_queue.clone(),
                    state.agent_trace.clone(),
                    state.agent_model.clone(),
                ]
                .into_iter()
                .flatten()
                .collect();
                for event in cached {
                    state.ipc.broadcast(&event);
                }
                crate::system::broadcast_all(state);
            }
            // 系统控制请求已在循环开头交给 system 模块处理
            _ => {}
        }
    }
}

/// 舞台标签：优先聚焦已打开的同类型窗口，否则启动默认应用
fn activate_app(state: &mut AosState, app: &str) {
    // 副驾浮层会压住窗口右半边，切应用时先收起
    launch::hide_agent_panel(state);
    let matchers: &[&str] = match app {
        "terminal" => &["foot", "aos-terminal"],
        "browser" => &["chromium", "firefox"],
        "media" => &["mpv", "vlc"],
        _ => &[],
    };
    if !matchers.is_empty() {
        let found = state
            .workspace
            .all()
            .find(|window| {
                let hay = format!(
                    "{} {}",
                    window.app_id().unwrap_or_default(),
                    window.title().unwrap_or_default()
                )
                .to_lowercase();
                matchers.iter().any(|matcher| hay.contains(matcher))
            })
            .cloned();
        if let Some(window) = found {
            input::reveal_window(state, &window);
            return;
        }
    }
    let command: &[&str] = match app {
        "terminal" => &["foot", "--title=bash"],
        "browser" => &["chromium-browser", "--ozone-platform=wayland"],
        "media" => &["mpv", "--idle=yes", "--force-window=yes"],
        _ => return,
    };
    // 新窗口归属当前工作区，先切到该应用自己的舞台，
    // 否则在浏览器舞台上点「媒体」会把播放器塞进全屏工作区
    let workspace = match app {
        "terminal" => Some(0),
        "browser" => Some(crate::workspace::BROWSER_WORKSPACE),
        "media" => Some(2),
        _ => None,
    };
    if let Some(index) = workspace {
        if state.workspace.current() != index {
            input::apply_action(state, Action::SwitchWorkspace(index));
        }
    }
    let command: Vec<String> = command.iter().map(|part| part.to_string()).collect();
    launch::launch_command(&command);
}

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
}
