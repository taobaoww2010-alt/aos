//! 合成器全局状态

use std::time::Instant;

use aos_ipc::IpcServer;
use smithay::input::keyboard::KeyboardHandle;
use smithay::input::pointer::PointerHandle;
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use smithay::reexports::wayland_server::backend::{
    ClientData, ClientId, DisconnectReason, ObjectId,
};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::utils::{Logical, Physical, Point, Serial, Size};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::session_lock::{LockSurface, SessionLockManagerState};
use smithay::wayland::shell::wlr_layer::{Layer, LayerSurface, WlrLayerShellState};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use tracing::info;

use crate::clipboard::ClipboardHistory;
use crate::ipc_bridge;
use crate::screencopy::ScreencopyState;
use crate::workspace::Workspace;

/// 一个已登记的输出
pub struct OutputEntry {
    pub output: Output,
    pub name: String,
    /// 输出缩放；C1 恒为 1.0
    pub scale: f64,
}

/// 一个 layer surface 及其所属层
pub struct LayerEntry {
    pub surface: LayerSurface,
    pub layer: Layer,
}

/// 合成层顺序（自下而上）
pub const LAYER_ORDER: [Layer; 4] = [Layer::Background, Layer::Bottom, Layer::Top, Layer::Overlay];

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
    /// 只作为协议状态存活，字段本身无需读取
    #[allow(dead_code)]
    pub output_manager_state: OutputManagerState,
    #[allow(dead_code)]
    pub fractional_scale_state: FractionalScaleManagerState,

    /// 保留 Seat 以维持 wl_seat 存活
    #[allow(dead_code)]
    pub seat: Seat<Self>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer: PointerHandle<Self>,

    pub workspace: Workspace,
    pub layer_surfaces: Vec<LayerEntry>,
    /// 已经下发过 configure 的 layer surface
    ///
    /// 用 `ObjectId` 而不是 protocol id：不同客户端的 protocol id 会重复。
    pub configured_layers: std::collections::HashSet<ObjectId>,
    /// 绑定过 wp_fractional_scale_v1 的 surface
    pub configured_scales: std::collections::HashSet<ObjectId>,
    /// 已登记输出；第一个视为主输出
    pub outputs: Vec<OutputEntry>,
    pub output_size: Size<i32, Physical>,
    /// 最近一次指针位置，用于点击聚焦
    pub pointer_location: Point<f64, Logical>,
    pub start_time: Instant,
    pub ipc: IpcServer,
    /// 按需拉起的一次性组件（启动器），再次唤起时作为关闭信号
    pub launcher: Option<std::process::Child>,
    /// 当前持有键盘的独占 layer surface
    pub exclusive_layer: Option<ObjectId>,
    /// 等待首个 buffer 提交后再给焦点的窗口
    pub pending_focus: Option<ObjectId>,

    /// 会话是否已锁定
    pub locked: bool,
    /// 锁屏客户端为各输出创建的 surface
    pub lock_surfaces: Vec<LockSurface>,
    /// 锁屏进程
    pub lock_child: Option<std::process::Child>,
    /// Agent 面板进程
    pub agent_panel: Option<std::process::Child>,
    /// 待回读的截图帧
    pub screencopy: ScreencopyState,
    /// 剪贴板历史，读写发生在工作线程
    pub clipboard: std::sync::Arc<std::sync::Mutex<ClipboardHistory>>,
    /// 刚设置的剪贴板选择，需要在本轮 dispatch 结束后再读取
    pub pending_clipboard: Option<(Seat<AosState>, Vec<String>)>,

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
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(dh);
        let fractional_scale_state = FractionalScaleManagerState::new::<Self>(dh);

        // 截图协议：只提供 wl_shm 回读，因此对外声明版本 1
        dh.create_global::<Self, ZwlrScreencopyManagerV1, ()>(1, ());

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
            output_manager_state,
            fractional_scale_state,
            seat,
            keyboard,
            pointer,
            workspace: Workspace::new(),
            layer_surfaces: Vec::new(),
            configured_layers: std::collections::HashSet::new(),
            configured_scales: std::collections::HashSet::new(),
            outputs: Vec::new(),
            output_size: Size::from((1280, 800)),
            pointer_location: Point::from((0.0, 0.0)),
            start_time: Instant::now(),
            ipc,
            launcher: None,
            exclusive_layer: None,
            pending_focus: None,
            locked: false,
            lock_surfaces: Vec::new(),
            lock_child: None,
            agent_panel: None,
            screencopy: ScreencopyState::default(),
            clipboard: std::sync::Arc::new(std::sync::Mutex::new(ClipboardHistory::load())),
            pending_clipboard: None,
            serial: 0,
        })
    }

    /// 登记一个输出，创建 `wl_output` 全局
    ///
    /// 第一个登记的输出作为主输出，其当前模式决定布局可用尺寸。
    pub fn add_output(&mut self, dh: &DisplayHandle, output: Output, scale: f64) {
        let name = output.name();
        output.create_global::<Self>(dh);
        info!(%name, scale, "登记输出");
        self.outputs.push(OutputEntry {
            output: output.clone(),
            name,
            scale,
        });
        self.refresh_primary_size();
    }

    /// 移除一个输出（热插拔或会话暂停）
    pub fn remove_output(&mut self, output: &Output) {
        let Some(index) = self
            .outputs
            .iter()
            .position(|entry| &entry.output == output)
        else {
            return;
        };
        let entry = self.outputs.remove(index);
        info!(name = %entry.name, "移除输出");
        self.refresh_primary_size();
    }

    /// 主输出尺寸变化后同步 `output_size` 并广播
    fn refresh_primary_size(&mut self) {
        let Some(entry) = self.outputs.first() else {
            return;
        };
        let Some(mode) = entry.output.current_mode() else {
            return;
        };
        if self.output_size == mode.size {
            return;
        }
        self.output_size = mode.size;
        let (width, height) = (mode.size.w, mode.size.h);
        ipc_bridge::broadcast_output(self, width, height, entry.scale);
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
