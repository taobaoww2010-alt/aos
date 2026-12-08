//! 合成器全局状态

use std::path::PathBuf;
use std::time::Instant;

use aos_ipc::{Event, IpcServer};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::backend::renderer::element::solid::SolidColorBuffer;
use smithay::backend::renderer::gles::GlesTexture;
use smithay::input::keyboard::KeyboardHandle;
use smithay::input::pointer::{CursorImageStatus, PointerHandle};
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use smithay::reexports::wayland_server::backend::{
    ClientData, ClientId, DisconnectReason, ObjectId,
};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::utils::{Logical, Physical, Point, Rectangle, Serial, Size};
use smithay::wayland::compositor::{with_states, CompositorClientState, CompositorState};
use smithay::wayland::foreign_toplevel_list::{ForeignToplevelHandle, ForeignToplevelListState};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_notify::IdleNotifierState;
use smithay::wayland::input_method::{InputMethodManagerState, PopupSurface};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::session_lock::{LockSurface, SessionLockManagerState};
use smithay::wayland::shell::wlr_layer::{
    Anchor, Layer, LayerSurface, LayerSurfaceCachedState, Margins, WlrLayerShellState,
};
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::text_input::TextInputManagerState;
use smithay::wayland::virtual_keyboard::VirtualKeyboardManagerState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xwayland_shell::XWaylandShellState;
use smithay::xwayland::xwm::X11Surface;
use smithay::xwayland::X11Wm;
use tracing::info;

use crate::clipboard::ClipboardHistory;
use crate::ipc_bridge;
use crate::locale::{self, Locale};
use crate::screencopy::ScreencopyState;
use crate::system::SystemBridge;
use crate::workspace::{Workspace, SWITCH_DURATION_MS};

/// 一个已登记的输出
pub struct OutputEntry {
    pub output: Output,
    pub name: String,
    /// 输出缩放倍数（整数）；详见 [`crate::scale`]
    pub scale: f64,
    /// 在虚拟桌面中的左上角（输出从左到右摆放）
    pub position: Point<i32, Logical>,
}

impl OutputEntry {
    /// 输出当前模式的逻辑尺寸（物理像素 ÷ 缩放倍数）
    pub fn size(&self) -> Size<i32, Logical> {
        let scale = self.scale.max(1.0);
        self.output
            .current_mode()
            .map(|mode| {
                Size::from((
                    crate::scale::logical(mode.size.w as u32, scale),
                    crate::scale::logical(mode.size.h as u32, scale),
                ))
            })
            .unwrap_or(Size::from((1280, 800)))
    }

    /// 输出在虚拟桌面中的矩形
    pub fn rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.position, self.size())
    }
}

/// 一个 layer surface 及其所属层
pub struct LayerEntry {
    pub surface: LayerSurface,
    pub layer: Layer,
    /// 所属输出名；`None` 表示尚未绑定（等同主输出）
    pub output: Option<String>,
    /// 客户端用 `set_size` 请求的尺寸；0 表示该方向铺满。
    /// 合成器下发 configure 后这份请求会被覆盖，必须单独留存才能重新计算。
    pub requested: Option<Size<i32, Logical>>,
}

/// 锁屏客户端在某个输出上创建的 surface
pub struct LockEntry {
    pub surface: LockSurface,
    pub output: String,
}

/// 某个输出四边被 layer surface 独占的宽度
///
/// 由 layer 的 `exclusive_zone` 与 anchor 推导：只有锚定单一主边
/// （可同时锚定该边的两个垂直边）时才计入，与 wlr-layer-shell 一致。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Insets {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// 工作区切换动画
///
/// 期间同时绘制旧工作区（滑出）与新工作区（滑入），进度按真实时间推进。
pub struct WorkspaceAnim {
    pub from: usize,
    pub to: usize,
    start: Instant,
}

impl WorkspaceAnim {
    pub fn new(from: usize, to: usize) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
        }
    }

    /// 0.0 到 1.0 的缓动进度（ease-out cubic）
    pub fn progress(&self) -> f32 {
        let raw = self.start.elapsed().as_millis() as f32 / SWITCH_DURATION_MS as f32;
        let raw = raw.clamp(0.0, 1.0);
        1.0 - (1.0 - raw).powi(3)
    }
}

