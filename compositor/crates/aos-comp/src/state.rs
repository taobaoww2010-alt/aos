//! 合成器全局状态

use std::time::Instant;

use aos_ipc::IpcServer;
use smithay::input::keyboard::KeyboardHandle;
use smithay::input::pointer::PointerHandle;
use smithay::input::{Seat, SeatState};
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::utils::{Physical, Serial, Size};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::session_lock::SessionLockManagerState;
use smithay::wayland::shell::wlr_layer::{LayerSurface, WlrLayerShellState};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use tracing::info;

use crate::workspace::Workspace;

/// 每个 Wayland 客户端的私有数据
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, client_id: ClientId) {
        info!(?client_id, "Wayland 客户端接入");
    }

    fn disconnected(&self, client_id: ClientId, reason: DisconnectReason) {
        info!(?client_id, ?reason, "Wayland 客户端断开");
    }
}

/// 合成器全局状态
pub struct AosState {
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub session_lock_state: SessionLockManagerState,

    /// 保留 Seat 以维持 wl_seat 存活
    #[allow(dead_code)]
    pub seat: Seat<Self>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer: PointerHandle<Self>,

    pub workspace: Workspace,
    pub layer_surfaces: Vec<LayerSurface>,
    /// 已经下发过 configure 的 layer surface（按 protocol id 记录）
    pub configured_layers: std::collections::HashSet<u32>,
    pub output_size: Size<i32, Physical>,
    pub start_time: Instant,
    pub ipc: IpcServer,

    serial: u32,
}

impl AosState {
    pub fn new(dh: &DisplayHandle, ipc: IpcServer) -> anyhow::Result<Self> {
        let compositor_state = CompositorState::new::<Self>(dh);
        let xdg_shell_state = XdgShellState::new::<Self>(dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(dh);
        let shm_state = ShmState::new::<Self>(dh, Vec::new());
        let data_device_state = DataDeviceState::new::<Self>(dh);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(dh, |_| true);

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(dh, "aos");
        let keyboard = seat.add_keyboard(Default::default(), 200, 25)?;
        let pointer = seat.add_pointer();

        Ok(Self {
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            shm_state,
            seat_state,
            data_device_state,
            session_lock_state,
            seat,
            keyboard,
            pointer,
            workspace: Workspace::new(),
            layer_surfaces: Vec::new(),
            configured_layers: std::collections::HashSet::new(),
            output_size: Size::from((1280, 800)),
            start_time: Instant::now(),
            ipc,
            serial: 0,
        })
    }

    /// 单调递增的 serial，用于焦点与输入事件
    pub fn next_serial(&mut self) -> Serial {
        self.serial = self.serial.wrapping_add(1);
        Serial::from(self.serial)
    }

    /// 当前正常运行时长（毫秒），用于 frame callback
    pub fn elapsed_ms(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }
}
