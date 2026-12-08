//! 输入路由与焦点管理
//!
//! 焦点唯一由合成器决定：会话锁 > 独占 layer surface > 普通窗口。
//! 窗口布局语义按 Omarchy：平铺 / 浮动 / 全屏，Super 组合键前置拦截。

use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
    KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
};
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::input::keyboard::{
    FilterResult, KeyboardTarget, Keycode, KeysymHandle, ModifiersState,
};
use smithay::input::pointer::{AxisFrame, ButtonEvent, MotionEvent};
use smithay::input::Seat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{IsAlive, Logical, Point, Rectangle, Serial};
use smithay::wayland::compositor::{with_states, SurfaceAttributes};
use smithay::wayland::input_method::PopupSurface;
use smithay::wayland::selection::data_device::set_data_device_focus;
use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};
use smithay::wayland::text_input::TextInputSeat;
use smithay::xwayland::xwm::X11Surface;

use crate::ipc_bridge;
use crate::keybindings::{self, Action};
use crate::launch;
use crate::state::{AosState, WorkspaceAnim, LAYER_ORDER};
use crate::workspace::{Window, WORKSPACE_COUNT};

/// 某个输出的布局可用区域（已扣除顶栏、左右 HUD 与底部键盘的独占区）
///
/// 独占区来自各 layer surface 的 `exclusive_zone`，坐标在虚拟桌面空间。
pub fn usable_area(state: &AosState, output: &str) -> Rectangle<i32, Logical> {
    let rect = state
        .output_rect(output)
        .unwrap_or_else(|| Rectangle::new(Point::from((0, 0)), state.logical_output_size()));
    let insets = state.effective_insets(output);
    let width = (rect.size.w - insets.left - insets.right).max(1);
    let height = (rect.size.h - insets.top - insets.bottom).max(1);
    Rectangle::new(
        Point::from((rect.loc.x + insets.left, rect.loc.y + insets.top)),
        smithay::utils::Size::from((width, height)),
    )
}

/// 把剪贴板选择同步给新的键盘焦点客户端
///
/// Smithay 只向「当前获得键盘焦点的客户端」发送 `wl_data_device.selection`，
/// 不跟着焦点刷新的话，客户端永远收不到别人的复制内容。
fn sync_clipboard_focus(state: &mut AosState, surface: Option<&WlSurface>) {
    let client = surface.and_then(|surface| state.display_handle.get_client(surface.id()).ok());
    let seat = state.seat.clone();
    set_data_device_focus(&state.display_handle, &seat, client);
}

/// 某个 surface 在虚拟桌面中的矩形（窗口 / layer / 锁屏）
///
/// 输入法协议要求合成器告诉 fcitx5 光标所在 surface 的位置，
/// 用于把候选窗放到正确位置。
pub fn surface_rect(state: &AosState, surface: &WlSurface) -> Option<Rectangle<i32, Logical>> {
    for entry in &state.outputs {
        let area = usable_area(state, &entry.name);
        if let Some((_, rect)) = state
            .workspace
            .arrange(&entry.name, area)
            .into_iter()
            .find(|(window, _)| window.wl_surface() == surface)
        {
            return Some(rect);
        }
    }
    for layer in &state.layer_surfaces {
        if layer.surface.wl_surface() == surface {
            let origin = state.layer_origin(&layer.surface);
            let size = state.layer_configure_size(&layer.surface);
            return Some(Rectangle::new(origin, size));
        }
    }
    for lock in &state.lock_surfaces {
        if lock.surface.wl_surface() == surface {
            return state.output_rect(&lock.output);
        }
    }
    None
}

/// 候选窗在虚拟桌面中的左上角
pub fn popup_origin(popup: &PopupSurface) -> Option<Point<i32, Logical>> {
    let parent = popup.get_parent()?;
    let offset = popup.location();
    Some(Point::from((
        parent.location.loc.x + offset.x,
        parent.location.loc.y + offset.y,
    )))
}

/// 指针是否落在候选窗内；命中时返回候选窗与它的原点
fn ime_at(
    state: &AosState,
    location: Point<f64, Logical>,
) -> Option<(WlSurface, Point<i32, Logical>)> {
    let popup = state.ime_popup.as_ref()?;
    if !popup.alive() {
        return None;
    }
    let origin = popup_origin(popup)?;
    let size = with_renderer_surface_state(popup.wl_surface(), |surface| surface.surface_size())
        .flatten()?;
    let local_x = location.x - origin.x as f64;
    let local_y = location.y - origin.y as f64;
    if local_x < 0.0 || local_y < 0.0 || local_x >= size.w as f64 || local_y >= size.h as f64 {
        return None;
    }
    Some((popup.wl_surface().clone(), origin))
}