/// 合成层顺序（自下而上）
pub const LAYER_ORDER: [Layer; 4] = [Layer::Background, Layer::Bottom, Layer::Top, Layer::Overlay];

/// 每个 Wayland 客户端的私有数据
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

/// AOS 状态目录（`$XDG_STATE_HOME/aos`，默认 `~/.local/state/aos`）
pub(crate) fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("aos")
}

/// 读取持久化的主题模式，默认深色
fn load_theme() -> bool {
    std::fs::read_to_string(state_dir().join("theme"))
        .map(|text| text.trim() != "light")
        .unwrap_or(true)
}

/// 读取当前主题包；文件缺失或损坏时回退到内置默认主题
fn load_theme_package() -> aos_ipc::theme::ThemePackage {
    let (name, theme) = aos_ipc::theme::current();
    tracing::info!(theme = %name, source = %aos_ipc::theme::origin(&theme), "加载主题");
    theme
}

/// 解析主题里的壁纸路径：相对路径按主题文件所在目录解析
fn wallpaper_path(theme: &aos_ipc::theme::ThemePackage) -> Option<PathBuf> {
    let raw = theme.wallpaper.as_deref()?;
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        return Some(path);
    }
    let dir = theme.source.as_ref()?.parent()?;
    Some(dir.join(path))
}

/// 解码壁纸；失败时静默回退到纯色
fn load_wallpaper(
    theme: &aos_ipc::theme::ThemePackage,
) -> Option<(MemoryRenderBuffer, Size<i32, Logical>)> {
    let path = wallpaper_path(theme)?;
    let image = match image::open(&path) {
        Ok(image) => image.to_rgba8(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "壁纸加载失败");
            return None;
        }
    };
    let (width, height) = image.dimensions();
    let buffer = MemoryRenderBuffer::from_slice(
        image.as_raw(),
        Fourcc::Abgr8888,
        (width as i32, height as i32),
        1,
        smithay::utils::Transform::Normal,
        None,
    );
    Some((buffer, Size::from((width as i32, height as i32))))
}

