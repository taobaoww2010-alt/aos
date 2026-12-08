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
use smithay::delegate_viewporter;
use smithay::delegate_idle_notify;
use smithay::delegate_input_method_manager;
use smithay::delegate_layer_shell;
use smithay::delegate_output;
use smithay::delegate_seat;
use smithay::delegate_session_lock;
use smithay::delegate_shm;
use smithay::delegate_text_input_manager;
use smithay::delegate_virtual_keyboard_manager;
use smithay::delegate_xdg_shell;
use smithay::delegate_xwayland_shell;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_buffer;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Client;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Rectangle, Serial, Size};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    with_states, CompositorClientState, CompositorHandler, CompositorState,
};
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelListHandler, ForeignToplevelListState,
};
use smithay::wayland::fractional_scale::{with_fractional_scale, FractionalScaleHandler};
use smithay::wayland::idle_notify::{IdleNotifierHandler, IdleNotifierState};
use smithay::wayland::input_method::{InputMethodHandler, PopupSurface as ImePopupSurface};
use smithay::wayland::output::OutputHandler;
use smithay::wayland::selection::data_device::{
    ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
};
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};
use smithay::wayland::shell::wlr_layer::{
    KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceCachedState, WlrLayerShellHandler,
    WlrLayerShellState,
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
        if let Some(state) = client.get_data::<ClientState>() {
            return &state.compositor_state;
        }
        // XWayland 的客户端数据由 smithay 自己持有
        if let Some(state) = client.get_data::<smithay::xwayland::XWaylandClientData>() {
            return &state.compositor_state;
        }
        panic!("客户端缺少 compositor state");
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

        // Quake 控制台是本次按键拉起的终端：标记为下拉窗口，铺满顶部
        if self.quake_pending {
            self.quake_pending = false;
            self.workspace.mark_quake(id);
            info!(id, "Quake 控制台窗口");
        }

        // 全屏观看：本次拉起的播放器铺满可用区域
        if self.fullscreen_pending {
            self.fullscreen_pending = false;
            self.workspace.toggle_fullscreen(id);
            info!(id, "窗口以全屏打开");
        }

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
            requested: None,
        });
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let id = surface.wl_surface().id();
        self.configured_layers.remove(&id);
        self.layer_surfaces
            .retain(|entry| entry.surface.wl_surface() != surface.wl_surface());
        // 独占区消失后窗口可用区域变大，重新布局
        crate::input::relayout(self);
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

        // 记下客户端自己的尺寸请求（300x0 这类），后续独占区变化时要靠它重算。
        // 注意必须读 current：commit 之后客户端请求已经从 pending 应用到 current。
        let requested = with_states(surface, |states| {
            states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .current()
                .size
        });
        if let Some(entry) = self
            .layer_surfaces
            .iter_mut()
            .find(|entry| entry.surface.wl_surface() == surface)
        {
            entry.requested = Some(requested);
        }

        let size = self.layer_configure_size(&layer);
        layer.with_pending_state(|state| {
            state.size = Some(size);
        });
        layer.send_configure();
        info!(width = size.w, height = size.h, "下发 layer configure");
        // 新的独占区会改变窗口可用区域（顶栏、左右 HUD、屏幕键盘）
        crate::input::relayout(self);
        // 已有 layer 的独占区会压缩后启动的 layer 的高度，这里统一重算一次，
        // 避免开机时先启动的 HUD 一直停在「未扣除底栏」的高度。
        crate::backend::refresh_layer_surfaces(self);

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
    /// 为 0 的维度表示「铺满可用空间」：同时锚定上下时扣除顶栏与键盘的独占区。
    pub(crate) fn layer_configure_size(&self, surface: &LayerSurface) -> Size<i32, Logical> {
        let pending = with_states(surface.wl_surface(), |states| {
            let mut cached_state = states.cached_state.get::<LayerSurfaceCachedState>();
            let cached = cached_state.pending();
            (cached.size, cached.anchor, cached.margin)
        });
        // 优先用首次 commit 时记下的客户端请求：configure 会覆盖协议状态里的 size
        let requested = self
            .layer_surfaces
            .iter()
            .find(|entry| entry.surface.wl_surface() == surface.wl_surface())
            .and_then(|entry| entry.requested)
            .unwrap_or(pending.0);
        let output = self.layer_output(surface).unwrap_or_default();
        // overlay 与 background 层铺满整个输出，不被顶栏/HUD 的独占区压缩
        let overlay = self.layer_surfaces.iter().any(|entry| {
            entry.surface.wl_surface() == surface.wl_surface()
                && matches!(entry.layer, Layer::Overlay | Layer::Background)
        });
        self.layer_rect_in_output(&output, pending.1, requested, pending.2, !overlay)
            .size
    }

    /// 对绑定了分数缩放的 surface 下发首选缩放
    ///
    /// 当前只做整数缩放，客户端据此选择整数倍缓冲即可。
    fn configure_fractional_scale(&self, surface: &WlSurface) {
        if !self.configured_scales.contains(&surface.id()) {
            return;
        }
        let scale = self
            .outputs
            .first()
            .map(|entry| entry.scale.max(1.0))
            .unwrap_or(1.0);
        with_states(surface, |states| {
            with_fractional_scale(states, |scale_state| {
                scale_state.set_preferred_scale(scale)
            });
        });
    }

    /// layer surface 在虚拟桌面中的左上角坐标
    ///
    /// 相对所属输出摆放：右/下锚定且未同时锚定左/上时贴边；
    /// 同时锚定上下时落在顶栏与底部键盘之间。
    pub(crate) fn layer_origin(&self, layer: &LayerSurface) -> smithay::utils::Point<i32, Logical> {
        let state = layer.current_state();
        let size = state.size.unwrap_or_default();
        let (anchor, margin) = with_states(layer.wl_surface(), |states| {
            let mut cached_state = states.cached_state.get::<LayerSurfaceCachedState>();
            let cached = cached_state.current();
            (cached.anchor, cached.margin)
        });
        let output = self.layer_output(layer).unwrap_or_default();
        let overlay = self.layer_surfaces.iter().any(|entry| {
            entry.surface.wl_surface() == layer.wl_surface()
                && matches!(entry.layer, Layer::Overlay | Layer::Background)
        });
        self.layer_rect_in_output(&output, anchor, size, margin, !overlay)
            .loc
    }
}

