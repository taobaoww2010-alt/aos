//! Wayland 协议 handler 实现
//!
//! 所有 `*Handler` trait 与对应的 `delegate_*!` 宏都集中在这里，
//! 避免协议样板分散到业务模块。

use std::os::unix::io::OwnedFd;

use smithay::backend::renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state};
use smithay::delegate_compositor;
use smithay::delegate_data_device;
use smithay::delegate_foreign_toplevel_list;
use smithay::delegate_fractional_scale;
use smithay::delegate_layer_shell;
use smithay::delegate_output;
use smithay::delegate_seat;
use smithay::delegate_session_lock;
use smithay::delegate_shm;
use smithay::delegate_xdg_shell;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_buffer;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Client;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Serial, Size};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    with_states, CompositorClientState, CompositorHandler, CompositorState,
};
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelListHandler, ForeignToplevelListState,
};
use smithay::wayland::fractional_scale::{with_fractional_scale, FractionalScaleHandler};
use smithay::wayland::output::OutputHandler;
use smithay::wayland::selection::data_device::{
    ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
};
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};
use smithay::wayland::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceCachedState,
    WlrLayerShellHandler, WlrLayerShellState,
};
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
};
use smithay::wayland::shm::{ShmHandler, ShmState};
use tracing::info;

use crate::ipc_bridge;
use crate::state::{AosState, ClientState};

impl BufferHandler for AosState {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

/// surface 是否已提交过内容（用于判断窗口是否已映射）
fn surface_has_buffer(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

impl ForeignToplevelListHandler for AosState {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_toplevel_list
    }
}

delegate_foreign_toplevel_list!(AosState);

/// 窗口标题或 app_id 变化后同步给 `ext-foreign-toplevel-list-v1`
fn sync_foreign_toplevel(state: &mut AosState, surface: &ToplevelSurface) {
    let Some(window) = state
        .workspace
        .all()
        .find(|window| window.wl_surface() == surface.wl_surface())
    else {
        return;
    };
    let (id, title, app_id) = (
        window.id,
        window.title().unwrap_or_default(),
        window.app_id().unwrap_or_default(),
    );
    if let Some(handle) = state.foreign_toplevels.get(&id) {
        handle.send_title(&title);
        handle.send_app_id(&app_id);
        handle.send_done();
    }
}

impl CompositorHandler for AosState {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().unwrap().compositor_state
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.configure_new_layer(surface);
        self.configure_fractional_scale(surface);

        // 窗口有首个 buffer 之后才给键盘焦点：
        // 未映射就发 keyboard.enter 会让 wl-copy 这类客户端在 roundtrip
        // 中提前销毁 popup surface，触发其 use-after-free。
        // 锁定或独占 layer 持有键盘时不抢焦点。
        if self.pending_focus.as_ref() == Some(&surface.id()) && surface_has_buffer(surface) {
            self.pending_focus = None;
            if !self.locked && self.exclusive_layer.is_none() {
                crate::input::focus_surface(self, Some(surface.clone()));
            }
        }
    }
}