/// 读取勿扰模式，默认关闭
fn load_dnd() -> bool {
    std::fs::read_to_string(state_dir().join("dnd"))
        .map(|text| text.trim() == "on")
        .unwrap_or(false)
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
    /// 用于查询客户端等需要 DisplayHandle 的操作
    pub display_handle: DisplayHandle,
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    /// `ext-foreign-toplevel-list-v1`：给任务切换器/外接工具列出窗口
    pub foreign_toplevel_list: ForeignToplevelListState,
    /// 窗口 id → 对外发布的 toplevel handle
    pub foreign_toplevels: std::collections::HashMap<u32, ForeignToplevelHandle>,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub session_lock_state: SessionLockManagerState,
    /// 只作为协议状态存活，字段本身无需读取
    #[allow(dead_code)]
    pub output_manager_state: OutputManagerState,
    #[allow(dead_code)]
    pub fractional_scale_state: FractionalScaleManagerState,
    /// `wp_viewporter`：分数缩放客户端用 viewport 声明逻辑尺寸，
    /// 缺了它客户端会把 2 倍缓冲按逻辑尺寸画出来（界面整体放大两倍）
    #[allow(dead_code)]
    pub viewporter_state: ViewporterState,
    /// `zwp_input_method_v2` 全局；只作为协议状态存活
    #[allow(dead_code)]
    pub input_method_state: InputMethodManagerState,
    /// `zwp_text_input_v3` 全局；只作为协议状态存活
    #[allow(dead_code)]
    pub text_input_state: TextInputManagerState,
    /// fcitx5 通过虚拟键盘把未处理按键回注给焦点客户端
    #[allow(dead_code)]
    pub virtual_keyboard_state: VirtualKeyboardManagerState,
    /// 输入法候选窗（fcitx5 popup）
    pub ime_popup: Option<PopupSurface>,
    /// 界面语言
    pub locale: Locale,

    /// 保留 Seat 以维持 wl_seat 存活
    #[allow(dead_code)]
    pub seat: Seat<Self>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer: PointerHandle<Self>,

    pub workspace: Workspace,
    /// 正在播放的工作区切换动画
    pub workspace_anim: Option<WorkspaceAnim>,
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
    /// 多屏拓扑：镜像（默认）或扩展
    pub display_mode: crate::scale::DisplayMode,
    /// 镜像模式下主屏画面的离屏缓冲，附带源尺寸（物理像素）
    pub mirror_texture: Option<(GlesTexture, Size<i32, Physical>)>,
    /// 最近一次指针位置，用于点击聚焦
    pub pointer_location: Point<f64, Logical>,
    /// 当前光标状态（客户端自绘 / 内置箭头 / 隐藏）
    pub cursor: CursorImageStatus,
    /// 内置箭头位图缓存，尺寸随输出缩放变化
    pub cursor_buffer: Option<MemoryRenderBuffer>,
    pub start_time: Instant,
    /// 最近一次真实输入，用于抽屉自动收起
    pub last_input: Instant,
    pub ipc: IpcServer,
    /// 按需拉起的一次性组件（启动器），再次唤起时作为关闭信号
    pub launcher: Option<std::process::Child>,
    /// 当前持有键盘的独占 layer surface
    pub exclusive_layer: Option<ObjectId>,
    /// 等待首个 buffer 提交后再给焦点的窗口
    pub pending_focus: Option<ObjectId>,

    /// 会话是否已锁定
    pub locked: bool,
    /// 当前主题：true 深色，false 浅色
    pub theme_dark: bool,
    /// 当前主题包（配色、字体、壁纸、终端色）
    pub theme: aos_ipc::theme::ThemePackage,
    /// 主题壁纸缓冲与原始尺寸；无壁纸时使用纯色背景
    pub wallpaper: Option<(MemoryRenderBuffer, Size<i32, Logical>)>,
    /// 锁屏客户端异常退出后，延迟重新拉起认证界面的时间点
    pub lock_retry_at: Option<Instant>,
    /// 锁屏客户端为各输出创建的 surface
    pub lock_surfaces: Vec<LockEntry>,
    /// 锁屏进程
    pub lock_child: Option<std::process::Child>,
    /// Agent 面板进程
    pub agent_panel: Option<std::process::Child>,
    /// Agent 工作台（输出 / 执行过程 / 模型连接），按需唤起
    pub agent_console: Option<std::process::Child>,
    /// 文件抽屉进程（按需唤起，Super+Shift+F）
    pub files_drawer: Option<std::process::Child>,
    /// AI 呈现位进程（右半屏：文件 / 媒体）
    pub present: Option<std::process::Child>,
    /// 当前呈现内容：kind（file / media）与路径
    pub present_kind: String,
    pub present_path: String,
    /// 截图菜单 / 剪贴板面板等用完即退的辅助进程
    pub helpers: Vec<std::process::Child>,
    /// `ext-idle-notify-v1` 服务端状态，由后端主循环建立后注入
    pub idle_notifier: Option<IdleNotifierState<Self>>,
    /// xwayland-shell 协议状态
    pub xwayland_shell_state: XWaylandShellState,
    /// XWayland 的 Wayland 客户端
    pub xwayland_client: Option<smithay::reexports::wayland_server::Client>,
    /// X11 窗口管理器
    pub xwm: Option<X11Wm>,
    /// XWayland 事件源所在的 calloop 句柄
    pub xwm_loop: Option<smithay::reexports::calloop::LoopHandle<'static, Self>>,
    /// override-redirect 的 X11 窗口（菜单、提示框），只渲染不纳入平铺
    pub x11_override_windows: Vec<X11Surface>,
    /// 已请求映射但尚未关联 wl_surface 的 X11 窗口
    pub x11_pending_windows: Vec<X11Surface>,
    /// X11 → Wayland 的剪贴板回传
    pub x11_clipboard: Option<std::sync::mpsc::Receiver<String>>,
    /// 空闲调暗遮罩是否开启
    pub dimmed: bool,
    /// 勿扰模式：只记录历史，不弹卡片
    pub dnd: bool,
    /// 生效的勿扰值（用户勿扰 || 全屏窗口）
    pub dnd_effective: bool,
    /// 副驾状态缓存：供新订阅者补发
    pub copilot_mode: String,
    pub copilot_task: String,
    pub copilot_detail: String,
    /// 观察开关：授权后 Agent 才接收焦点窗口上下文
    pub copilot_observe: bool,
    /// 权限策略：ask / read-only / deny
    pub copilot_permissions: String,
    /// 每日预算上限（元），0 表示不限
    pub copilot_budget: f64,
    /// 引擎状态缓存：供晚启动的面板 / 工作台补发
    pub agent_step: Option<Event>,
    pub agent_permission: Option<Event>,
    pub agent_usage: Option<Event>,
    pub agent_queue: Option<Event>,
    pub agent_trace: Option<Event>,
    pub agent_model: Option<Event>,
    /// 最近一次获得键盘焦点的普通窗口，截图菜单等 layer 抢占焦点后仍能定位
    pub last_focused_window: Option<u32>,
    /// 调暗遮罩的纯色缓冲；尺寸随输出变化，颜色变化会推进 commit 触发重绘
    pub dim_buffer: SolidColorBuffer,
    /// 待回读的截图帧
    pub screencopy: ScreencopyState,
    /// 剪贴板历史，读写发生在工作线程
    pub clipboard: std::sync::Arc<std::sync::Mutex<ClipboardHistory>>,
    /// 刚设置的剪贴板选择，需要在本轮 dispatch 结束后再读取
    pub pending_clipboard: Option<(Seat<AosState>, Vec<String>)>,
    /// 系统控制后端：后台线程 + 状态快照
    pub system: SystemBridge,
    /// 控制中心 overlay 进程
    pub control_center: Option<std::process::Child>,
    /// 速览面板 overlay 进程
    pub glance: Option<std::process::Child>,
    /// 命令菜单 overlay 进程
    pub menu: Option<std::process::Child>,
    /// 主题选择器 overlay 进程
    pub theme_picker: Option<std::process::Child>,
    /// Quake 下拉终端进程
    pub quake: Option<std::process::Child>,
    /// 已请求拉起 Quake，等待下一个 toplevel 认领
    pub quake_pending: bool,
    /// 下一个新窗口以全屏呈现（媒体全屏观看）
    pub fullscreen_pending: bool,

    serial: u32,
}