impl ShmHandler for AosState {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl SeatHandler for AosState {
    type KeyboardFocus = crate::input::FocusTarget;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _seat: &Seat<Self>, _focused: Option<&crate::input::FocusTarget>) {}

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        // 客户端指定的光标由渲染阶段绘制，这里只保存当前状态
        self.cursor = image;
    }
}

impl SelectionHandler for AosState {
    type SelectionUserData = std::sync::Arc<String>;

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
            let mime_types = source.mime_types();
            // Wayland 客户端接管剪贴板后，让 X11 客户端也能粘贴
            if let Some(xwm) = self.xwm.as_mut() {
                if let Err(error) = xwm.new_selection(
                    smithay::wayland::selection::SelectionTarget::Clipboard,
                    Some(mime_types.clone()),
                ) {
                    tracing::debug!(%error, "同步剪贴板给 XWayland 失败");
                }
            }
            self.pending_clipboard = Some((seat, mime_types));
        }
    }

    fn send_selection(
        &mut self,
        _ty: smithay::wayland::selection::SelectionTarget,
        _mime_type: String,
        fd: std::os::fd::OwnedFd,
        _seat: Seat<Self>,
        user_data: &Self::SelectionUserData,
    ) {
        use std::io::Write;
        let mut file = std::fs::File::from(fd);
        if let Err(error) = file.write_all(user_data.as_bytes()) {
            tracing::warn!(%error, "写出剪贴板内容失败");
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
        // 锁屏界面自带背景，空闲调暗遮罩必须撤掉
        self.dimmed = false;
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
        ipc_bridge::broadcast_unlocked(self);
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

impl IdleNotifierHandler for AosState {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        self.idle_notifier
            .as_mut()
            .expect("空闲通知器未在启动时初始化")
    }
}

impl InputMethodHandler for AosState {
    fn new_popup(&mut self, surface: ImePopupSurface) {
        tracing::info!("输入法候选窗出现");
        self.ime_popup = Some(surface);
    }

    fn dismiss_popup(&mut self, surface: ImePopupSurface) {
        if self.ime_popup.as_ref() == Some(&surface) {
            self.ime_popup = None;
        }
    }

    fn popup_repositioned(&mut self, _surface: ImePopupSurface) {
        // 位置每帧从 popup.location() 与 parent.location 重新计算，无需缓存
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        crate::input::surface_rect(self, parent).unwrap_or_default()
    }
}

delegate_compositor!(AosState);
delegate_output!(AosState);
delegate_fractional_scale!(AosState);
delegate_viewporter!(AosState);
delegate_xdg_shell!(AosState);
delegate_layer_shell!(AosState);
delegate_shm!(AosState);
delegate_seat!(AosState);
delegate_data_device!(AosState);
delegate_input_method_manager!(AosState);
delegate_text_input_manager!(AosState);
delegate_virtual_keyboard_manager!(AosState);
delegate_session_lock!(AosState);
delegate_idle_notify!(AosState);
delegate_xwayland_shell!(AosState);