impl XdgShellHandler for AosState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        surface.with_pending_state(|state| {
            state.states.set(
                smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Activated,
            );
        });
        surface.send_configure();

        // 窗口跟随创建时的指针所在输出
        let location = self.pointer_location;
        let output = self
            .output_at(location)
            .or_else(|| self.primary_output())
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let id = self.workspace.add(surface.clone(), output);
        info!(id, "新窗口");

        // 对外发布 toplevel，任务切换器据此列出窗口
        let (title, app_id) = self
            .workspace
            .get(id)
            .map(|window| {
                (
                    window.title().unwrap_or_default(),
                    window.app_id().unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let handle = self
            .foreign_toplevel_list
            .new_toplevel::<Self>(title, app_id);
        self.foreign_toplevels.insert(id, handle);

        ipc_bridge::broadcast_surface_list(self);
        // 焦点等首个 buffer 提交后再给（见 CompositorHandler::commit）
        self.pending_focus = Some(surface.wl_surface().id());
        crate::input::relayout(self);
    }

    fn new_popup(&mut self, _surface: PopupSurface, _positioner: PositionerState) {
        // C0 不实现弹出层定位，xdg-popup 由客户端自行管理生命周期
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: WlSeat, _serial: Serial) {}

    fn reposition_request(
        &mut self,
        _surface: PopupSurface,
        _positioner: PositionerState,
        _token: u32,
    ) {
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if self.pending_focus.as_ref() == Some(&surface.wl_surface().id()) {
            self.pending_focus = None;
        }
        if let Some(window) = self.workspace.remove(surface.wl_surface()) {
            info!(id = window.id, "窗口关闭");
            if let Some(handle) = self.foreign_toplevels.remove(&window.id) {
                self.foreign_toplevel_list.remove_toplevel(&handle);
            }
        }
        ipc_bridge::broadcast_surface_list(self);
        crate::input::focus_visible_window(self);
        crate::input::relayout(self);
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        sync_foreign_toplevel(self, &surface);
        ipc_bridge::broadcast_surface_list(self);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        sync_foreign_toplevel(self, &surface);
        ipc_bridge::broadcast_surface_list(self);
    }
}

impl WlrLayerShellHandler for AosState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        // 此时客户端还没调用 set_size，尺寸要等到首次 commit 才能确定
        let name = output
            .as_ref()
            .and_then(Output::from_resource)
            .map(|output| output.name())
            .or_else(|| self.primary_name());
        info!(namespace, ?layer, ?name, "新 layer surface");
        self.layer_surfaces.push(crate::state::LayerEntry {
            surface,
            layer,
            output: name,
        });
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let id = surface.wl_surface().id();
        self.configured_layers.remove(&id);
        self.layer_surfaces
            .retain(|entry| entry.surface.wl_surface() != surface.wl_surface());
        // 独占键盘的 overlay（启动器）消失后把焦点还给窗口
        if self.exclusive_layer == Some(id) {
            self.exclusive_layer = None;
            crate::input::focus_visible_window(self);
        }
    }
}

impl AosState {
    /// layer surface 首次 commit 后下发 configure
    ///
    /// 客户端在 `get_layer_surface` 之后才调用 `set_size`，因此只能在 commit 时
    /// 读取尺寸请求，不能放在 `new_layer_surface` 里。
    fn configure_new_layer(&mut self, surface: &WlSurface) {
        let id = surface.id();
        let Some(layer) = self
            .layer_surfaces
            .iter()
            .find(|entry| entry.surface.wl_surface() == surface)
            .map(|entry| entry.surface.clone())
        else {
            return;
        };
        if !self.configured_layers.insert(id.clone()) {
            return;
        }

        let size = self.layer_configure_size(&layer);
        layer.with_pending_state(|state| {
            state.size = Some(size);
        });
        layer.send_configure();
        info!(width = size.w, height = size.h, "下发 layer configure");

        // 独占键盘的 layer（启动器）在首次 configure 时接管焦点
        let interactivity = with_states(surface, |states| {
            states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .pending()
                .keyboard_interactivity
        });
        if interactivity == KeyboardInteractivity::Exclusive {
            self.exclusive_layer = Some(id.clone());
            info!(?id, "独占 layer 接管键盘");
            crate::input::focus_surface(self, Some(surface.clone()));
        }
    }
    /// 按客户端的尺寸请求补全 layer surface 的 configure 尺寸
    ///
    /// 客户端在首次 commit 前调用 set_size，此时值在 pending state 里；
    /// 为 0 的维度表示「铺满输出」。
    pub(crate) fn layer_configure_size(&self, surface: &LayerSurface) -> Size<i32, Logical> {
        let requested = with_states(surface.wl_surface(), |states| {
            states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .pending()
                .size
        });

        let available = self
            .layer_output(surface)
            .and_then(|name| self.output_rect(&name))
            .map(|rect| rect.size)
            .unwrap_or(self.logical_output_size());

        let width = if requested.w > 0 {
            requested.w
        } else {
            available.w
        };
        let height = if requested.h > 0 {
            requested.h
        } else {
            available.h
        };
        Size::from((width, height))
    }

    /// 对绑定了分数缩放的 surface 下发 1.0 的首选缩放
    ///
    /// C1 不做实际分数缩放渲染，只保证协议可用，客户端据此选择整数倍缓冲。
    fn configure_fractional_scale(&self, surface: &WlSurface) {
        if !self.configured_scales.contains(&surface.id()) {
            return;
        }
        with_states(surface, |states| {
            with_fractional_scale(states, |scale| scale.set_preferred_scale(1.0));
        });
    }