impl AosState {
    pub fn new(dh: &DisplayHandle, ipc: IpcServer) -> anyhow::Result<Self> {
        let compositor_state = CompositorState::new::<Self>(dh);
        let xdg_shell_state = XdgShellState::new::<Self>(dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(dh);
        let foreign_toplevel_list = ForeignToplevelListState::new::<Self>(dh);
        let shm_state = ShmState::new::<Self>(dh, Vec::new());
        let data_device_state = DataDeviceState::new::<Self>(dh);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(dh, |_| true);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(dh);
        let fractional_scale_state = FractionalScaleManagerState::new::<Self>(dh);
        let viewporter_state = ViewporterState::new::<Self>(dh);

        let input_method_state = InputMethodManagerState::new::<Self, _>(dh, |_| true);
        let text_input_state = TextInputManagerState::new::<Self>(dh);
        let virtual_keyboard_state = VirtualKeyboardManagerState::new::<Self, _>(dh, |_| true);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(dh);

        // 截图协议：只提供 wl_shm 回读，因此对外声明版本 1
        // 截图协议对外声明 v3：wf-recorder 等客户端要求 copy_with_damage，
        // 只提供 v1 时它们会直接绑定失败
        dh.create_global::<Self, ZwlrScreencopyManagerV1, ()>(3, ());
        crate::virtual_pointer::init(dh);

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(dh, "aos");
        let keyboard = seat.add_keyboard(Default::default(), 200, 25)?;
        let pointer = seat.add_pointer();

        let dnd = load_dnd();
        Ok(Self {
            display_handle: dh.clone(),
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            foreign_toplevel_list,
            foreign_toplevels: std::collections::HashMap::new(),
            shm_state,
            seat_state,
            data_device_state,
            session_lock_state,
            output_manager_state,
            fractional_scale_state,
            viewporter_state,
            input_method_state,
            text_input_state,
            virtual_keyboard_state,
            xwayland_shell_state,
            xwayland_client: None,
            xwm: None,
            xwm_loop: None,
            x11_override_windows: Vec::new(),
            x11_pending_windows: Vec::new(),
            x11_clipboard: None,
            ime_popup: None,
            locale: locale::load(),
            seat,
            keyboard,
            pointer,
            workspace: Workspace::new(),
            workspace_anim: None,
            layer_surfaces: Vec::new(),
            configured_layers: std::collections::HashSet::new(),
            configured_scales: std::collections::HashSet::new(),
            outputs: Vec::new(),
            output_size: Size::from((1280, 800)),
            display_mode: crate::scale::load_mode(),
            mirror_texture: None,
            pointer_location: Point::from((0.0, 0.0)),
            cursor: CursorImageStatus::default_named(),
            cursor_buffer: None,
            start_time: Instant::now(),
            last_input: Instant::now(),
            ipc,
            launcher: None,
            exclusive_layer: None,
            pending_focus: None,
            locked: false,
            theme_dark: load_theme(),
            theme: load_theme_package(),
            wallpaper: None,
            lock_surfaces: Vec::new(),
            lock_retry_at: None,
            lock_child: None,
            agent_panel: None,
            agent_console: None,
            files_drawer: None,
            present: None,
            present_kind: String::new(),
            present_path: String::new(),
            helpers: Vec::new(),
            idle_notifier: None,
            dimmed: false,
            dnd,
            dnd_effective: dnd,
            copilot_mode: "idle".to_string(),
            copilot_task: String::new(),
            copilot_detail: String::new(),
            copilot_observe: false,
            copilot_permissions: "ask".to_string(),
            copilot_budget: 2.0,
            agent_step: None,
            agent_permission: None,
            agent_usage: None,
            agent_queue: None,
            agent_trace: None,
            agent_model: None,
            last_focused_window: None,
            dim_buffer: SolidColorBuffer::new((0, 0), [0.0, 0.0, 0.0, 0.45]),
            screencopy: ScreencopyState::default(),
            clipboard: std::sync::Arc::new(std::sync::Mutex::new(ClipboardHistory::load())),
            pending_clipboard: None,
            system: SystemBridge::start(),
            control_center: None,
            glance: None,
            menu: None,
            theme_picker: None,
            quake: None,
            quake_pending: false,
            fullscreen_pending: false,
            serial: 0,
        })
    }

    /// 登记一个输出，创建 `wl_output` 全局
    ///
    /// 第一个登记的输出作为主输出，其当前模式决定布局可用尺寸；
    /// 所有输出按注册顺序从左到右排布在虚拟桌面上。
    pub fn add_output(&mut self, dh: &DisplayHandle, output: Output, scale: f64) {
        let name = output.name();
        output.create_global::<Self>(dh);
        info!(%name, scale, "登记输出");
        // 内置光标位图按缩放倍数生成，登记第一个输出时准备一次
        if self.cursor_buffer.is_none() {
            self.cursor_buffer = Some(crate::cursor::arrow_buffer(scale.round() as u32).0);
        }
        self.outputs.push(OutputEntry {
            output: output.clone(),
            name,
            scale,
            position: Point::from((0, 0)),
        });
        self.relayout_outputs();
        self.refresh_primary_size();
    }

    /// 移除一个输出（热插拔或会话暂停）
    ///
    /// 该输出上的窗口与 layer surface 迁移到主输出，避免出现无法访问的孤儿。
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

        let fallback = self.primary_name().unwrap_or_default();
        self.workspace.reassign_output(&entry.name, &fallback);
        for layer in &mut self.layer_surfaces {
            if layer.output.as_deref() == Some(entry.name.as_str()) {
                layer.output = Some(fallback.clone());
            }
        }
        self.relayout_outputs();
        self.refresh_primary_size();
        // 没有第二块屏就不再需要镜像缓冲
        if self.outputs.len() < 2 {
            self.mirror_texture = None;
        }
    }

