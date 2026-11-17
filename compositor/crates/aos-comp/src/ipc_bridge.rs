//! IPC 接入层
//!
//! 合成器只在这里与 `aos-ipc` 交互，其他模块不直接碰 socket。

use aos_ipc::{Event, Request, SurfaceInfo};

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
    state.ipc.broadcast(&Event::ThemeChanged {
        dark: state.theme_dark,
    });
}

/// 广播勿扰模式
pub fn broadcast_dnd(state: &mut AosState) {
    state
        .ipc
        .broadcast(&Event::DndChanged { enabled: state.dnd });
}

/// 切换勿扰模式并持久化
pub fn toggle_dnd(state: &mut AosState) {
    state.dnd = !state.dnd;
    tracing::info!(enabled = state.dnd, "勿扰模式");
    state.save_dnd();
    broadcast_dnd(state);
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
    tracing::info!(dark = state.theme_dark, "切换主题");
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
    crate::system::poll(state);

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
                    input::focus_surface(state, Some(window.wl_surface().clone()));
                }
            }
            Request::ToggleLauncher => launch::toggle_launcher(state),
            Request::Lock => input::apply_action(state, Action::Lock),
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
            Request::ToggleControlCenter => launch::toggle_control_center(state),
            Request::ToggleTheme => toggle_theme(state),
            Request::TypeText { text } => input::inject_text(state, &text),
            Request::PressKey { key } => input::press_named(state, &key),
            Request::Launch { command } => launch::launch_command(&command),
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
            Request::Subscribe { name } => {
                tracing::info!(name, "Shell 进程订阅状态");
                // 新订阅者补发一次完整状态
                broadcast_workspace(state);
                broadcast_surface_list(state);
                broadcast_theme(state);
                broadcast_dnd(state);
                crate::system::broadcast_all(state);
            }
            // 系统控制请求已在循环开头交给 system 模块处理
            _ => {}
        }
    }
}
