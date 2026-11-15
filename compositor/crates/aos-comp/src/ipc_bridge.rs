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

/// 处理本轮的 IPC 请求
pub fn poll(state: &mut AosState) {
    launch::reap_children(state);
    crate::clipboard::flush_pending(state);

    let requests = state.ipc.poll();
    for request in requests {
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
            Request::ToggleAgentPanel => launch::toggle_agent_panel(state),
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
            Request::Subscribe { name } => {
                tracing::info!(name, "Shell 进程订阅状态");
                // 新订阅者补发一次完整状态
                broadcast_workspace(state);
                broadcast_surface_list(state);
                broadcast_theme(state);
            }
        }
    }
}