    /// 重新摆放输出
    ///
    /// 镜像模式下所有输出原点重合在 (0,0)：指针命中、新窗口归属与布局都落在主屏，
    /// 第二屏只负责把主屏画面缩放后投出去（见 `render::update_mirror_texture`）。
    /// 扩展模式按注册顺序从左到右排布。
    fn relayout_outputs(&mut self) {
        if self.display_mode == crate::scale::DisplayMode::Mirror {
            for entry in &mut self.outputs {
                entry.position = Point::from((0, 0));
            }
            return;
        }
        let sizes: Vec<Size<i32, Logical>> = self.outputs.iter().map(OutputEntry::size).collect();
        for (entry, position) in self.outputs.iter_mut().zip(stack_positions(&sizes)) {
            entry.position = position;
        }
    }

    /// 主输出名（第一个登记的输出）
    pub fn primary_name(&self) -> Option<String> {
        self.outputs.first().map(|entry| entry.name.clone())
    }

    /// 主输出缩放倍数；无输出时按 1.0 处理
    pub fn primary_scale(&self) -> f64 {
        self.outputs
            .first()
            .map(|entry| entry.scale.max(1.0))
            .unwrap_or(1.0)
    }

    /// 主输出
    pub fn primary_output(&self) -> Option<&OutputEntry> {
        self.outputs.first()
    }

