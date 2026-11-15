//! 输入路由与焦点管理
//!
//! 焦点唯一由合成器决定：会话锁 > 独占 layer surface > 普通窗口。
//! C0 只实现前两级中的普通窗口部分，layer 独占在 launcher 落地时接入。

use smithay::backend::input::{ButtonState, KeyState};
use smithay::input::keyboard::{FilterResult, Keycode};
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle};

use crate::ipc_bridge;
use crate::keybindings::{self, Action};
use crate::state::AosState;
use crate::workspace::{Window, TOP_BAR_HEIGHT};

/// 布局可用区域（已扣除顶栏）
pub fn usable_area(state: &AosState) -> Rectangle<i32, Logical> {
    let size = state.output_size;
    let height = (size.h - TOP_BAR_HEIGHT).max(1);
    Rectangle::new(
        Point::from((0, TOP_BAR_HEIGHT)),
        smithay::utils::Size::from((size.w, height)),
    )
}

/// 设置键盘焦点
pub fn focus_surface(state: &mut AosState, surface: Option<WlSurface>) {
    let serial = state.next_serial();
    let keyboard = state.keyboard.clone();
    keyboard.set_focus(state, surface.clone(), serial);

    let window = surface.as_ref().and_then(|target| {
        state
            .workspace
            .all()
            .find(|window| window.wl_surface() == target)
            .cloned()
    });

    match window {
        Some(window) => ipc_bridge::broadcast_focus(state, &window),
        None => ipc_bridge::broadcast_focus_cleared(state),
    }
}

/// 把焦点给当前工作区最上层的窗口
pub fn focus_visible_window(state: &mut AosState) {
    let surface = state
        .workspace
        .focused_candidate()
        .map(|window| window.wl_surface().clone());
    focus_surface(state, surface);
}

/// 处理一次键盘事件
pub fn on_key(state: &mut AosState, keycode: Keycode, key_state: KeyState, time: u32) {
    let serial = state.next_serial();
    let keyboard = state.keyboard.clone();

    keyboard.input::<(), _>(
        state,
        keycode,
        key_state,
        serial,
        time,
        |data, modifiers, sym| match keybindings::resolve(modifiers, sym.modified_sym()) {
            Some(action) => {
                apply_action(data, action);
                FilterResult::Intercept(())
            }
            None => FilterResult::Forward,
        },
    );
}

/// 执行快捷键动作
pub fn apply_action(state: &mut AosState, action: Action) {
    match action {
        Action::SwitchWorkspace(index) => {
            if state.workspace.set_current(index) {
                ipc_bridge::broadcast_workspace(state);
                focus_visible_window(state);
            }
        }
        Action::CloseWindow => {
            if let Some(window) = focused_window(state) {
                window.surface.send_close();
            }
        }
        Action::ToggleLauncher => ipc_bridge::broadcast_launcher(state, true),
        Action::Lock => ipc_bridge::broadcast_locked(state),
        Action::CycleFocus => cycle_focus(state),
    }
}

/// 指针移动：layer surface 优先，其次窗口
pub fn on_pointer_motion(state: &mut AosState, location: Point<f64, Logical>) {
    let serial = state.next_serial();
    let time = state.elapsed_ms();
    let pointer = state.pointer.clone();

    // 顶栏等 layer surface 位于合成层最上方，先做命中
    if let Some(surface) = layer_at(state, location) {
        let event = MotionEvent {
            location,
            serial,
            time,
        };
        pointer.motion(state, Some((surface, location)), &event);
        return;
    }

    let hit = hit_test(state, location);
    let focus = hit.map(|(window, rect)| {
        let local = Point::from((
            location.x - rect.loc.x as f64,
            location.y - rect.loc.y as f64,
        ));
        (window.wl_surface().clone(), local)
    });

    let event = MotionEvent {
        location,
        serial,
        time,
    };
    pointer.motion(state, focus, &event);
}

/// 找出该坐标下的 layer surface；C0 的 layer 都从 (0,0) 开始
fn layer_at(state: &AosState, location: Point<f64, Logical>) -> Option<WlSurface> {
    state
        .layer_surfaces
        .iter()
        .find(|layer| {
            let size = layer.current_state().size.unwrap_or_default();
            location.x >= 0.0
                && location.y >= 0.0
                && location.x < size.w as f64
                && location.y < size.h as f64
        })
        .map(|layer| layer.wl_surface().clone())
}

/// 指针按键
pub fn on_pointer_button(state: &mut AosState, button: u32, button_state: ButtonState) {
    let serial = state.next_serial();
    let time = state.elapsed_ms();
    let pointer = state.pointer.clone();
    let event = ButtonEvent {
        serial,
        time,
        button,
        state: button_state,
    };
    pointer.button(state, &event);
}

fn focused_window(state: &AosState) -> Option<Window> {
    let keyboard = state.keyboard.clone();
    let focused = keyboard.current_focus();
    focused.and_then(|surface| {
        state
            .workspace
            .all()
            .find(|window| window.wl_surface() == &surface)
            .cloned()
    })
}

fn cycle_focus(state: &mut AosState) {
    let visible: Vec<Window> = state.workspace.visible().cloned().collect();
    if visible.len() < 2 {
        return;
    }
    let current = focused_window(state)
        .and_then(|focused| visible.iter().position(|window| window.id == focused.id));
    let next = current.map_or(0, |index| (index + 1) % visible.len());
    focus_surface(state, Some(visible[next].wl_surface().clone()));
}

fn hit_test(state: &AosState, location: Point<f64, Logical>) -> Option<(Window, Rectangle<i32, Logical>)> {
    let area = usable_area(state);
    state
        .workspace
        .arrange(area)
        .into_iter()
        .rev()
        .find(|(_window, rect)| {
            location.x >= rect.loc.x as f64
                && location.x < (rect.loc.x + rect.size.w) as f64
                && location.y >= rect.loc.y as f64
                && location.y < (rect.loc.y + rect.size.h) as f64
        })
}