    /// layer surface 在虚拟桌面中的左上角坐标
    ///
    /// 相对所属输出摆放：右/下锚定且未同时锚定左/上时贴边。
    pub(crate) fn layer_origin(&self, layer: &LayerSurface) -> smithay::utils::Point<i32, Logical> {
        let state = layer.current_state();
        let size = state.size.unwrap_or_default();
        let anchor = with_states(layer.wl_surface(), |states| {
            states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .current()
                .anchor
        });
        let rect = self
            .layer_output(layer)
            .and_then(|name| self.output_rect(&name))
            .unwrap_or_else(|| {
                smithay::utils::Rectangle::new(
                    smithay::utils::Point::from((0, 0)),
                    self.logical_output_size(),
                )
            });
        let mut x = 0;
        let mut y = 0;
        if anchor.contains(Anchor::RIGHT) && !anchor.contains(Anchor::LEFT) {
            x = (rect.size.w - size.w).max(0);
        }
        if anchor.contains(Anchor::BOTTOM) && !anchor.contains(Anchor::TOP) {
            y = (rect.size.h - size.h).max(0);
        }
        smithay::utils::Point::from((rect.loc.x + x, rect.loc.y + y))
    }
}

impl ShmHandler for AosState {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl SeatHandler for AosState {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _seat: &Seat<Self>, _focused: Option<&WlSurface>) {}

    fn cursor_image(&mut self, _seat: &Seat<Self>, _image: CursorImageStatus) {}
}

impl SelectionHandler for AosState {
    type SelectionUserData = ();

    fn new_selection(
        &mut self,
        ty: smithay::wayland::selection::SelectionTarget,
        source: Option<smithay::wayland::selection::SelectionSource>,
        seat: Seat<Self>,
    ) {
        if ty != smithay::wayland::selection::SelectionTarget::Clipboard {
            return;
        }
        // smithay 先回调 new_selection 再更新内部选择状态，因此这里只登记，
        // 等本轮 dispatch 结束后再真正读取（见 clipboard::flush_pending）。
        if let Some(source) = source {
            self.pending_clipboard = Some((seat, source.mime_types()));
        }
    }
}

impl DataDeviceHandler for AosState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for AosState {}

impl ServerDndGrabHandler for AosState {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

impl SessionLockHandler for AosState {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // 锁定后输入只走锁屏 surface，快捷键全部失效
        self.locked = true;
        self.exclusive_layer = None;
        confirmation.lock();
        info!("会话已锁定");
        ipc_bridge::broadcast_locked(self);
        crate::input::focus_surface(self, None);
    }

    fn unlock(&mut self) {
        self.locked = false;
        self.lock_surfaces.clear();
        info!("会话已解锁");
        crate::input::focus_visible_window(self);
        crate::input::relayout(self);
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        // 每个输出一张锁屏 surface，尺寸按该输出当前模式
        let entry = Output::from_resource(&output);
        let name = entry
            .as_ref()
            .map(|output| output.name())
            .or_else(|| self.primary_name())
            .unwrap_or_default();
        let size = self
            .output_rect(&name)
            .map(|rect| rect.size)
            .unwrap_or(self.logical_output_size());
        surface.with_pending_state(|state| {
            state.size = Some(Size::from((size.w as u32, size.h as u32)));
        });
        surface.send_configure();
        info!(width = size.w, height = size.h, %name, "锁屏 surface 就绪");
        crate::input::focus_surface(self, Some(surface.wl_surface().clone()));
        self.lock_surfaces.push(crate::state::LockEntry {
            surface,
            output: name,
        });
    }
}

impl OutputHandler for AosState {}

impl FractionalScaleHandler for AosState {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        self.configured_scales.insert(surface.id());
    }
}

delegate_compositor!(AosState);
delegate_output!(AosState);
delegate_fractional_scale!(AosState);
delegate_xdg_shell!(AosState);
delegate_layer_shell!(AosState);
delegate_shm!(AosState);
delegate_seat!(AosState);
delegate_data_device!(AosState);
delegate_session_lock!(AosState);