    /// 指定输出的矩形
    pub fn output_rect(&self, name: &str) -> Option<Rectangle<i32, Logical>> {
        self.outputs
            .iter()
            .find(|entry| entry.name == name)
            .map(OutputEntry::rect)
    }

    /// 包含该逻辑坐标的输出
    pub fn output_at(&self, point: Point<f64, Logical>) -> Option<&OutputEntry> {
        self.outputs
            .iter()
            .find(|entry| rect_contains(entry.rect(), point))
    }

    /// 主输出逻辑尺寸（物理像素 ÷ 缩放倍数）
    pub fn logical_output_size(&self) -> Size<i32, Logical> {
        match self.outputs.first() {
            Some(entry) => entry.size(),
            None => Size::from((self.output_size.w, self.output_size.h)),
        }
    }

    /// 虚拟桌面总范围（用于指针约束）
    pub fn virtual_bounds(&self) -> Size<i32, Logical> {
        let rects: Vec<Rectangle<i32, Logical>> =
            self.outputs.iter().map(OutputEntry::rect).collect();
        union_bounds(&rects)
    }

    /// layer surface 所属输出名，未绑定时按主输出处理
    pub fn layer_output(&self, surface: &LayerSurface) -> Option<String> {
        self.layer_surfaces
            .iter()
            .find(|entry| entry.surface.wl_surface() == surface.wl_surface())
            .and_then(|entry| entry.output.clone())
            .or_else(|| self.primary_name())
    }

    /// 某个输出四边被 layer surface 独占的宽度
    ///
    /// 顶栏占顶部 40px、左右 HUD 占两侧、屏幕键盘占底部，
    /// 窗口只在这些独占区之外的 `usable_area` 里平铺。
    pub fn layer_insets(&self, output: &str) -> Insets {
        let mut insets = Insets::default();
        for entry in &self.layer_surfaces {
            if self.layer_output(&entry.surface).as_deref() != Some(output) {
                continue;
            }
            let (zone, anchor) = with_states(entry.surface.wl_surface(), |states| {
                let mut cached_state = states.cached_state.get::<LayerSurfaceCachedState>();
                let cached = cached_state.current();
                (i32::from(cached.exclusive_zone), cached.anchor)
            });
            if zone <= 0 {
                continue;
            }
            let (top, bottom) = (
                anchor.contains(Anchor::TOP),
                anchor.contains(Anchor::BOTTOM),
            );
            let (left, right) = (
                anchor.contains(Anchor::LEFT),
                anchor.contains(Anchor::RIGHT),
            );
            // 独占区只记在一条主边上：左右优先，其次上下。
            // 角锚定的左栏（TOP|LEFT）只占左侧，否则会把可用区域顶部也切掉。
            if left && !right {
                insets.left += zone;
            } else if right && !left {
                insets.right += zone;
            } else if top && !bottom {
                insets.top += zone;
            } else if bottom && !top {
                insets.bottom += zone;
            }
        }
        insets
    }