/// 键盘焦点目标：原生 Wayland surface 或 XWayland 窗口
///
/// `X11Surface` 的 `KeyboardTarget` 实现会设置 X11 输入焦点，并转发给
/// xwayland-shell 关联的 `wl_surface`；因此统一包一层即可复用 Seat 逻辑。
#[derive(Debug, Clone, PartialEq)]
pub enum FocusTarget {
    Wayland(WlSurface),
    X11(X11Surface),
}

impl FocusTarget {
    pub fn wl_surface(&self) -> Option<WlSurface> {
        match self {
            Self::Wayland(surface) => Some(surface.clone()),
            Self::X11(surface) => surface.wl_surface(),
        }
    }
}

impl IsAlive for FocusTarget {
    fn alive(&self) -> bool {
        match self {
            Self::Wayland(surface) => surface.alive(),
            Self::X11(surface) => surface.alive(),
        }
    }
}

impl smithay::wayland::seat::WaylandFocus for FocusTarget {
    fn wl_surface(&self) -> Option<std::borrow::Cow<'_, WlSurface>> {
        FocusTarget::wl_surface(self).map(std::borrow::Cow::Owned)
    }
}

impl KeyboardTarget<AosState> for FocusTarget {
    fn enter(
        &self,
        seat: &Seat<AosState>,
        data: &mut AosState,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        match self {
            Self::Wayland(surface) => KeyboardTarget::enter(surface, seat, data, keys, serial),
            Self::X11(surface) => KeyboardTarget::enter(surface, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<AosState>, data: &mut AosState, serial: Serial) {
        match self {
            Self::Wayland(surface) => KeyboardTarget::leave(surface, seat, data, serial),
            Self::X11(surface) => KeyboardTarget::leave(surface, seat, data, serial),
        }
    }

    fn key(
        &self,
        seat: &Seat<AosState>,
        data: &mut AosState,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: u32,
    ) {
        match self {
            Self::Wayland(surface) => {
                KeyboardTarget::key(surface, seat, data, key, state, serial, time)
            }
            Self::X11(surface) => {
                KeyboardTarget::key(surface, seat, data, key, state, serial, time)
            }
        }
    }

    fn modifiers(
        &self,
        seat: &Seat<AosState>,
        data: &mut AosState,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        match self {
            Self::Wayland(surface) => {
                KeyboardTarget::modifiers(surface, seat, data, modifiers, serial)
            }
            Self::X11(surface) => KeyboardTarget::modifiers(surface, seat, data, modifiers, serial),
        }
    }
}

/// 只切换键盘与文本输入焦点，不广播焦点窗口
fn set_keyboard_focus(state: &mut AosState, target: Option<FocusTarget>) {
    let serial = state.next_serial();
    let keyboard = state.keyboard.clone();
    keyboard.set_focus(state, target.clone(), serial);
    let wl_surface = target.as_ref().and_then(FocusTarget::wl_surface);
    sync_clipboard_focus(state, wl_surface.as_ref());

    // 文本输入焦点必须与键盘焦点同步：先给旧客户端发 leave，
    // 再记录新焦点并给新客户端发 enter，fcitx5 才能拿到光标矩形。
    // 客户端收到 leave 后会发送 disable，fcitx5 随之释放键盘 grab。
    let text_input = state.seat.text_input();
    text_input.leave();
    text_input.set_focus(wl_surface.clone());
    if wl_surface.is_some() {
        text_input.enter();
    }
}

/// 把键盘焦点交给 layer surface（OnDemand 侧坞）。
///
/// 不广播「焦点窗口已清空」，顶栏继续显示最近的普通窗口。
pub fn focus_layer_surface(state: &mut AosState, surface: WlSurface) {
    set_keyboard_focus(state, Some(FocusTarget::Wayland(surface)));
}

/// 设置键盘焦点
pub fn focus_surface(state: &mut AosState, surface: Option<WlSurface>) {
    focus_target(state, surface.map(FocusTarget::Wayland));
}

/// 把焦点交给一个工作区窗口（Wayland 或 XWayland）
pub fn focus_window(state: &mut AosState, window: &Window) {
    // 聚焦即置顶，避免窗口被压在别的窗口下面
    state.workspace.raise(window.id);
    focus_target(state, Some(window.focus_target()));
}

/// 显示并聚焦窗口：在其他工作区时先切过去
pub fn reveal_window(state: &mut AosState, window: &Window) {
    if window.workspace != state.workspace.current() {
        switch_workspace(state, window.workspace);
    } else if !state.workspace.drawer_open(window.workspace) {
        // 空闲收起后再次点标签：把抽屉重新滑出来
        state.workspace.expand(window.workspace);
        relayout(state);
        ipc_bridge::broadcast_surface_list(state);
    }
    focus_window(state, window);
}

/// 设置键盘焦点并广播焦点窗口
pub fn focus_target(state: &mut AosState, target: Option<FocusTarget>) {
    set_keyboard_focus(state, target.clone());

    let window = target.as_ref().and_then(|target| {
        let wl_surface = target.wl_surface()?;
        state
            .workspace
            .all()
            .find(|window| window.wl_surface() == &wl_surface)
            .cloned()
    });

    match window {
        Some(window) => {
            state.last_focused_window = Some(window.id);
            ipc_bridge::broadcast_focus(state, &window);
        }
        None => ipc_bridge::broadcast_focus_cleared(state),
    }
}

/// 把焦点给当前工作区最上层的窗口
pub fn focus_visible_window(state: &mut AosState) {
    let window = state.workspace.focused_candidate().cloned();
    match window {
        Some(window) => focus_window(state, &window),
        None => focus_target(state, None),
    }
}

/// 处理一次键盘事件
///
/// 锁定后不再解析快捷键，所有按键都发给锁屏 surface。
pub fn on_key(state: &mut AosState, keycode: Keycode, key_state: KeyState, time: u32) {
    let serial = state.next_serial();
    let keyboard = state.keyboard.clone();

    if state.locked {
        keyboard.input::<(), _>(state, keycode, key_state, serial, time, |_, _, _| {
            FilterResult::Forward
        });
        return;
    }

    keyboard.input::<(), _>(
        state,
        keycode,
        key_state,
        serial,
        time,
        |data, modifiers, sym| match keybindings::resolve(modifiers, sym.modified_sym()) {
            Some(action) => {
                // 按下与松开都会经过过滤器，只在按下时执行一次
                if key_state == KeyState::Pressed {
                    apply_action(data, action);
                }
                FilterResult::Intercept(())
            }
            None => FilterResult::Forward,
        },
    );
}

/// 执行快捷键动作
pub fn apply_action(state: &mut AosState, action: Action) {
    match action {
        Action::SwitchWorkspace(index) => switch_workspace(state, index),
        Action::MoveWindowToWorkspace(index) => {
            let Some(window) = focused_window(state) else {
                return;
            };
            if state.workspace.move_to_workspace(window.id, index) {
                ipc_bridge::broadcast_surface_list(state);
                focus_visible_window(state);
                relayout(state);
            }
        }
        Action::NextWorkspace => step_workspace(state, 1),
        Action::PrevWorkspace => step_workspace(state, -1),
        Action::FocusNeighbor(direction) => {
            let Some(window) = focused_window(state) else {
                return;
            };
            if let Some(neighbor) = state.workspace.neighbor(window.id, direction) {
                focus_window(state, &neighbor);
            }
        }
        Action::SwapWindow(direction) => {
            let Some(window) = focused_window(state) else {
                return;
            };
            if state.workspace.swap(window.id, direction) {
                relayout(state);
            }
        }
        Action::CycleFocus(forward) => cycle_focus(state, forward),
        Action::CloseWindow => {
            if let Some(window) = focused_window(state) {
                window.surface.send_close();
            }
        }
        Action::CloseAllWindows => {
            let surfaces: Vec<_> = state
                .workspace
                .visible()
                .map(|window| window.surface.clone())
                .collect();
            for surface in surfaces {
                surface.send_close();
            }
        }
        Action::ToggleFloating => {
            let Some(window) = focused_window(state) else {
                return;
            };
            if let Some(floating) = state.workspace.toggle_floating(window.id) {
                tracing::info!(id = window.id, floating, "切换浮动");
                sync_window_state(state, window.id);
                relayout(state);
            }
        }
        Action::ToggleFullscreen => {
            let Some(window) = focused_window(state) else {
                return;
            };
            if let Some(fullscreen) = state.workspace.toggle_fullscreen(window.id) {
                tracing::info!(id = window.id, fullscreen, "切换全屏");
                sync_window_state(state, window.id);
                relayout(state);
                // 全屏窗口出现 / 消失立即更新生效的勿扰值
                ipc_bridge::broadcast_dnd(state);
            }
        }
        Action::ToggleLauncher => launch::toggle_launcher(state),
        Action::ToggleAgentPanel => launch::toggle_agent_panel(state),
        Action::PresentFile => launch::toggle_present(state, "file"),
        Action::PresentMedia => launch::toggle_present(state, "media"),
        Action::SpawnTerminal => spawn_terminal(),
        Action::Lock => launch::spawn_lock(state),
        Action::ToggleTheme => ipc_bridge::toggle_theme(state),
        Action::ThemePicker => launch::toggle_theme_picker(state),
        Action::ToggleInput => crate::locale::toggle(state),
        Action::CaptureMenu => launch::spawn_capture(state, &[]),
        Action::CaptureFullscreen => launch::spawn_capture(state, &["--full"]),
        Action::ClipboardPanel => launch::spawn_clipboard(state),
        Action::ControlCenter => launch::toggle_control_center(state),
        Action::Glance => launch::toggle_glance(state),
        Action::AgentConsole => launch::toggle_agent_console(state),
        Action::ToggleDnd => ipc_bridge::toggle_dnd(state),
        Action::Menu => launch::toggle_menu(state),
        Action::QuakeConsole => launch::toggle_quake(state),
        Action::LatestNotification => ipc_bridge::invoke_latest_notification(state),
        Action::VoiceInput => start_voice_input(state),
    }
}

/// 唤起一次语音输入：常驻的 `aos-voiced` 录音、识别并直接提问
fn start_voice_input(state: &mut AosState) {
    state.ipc.broadcast(&aos_ipc::Event::VoiceListen { seconds: 6 });
}

/// 指针移动：layer surface 优先，其次窗口
pub fn on_pointer_motion(state: &mut AosState, location: Point<f64, Logical>) {
    // 锁定后屏蔽锁屏以下内容的指针输入
    if state.locked {
        return;
    }
    state.pointer_location = location;
    tracing::debug!(x = location.x, y = location.y, "指针移动");
    let serial = state.next_serial();
    let time = state.elapsed_ms();
    let pointer = state.pointer.clone();

    // 输入法候选窗在所有 layer 之上，先做命中，允许点选候选词
    if let Some((surface, origin)) = ime_at(state, location) {
        let surface_origin = Point::from((origin.x as f64, origin.y as f64));
        let event = MotionEvent {
            location,
            serial,
            time,
        };
        pointer.motion(state, Some((surface, surface_origin)), &event);
        pointer.frame(state);
        return;
    }

    // 顶栏等 layer surface 位于合成层最上方，先做命中
    if let Some((surface, origin)) = layer_at(state, location) {
        tracing::debug!(x = location.x, y = location.y, "指针命中 layer surface");
        // Smithay 需要的是 surface 原点（全局坐标），它会把指针位置换算成 surface 局部坐标
        let surface_origin = Point::from((origin.x as f64, origin.y as f64));
        let event = MotionEvent {
            location,
            serial,
            time,
        };
        pointer.motion(state, Some((surface, surface_origin)), &event);
        pointer.frame(state);
        return;
    }

    let hit = hit_test(state, location);
    let focus = hit.map(|(window, rect)| {
        let surface_origin = Point::from((rect.loc.x as f64, rect.loc.y as f64));
        (window.wl_surface().clone(), surface_origin)
    });

    let event = MotionEvent {
        location,
        serial,
        time,
    };
    pointer.motion(state, focus, &event);
    pointer.frame(state);
}

/// 找出该坐标下的 layer surface（按层序从高到低，位置由 anchor 决定）
///
/// 全屏透明 overlay（通知层）把输入区域设成空，这里据此实现点击穿透。
/// 第二屏上的顶栏 / 侧轨是主屏那张 surface 的镜像（见 `render::mirrored_layer`），
/// 命中位置要按「镜像后的虚拟坐标」计算，客户端才会收到正确的局部坐标。
fn layer_at(
    state: &AosState,
    location: Point<f64, Logical>,
) -> Option<(WlSurface, Point<i32, Logical>)> {
    // 从最高的 overlay 往 background 命中，同层内后创建的在上
    let mut order: Vec<Layer> = LAYER_ORDER.to_vec();
    order.reverse();
    let output = state.output_at(location).map(|entry| entry.name.clone());
    let primary = state.primary_name();
    let primary_origin = primary
        .as_deref()
        .and_then(|name| state.output_rect(name))
        .map(|rect| rect.loc);
    let output_origin = output
        .as_deref()
        .and_then(|name| state.output_rect(name))
        .map(|rect| rect.loc);
    let mirror = output.as_deref() != primary.as_deref();

    for layer in order {
        let hit = state
            .layer_surfaces
            .iter()
            .rev()
            .filter(|entry| entry.layer == layer)
            .find_map(|entry| {
                let surface = &entry.surface;
                let bound = state.layer_output(surface);
                let origin = state.layer_origin(surface);
                let hit_origin = if bound == output {
                    Some(origin)
                } else if let (true, true, Some(primary_origin), Some(output_origin)) = (
                    mirror,
                    crate::render::mirrored_layer(layer),
                    primary_origin,
                    output_origin,
                ) {
                    if bound != primary {
                        return None;
                    }
                    Some(Point::from((
                        output_origin.x + origin.x - primary_origin.x,
                        output_origin.y + origin.y - primary_origin.y,
                    )))
                } else {
                    None
                }?;

                // 客户端可能还没有提交 buffer，不能用 wl_surface 的 current size，
                // 必须用合成器下发的 configure 尺寸做命中
                let size = state.layer_configure_size(surface);
                let local_x = location.x - hit_origin.x as f64;
                let local_y = location.y - hit_origin.y as f64;
                if local_x < 0.0
                    || local_y < 0.0
                    || local_x >= size.w as f64
                    || local_y >= size.h as f64
                {
                    return None;
                }

                let region = with_states(surface.wl_surface(), |states| {
                    states
                        .cached_state
                        .get::<SurfaceAttributes>()
                        .current()
                        .input_region
                        .clone()
                });
                match region {
                    None => Some((surface.wl_surface().clone(), hit_origin)),
                    Some(region) => {
                        let point = Point::<i32, Logical>::from((local_x as i32, local_y as i32));
                        region
                            .contains(point)
                            .then(|| (surface.wl_surface().clone(), hit_origin))
                    }
                }
            });
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// layer surface 的键盘交互模式
fn layer_interactivity(state: &AosState, surface: &WlSurface) -> Option<KeyboardInteractivity> {
    state
        .layer_surfaces
        .iter()
        .find(|entry| entry.surface.wl_surface() == surface)
        .map(|entry| {
            with_states(entry.surface.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<smithay::wayland::shell::wlr_layer::LayerSurfaceCachedState>()
                    .current()
                    .keyboard_interactivity
            })
        })
}

/// 指针按键；按下时把焦点交给命中的窗口，并按 Omarchy 的点击聚焦语义抬升
pub fn on_pointer_button(state: &mut AosState, button: u32, button_state: ButtonState) {
    if state.locked {
        return;
    }
    let serial = state.next_serial();
    let time = state.elapsed_ms();
    let pointer = state.pointer.clone();
    let event = ButtonEvent {
        serial,
        time,
        button,
        state: button_state,
    };

    if button_state == ButtonState::Pressed {
        let location = state.pointer_location;
        // 点候选窗时只转发按键，不改变窗口焦点
        if ime_at(state, location).is_none() {
            match layer_at(state, location) {
                // 非模态侧坞：点击才拿到键盘，不改变普通窗口的焦点记录
                Some((surface, _))
                    if layer_interactivity(state, &surface)
                        == Some(KeyboardInteractivity::OnDemand) =>
                {
                    focus_layer_surface(state, surface);
                }
                Some(_) => {}
                None => {
                    if let Some((window, _)) = hit_test(state, location) {
                        state.workspace.raise(window.id);
                        focus_window(state, &window);
                    }
                }
            }
        }
    }

    pointer.button(state, &event);
    pointer.frame(state);
}

/// 指针滚轮：Super+滚轮切换工作区，其余转发给客户端
pub fn on_pointer_axis(state: &mut AosState, horizontal: f64, vertical: f64) {
    if state.locked {
        return;
    }
    if horizontal.abs() < f64::EPSILON && vertical.abs() < f64::EPSILON {
        return;
    }
    if state.keyboard.modifier_state().logo {
        let amount = if vertical.abs() > f64::EPSILON {
            vertical
        } else {
            horizontal
        };
        step_workspace(state, if amount > 0.0 { 1 } else { -1 });
        return;
    }

    let time = state.elapsed_ms();
    let pointer = state.pointer.clone();
    let mut frame = AxisFrame::new(time).source(AxisSource::Wheel);
    if vertical.abs() > f64::EPSILON {
        frame = frame.value(Axis::Vertical, vertical);
    }
    if horizontal.abs() > f64::EPSILON {
        frame = frame.value(Axis::Horizontal, horizontal);
    }
    pointer.axis(state, frame);
    pointer.frame(state);
}

/// 把任意后端（winit / libinput）的原始输入翻译成合成器动作
pub fn handle_input_event<B: InputBackend>(state: &mut AosState, input: InputEvent<B>) {
    // 有输入就重置空闲计时；锁屏界面上的操作同样算活动
    state.last_input = std::time::Instant::now();
    let seat = state.seat.clone();
    if let Some(notifier) = state.idle_notifier.as_mut() {
        notifier.notify_activity(&seat);
    }

    match input {
        InputEvent::Keyboard { event } => {
            on_key(state, event.key_code(), event.state(), event.time_msec());
        }
        InputEvent::PointerMotionAbsolute { event, .. } => {
            // 绝对设备（VNC 的 Virtio Tablet 等）上报的是设备原始坐标，
            // 必须按虚拟桌面尺寸做一次 libinput 校准换算，否则会得到上万的值
            let bounds = state.virtual_bounds();
            let position = Point::from((
                event.x_transformed(bounds.w.max(1)),
                event.y_transformed(bounds.h.max(1)),
            ));
            on_pointer_motion(state, position);
        }
        InputEvent::PointerMotion { event } => {
            // 相对位移是设备原始计数（物理尺度），换算成逻辑坐标要除以缩放倍数，
            // 否则高 DPI 下同样的手部移动会让指针跑得更远
            let scale = state.primary_scale();
            let delta = event.delta();
            let mut location = state.pointer_location;
            location.x += delta.x / scale;
            location.y += delta.y / scale;
            clamp_to_desktop(state, &mut location);
            on_pointer_motion(state, location);
        }
        InputEvent::PointerButton { event, .. } => {
            on_pointer_button(state, event.button_code(), event.state());
        }
        InputEvent::PointerAxis { event } => {
            let horizontal = event.amount(Axis::Horizontal).unwrap_or(0.0);
            let vertical = event.amount(Axis::Vertical).unwrap_or(0.0);
            on_pointer_axis(state, horizontal, vertical);
        }
        _ => {}
    }
}

/// 新接入的输入设备按桌面习惯配置一次。
///
/// libinput 默认关闭 tap-to-click：笔记本上轻点触摸板不会产生点击，只能用力按下去，
/// 体感就是“鼠标不好用”。这里对触摸板打开轻点与轻点拖动、滚动改为自然方向、
/// 指针加速调低一点。鼠标等非触摸板设备上 `config_tap_set_enabled` 会返回不支持，
/// 据此跳过，不动滚轮方向。
pub fn configure_device(device: &mut input::Device) {
    if device.config_tap_set_enabled(true).is_err() {
        return;
    }
    let _ = device.config_tap_set_drag_enabled(true);
    let _ = device.config_scroll_set_natural_scroll_enabled(true);
    let _ = device.config_accel_set_speed(0.3);
    tracing::info!("触摸板已启用轻点点击与自然滚动");
}

/// 相对移动后把光标约束到虚拟桌面范围内
fn clamp_to_desktop(state: &AosState, location: &mut Point<f64, Logical>) {
    let bounds = state.virtual_bounds();
    let width = (bounds.w.max(1) - 1) as f64;
    let height = (bounds.h.max(1) - 1) as f64;
    location.x = location.x.clamp(0.0, width);
    location.y = location.y.clamp(0.0, height);
}

fn focused_window(state: &AosState) -> Option<Window> {
    let keyboard = state.keyboard.clone();
    let focused = keyboard.current_focus();
    focused
        .and_then(|target| target.wl_surface())
        .and_then(|surface| {
            state
                .workspace
                .all()
                .find(|window| window.wl_surface() == &surface)
                .cloned()
        })
}

fn step_workspace(state: &mut AosState, delta: i32) {
    let count = WORKSPACE_COUNT as i32;
    let next = (state.workspace.current() as i32 + delta).rem_euclid(count) as usize;
    switch_workspace(state, next);
}

/// 切换工作区并启动滑动动画
fn switch_workspace(state: &mut AosState, index: usize) {
    let from = state.workspace.current();
    if !state.workspace.set_current(index) {
        // 再点当前标签：窗口收起 / 展开（浏览器同样适用）
        if state.workspace.has_windows(index) {
            if state.workspace.drawer_open(index) {
                state.workspace.collapse(index);
            } else {
                state.workspace.expand(index);
            }
            focus_visible_window(state);
            relayout(state);
            ipc_bridge::broadcast_surface_list(state);
        }
        return;
    }
    // 切回工作区时自动展开上次收起的窗口
    state.workspace.expand(index);
    state.workspace_anim = Some(WorkspaceAnim::new(from, index));
    ipc_bridge::broadcast_workspace(state);
    focus_visible_window(state);
    relayout(state);
}

/// 三分钟无输入就收起当前工作区的窗口，回到星图
pub fn tick_idle_drawers(state: &mut AosState) {
    const IDLE: std::time::Duration = std::time::Duration::from_secs(180);
    if state.last_input.elapsed() < IDLE {
        return;
    }
    let current = state.workspace.current();
    if !state.workspace.collapse(current) {
        return;
    }
    // 抽屉 / 浏览器都退回主桌面（星图）；不用 switch_workspace，
    // 否则会把主桌面里刚收起的窗口又展开
    if current != 0 {
        state.workspace.set_current(0);
        state.workspace_anim = Some(WorkspaceAnim::new(current, 0));
        ipc_bridge::broadcast_workspace(state);
    }
    focus_visible_window(state);
    relayout(state);
    ipc_bridge::broadcast_surface_list(state);
}

fn cycle_focus(state: &mut AosState, forward: bool) {
    let visible: Vec<Window> = state.workspace.visible().cloned().collect();
    if visible.len() < 2 {
        return;
    }
    let current = focused_window(state)
        .and_then(|focused| visible.iter().position(|window| window.id == focused.id));
    let next = match current {
        Some(index) if forward => (index + 1) % visible.len(),
        Some(index) => (index + visible.len() - 1) % visible.len(),
        None => 0,
    };
    focus_window(state, &visible[next].clone());
}

fn hit_test(
    state: &AosState,
    location: Point<f64, Logical>,
) -> Option<(Window, Rectangle<i32, Logical>)> {
    let output = state.output_at(location).map(|entry| entry.name.clone())?;
    let area = usable_area(state, &output);
    state
        .workspace
        .arrange(&output, area)
        .into_iter()
        .rev()
        .find(|(_window, rect)| {
            location.x >= rect.loc.x as f64
                && location.x < (rect.loc.x + rect.size.w) as f64
                && location.y >= rect.loc.y as f64
                && location.y < (rect.loc.y + rect.size.h) as f64
        })
}

/// 把布局结果写进每个窗口的 configure
///
/// 平铺与全屏窗口下发计算出的尺寸；浮动窗口只报告 Activated，尺寸由客户端决定。
pub fn relayout(state: &mut AosState) {
    let outputs: Vec<String> = state
        .outputs
        .iter()
        .map(|entry| entry.name.clone())
        .collect();
    let mut arranged = Vec::new();
    for output in outputs {
        arranged.extend(
            state
                .workspace
                .arrange(&output, usable_area(state, &output)),
        );
    }
    for (window, rect) in arranged {
        if window.floating {
            continue;
        }
        let Some(stored) = state.workspace.get(window.id) else {
            continue;
        };
        if stored.last_size == Some(rect.size) && !window.fullscreen {
            continue;
        }
        let surface = stored.clone();
        surface.configure(rect.size, window.fullscreen);
        state.workspace.set_configured_size(window.id, rect.size);
    }
}

/// 只同步 xdg 状态，不改尺寸
fn sync_window_state(state: &mut AosState, id: u32) {
    let Some(window) = state.workspace.get(id).cloned() else {
        return;
    };
    window.sync_state(window.fullscreen);
}

/// 启动终端，命令可通过 `AOS_TERMINAL` 覆盖
fn spawn_terminal() {
    let command = std::env::var("AOS_TERMINAL").unwrap_or_else(|_| "foot".to_string());
    match std::process::Command::new(&command).spawn() {
        Ok(_) => tracing::info!(terminal = %command, "启动终端"),
        Err(error) => tracing::warn!(terminal = %command, %error, "启动终端失败"),
    }
}

/// 把可打印字符映射为 US 布局的 evdev 键码，并标记是否需要 Shift
///
/// 合成器的默认 keymap 是 us（`AosState::new` 里 `add_keyboard(Default::default())`），
/// 因此屏幕键盘只按这一套布局翻译，不做 xkb 反查。
fn char_key(c: char) -> Option<(u32, bool)> {
    let mapped = match c {
        '1' => (2, false),
        '2' => (3, false),
        '3' => (4, false),
        '4' => (5, false),
        '5' => (6, false),
        '6' => (7, false),
        '7' => (8, false),
        '8' => (9, false),
        '9' => (10, false),
        '0' => (11, false),
        '-' => (12, false),
        '=' => (13, false),
        '`' => (41, false),
        '[' => (26, false),
        ']' => (27, false),
        '\\' => (43, false),
        ';' => (39, false),
        '\'' => (40, false),
        ',' => (51, false),
        '.' => (52, false),
        '/' => (53, false),
        '!' => (2, true),
        '@' => (3, true),
        '#' => (4, true),
        '$' => (5, true),
        '%' => (6, true),
        '^' => (7, true),
        '&' => (8, true),
        '*' => (9, true),
        '(' => (10, true),
        ')' => (11, true),
        '_' => (12, true),
        '+' => (13, true),
        '~' => (41, true),
        '{' => (26, true),
        '}' => (27, true),
        '|' => (43, true),
        ':' => (39, true),
        '"' => (40, true),
        '<' => (51, true),
        '>' => (52, true),
        '?' => (53, true),
        'a'..='z' => (letter_key(c), false),
        'A'..='Z' => (letter_key(c.to_ascii_lowercase()), true),
        _ => return None,
    };
    Some(mapped)
}

/// 小写字母 → evdev 键码（US 布局，字母键码不连续）
fn letter_key(c: char) -> u32 {
    match c {
        'q' => 16,
        'w' => 17,
        'e' => 18,
        'r' => 19,
        't' => 20,
        'y' => 21,
        'u' => 22,
        'i' => 23,
        'o' => 24,
        'p' => 25,
        'a' => 30,
        's' => 31,
        'd' => 32,
        'f' => 33,
        'g' => 34,
        'h' => 35,
        'j' => 36,
        'k' => 37,
        'l' => 38,
        'z' => 44,
        'x' => 45,
        'c' => 46,
        'v' => 47,
        'b' => 48,
        'n' => 49,
        'm' => 50,
        _ => 0,
    }
}

/// 特殊键名 → evdev 键码
fn named_key(name: &str) -> Option<u32> {
    let code = match name {
        "ESC" => 1,
        "BACK" => 14,
        "TAB" => 15,
        "ENTER" => 28,
        "CTRL" => 29,
        "SHIFT" => 42,
        "ALT" => 56,
        "SPACE" => 57,
        "CAPS" => 58,
        "HOME" => 102,
        "UP" => 103,
        "PGUP" => 104,
        "LEFT" => 105,
        "RIGHT" => 106,
        "END" => 107,
        "DOWN" => 108,
        "PGDN" => 109,
        "DEL" => 111,
        "SUPER" => 125,
        _ => return None,
    };
    Some(code)
}

/// 向焦点 surface 注入一次按键（键盘事件走真实 xkb 状态机）
fn send_key(state: &mut AosState, code: u32, pressed: bool) {
    let serial = state.next_serial();
    let time = state.elapsed_ms();
    let key_state = if pressed {
        KeyState::Pressed
    } else {
        KeyState::Released
    };
    state.keyboard.clone().input::<(), _>(
        state,
        Keycode::new(code + 8),
        key_state,
        serial,
        time,
        |_, _, _| FilterResult::Forward,
    );
}

/// 按下并释放一个键
fn tap_key(state: &mut AosState, code: u32) {
    send_key(state, code, true);
    send_key(state, code, false);
}

/// 注入屏幕键盘输入的可打印文本
pub fn inject_text(state: &mut AosState, text: &str) {
    if state.locked {
        return;
    }
    for c in text.chars() {
        if c == ' ' {
            tap_key(state, 57);
            continue;
        }
        let Some((code, shift)) = char_key(c) else {
            continue;
        };
        if shift {
            send_key(state, 42, true);
        }
        tap_key(state, code);
        if shift {
            send_key(state, 42, false);
        }
    }
}

/// 注入屏幕键盘的特殊键（回车、退格、方向等）
pub fn press_named(state: &mut AosState, name: &str) {
    if state.locked {
        return;
    }
    if let Some(code) = named_key(name) {
        tap_key(state, code);
    }
}