    /// 输出实际生效的独占区
    ///
    /// 第二屏没有自己的 layer surface（顶栏、侧轨与星图都是主屏镜像），
    /// 此时沿用主屏的独占区，窗口才不会被摆到镜像顶栏底下。
    pub fn effective_insets(&self, output: &str) -> Insets {
        let primary = self.primary_name().unwrap_or_default();
        let has_own_layers = self
            .layer_surfaces
            .iter()
            .any(|entry| self.layer_output(&entry.surface).as_deref() == Some(output));
        if output != primary && !has_own_layers {
            return self.layer_insets(&primary);
        }
        self.layer_insets(output)
    }

    /// layer surface 在所属输出内的矩形
    ///
    /// `requested` 是客户端尺寸请求（configure 时取 pending，摆放时取 current），
    /// 为 0 的轴按可用空间补全：同时锚定上下时高度扣除顶部与底部独占区，
    /// 这样左右栏会落在顶栏与键盘之间。`apply_insets` 为 false 时铺满整个输出，
    /// overlay 层（区域选择、截图菜单、通知）必须这样处理。
    pub(crate) fn layer_rect_in_output(
        &self,
        output: &str,
        anchor: Anchor,
        requested: Size<i32, Logical>,
        margin: Margins,
        apply_insets: bool,
    ) -> Rectangle<i32, Logical> {
        let rect = self
            .output_rect(output)
            .unwrap_or_else(|| Rectangle::new(Point::from((0, 0)), self.logical_output_size()));
        let insets = if apply_insets {
            self.layer_insets(output)
        } else {
            Insets::default()
        };
        let spans_h = anchor.contains(Anchor::LEFT) && anchor.contains(Anchor::RIGHT);
        let spans_v = anchor.contains(Anchor::TOP) && anchor.contains(Anchor::BOTTOM);
        let has_margin =
            margin.top != 0 || margin.right != 0 || margin.bottom != 0 || margin.left != 0;

        // 显式 margin 优先于独占区：三栏布局用 margin 把文件管理器/副驾限制在中栏和右栏
        let width = if requested.w > 0 {
            requested.w
        } else if spans_h {
            // 顶栏/底栏是全宽的：只扣显式 margin，不扣左右独占区
            let (left, right) = if has_margin {
                (margin.left, margin.right)
            } else {
                (0, 0)
            };
            (rect.size.w - left - right).max(1)
        } else {
            rect.size.w
        };
        let height = if requested.h > 0 {
            requested.h
        } else if spans_v {
            let (top, bottom) = if has_margin {
                (margin.top, margin.bottom)
            } else {
                (insets.top, insets.bottom)
            };
            (rect.size.h - top - bottom).max(1)
        } else {
            rect.size.h
        };

        let x = if anchor.contains(Anchor::LEFT) && !anchor.contains(Anchor::RIGHT) {
            rect.loc.x + margin.left
        } else if anchor.contains(Anchor::RIGHT) && !anchor.contains(Anchor::LEFT) {
            rect.loc.x + rect.size.w - margin.right - width
        } else if spans_h {
            if requested.w > 0 {
                // 客户端指定宽度时水平居中（底部输入胶囊）
                let free = (rect.size.w - margin.left - margin.right - width).max(0);
                rect.loc.x + margin.left + free / 2
            } else {
                rect.loc.x + margin.left
            }
        } else {
            rect.loc.x
        };
        let y = if anchor.contains(Anchor::TOP) && !anchor.contains(Anchor::BOTTOM) {
            rect.loc.y + margin.top
        } else if anchor.contains(Anchor::BOTTOM) && !anchor.contains(Anchor::TOP) {
            rect.loc.y + rect.size.h - margin.bottom - height
        } else if spans_v {
            let offset = if has_margin { margin.top } else { insets.top };
            rect.loc.y + offset
        } else {
            rect.loc.y
        };

        Rectangle::new(Point::from((x, y)), Size::from((width, height)))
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

    /// 动画播完后清掉过渡状态
    pub fn finish_workspace_anim(&mut self) {
        if let Some(anim) = &self.workspace_anim {
            if anim.progress() >= 1.0 {
                self.workspace_anim = None;
            }
        }
    }

    /// 持久化当前主题模式
    pub fn save_theme(&self) {
        let path = state_dir().join("theme");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = if self.theme_dark { "dark" } else { "light" };
        if let Err(error) = std::fs::write(&path, text) {
            tracing::warn!(%error, "写入主题状态失败");
        }
    }

    /// 当前生效的主题（明暗变体已选定）
    pub fn active_theme(&self) -> aos_ipc::theme::ActiveTheme {
        self.theme.active(self.theme_dark)
    }

    /// 当前变体的配色（渲染热路径，避免每帧克隆字符串）
    pub fn active_colors(&self) -> &aos_ipc::theme::ThemeColors {
        if self.theme_dark {
            &self.theme.dark
        } else {
            &self.theme.light
        }
    }

    /// 重新读取当前主题的壁纸
    pub fn reload_wallpaper(&mut self) {
        self.wallpaper = load_wallpaper(&self.theme);
    }

    /// 持久化勿扰模式
    pub fn save_dnd(&self) {
        let path = state_dir().join("dnd");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = if self.dnd { "on" } else { "off" };
        if let Err(error) = std::fs::write(&path, text) {
            tracing::warn!(%error, "写入勿扰状态失败");
        }
    }

    /// 当前正常运行时长（毫秒），用于 frame callback
    pub fn elapsed_ms(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }
}

/// 按从左到右的尺寸序列计算每个输出的左上角
fn stack_positions(sizes: &[Size<i32, Logical>]) -> Vec<Point<i32, Logical>> {
    let mut positions = Vec::with_capacity(sizes.len());
    let mut x = 0;
    for size in sizes {
        positions.push(Point::from((x, 0)));
        x += size.w;
    }
    positions
}

/// 点是否落在矩形内（右/下边界为开区间，相邻输出不会重复命中）
fn rect_contains(rect: Rectangle<i32, Logical>, point: Point<f64, Logical>) -> bool {
    point.x >= rect.loc.x as f64
        && point.x < (rect.loc.x + rect.size.w) as f64
        && point.y >= rect.loc.y as f64
        && point.y < (rect.loc.y + rect.size.h) as f64
}

/// 若干输出矩形的并集范围，空集合返回 1x1 避免除零与零尺寸
fn union_bounds(rects: &[Rectangle<i32, Logical>]) -> Size<i32, Logical> {
    rects
        .iter()
        .map(|rect| {
            Size::<i32, Logical>::from((rect.loc.x + rect.size.w, rect.loc.y + rect.size.h))
        })
        .fold(Size::<i32, Logical>::from((1, 1)), |acc, size| {
            Size::from((acc.w.max(size.w), acc.h.max(size.h)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_stack_left_to_right() {
        let sizes = [
            Size::<i32, Logical>::from((1280, 800)),
            Size::from((1920, 1080)),
            Size::from((1024, 768)),
        ];
        assert_eq!(
            stack_positions(&sizes),
            vec![
                Point::from((0, 0)),
                Point::from((1280, 0)),
                Point::from((3200, 0)),
            ]
        );
    }

    #[test]
    fn union_bounds_covers_all_outputs() {
        let rects = [
            Rectangle::new(Point::from((0, 0)), Size::<i32, Logical>::from((1280, 800))),
            Rectangle::new(
                Point::from((1280, 0)),
                Size::<i32, Logical>::from((1920, 1080)),
            ),
        ];
        assert_eq!(
            union_bounds(&rects),
            Size::<i32, Logical>::from((3200, 1080))
        );
    }

    #[test]
    fn union_bounds_empty_keeps_minimum() {
        assert_eq!(union_bounds(&[]), Size::<i32, Logical>::from((1, 1)));
    }

    #[test]
    fn adjacent_outputs_do_not_overlap_on_edge() {
        let left = Rectangle::new(Point::from((0, 0)), Size::<i32, Logical>::from((1280, 800)));
        let right = Rectangle::new(
            Point::from((1280, 0)),
            Size::<i32, Logical>::from((1920, 1080)),
        );
        // 边界点只属于右输出
        let edge = Point::<f64, Logical>::from((1280.0, 400.0));
        assert!(!rect_contains(left, edge));
        assert!(rect_contains(right, edge));
        // 左输出内部点
        assert!(rect_contains(
            left,
            Point::<f64, Logical>::from((1279.5, 799.5))
        ));
    }
}
