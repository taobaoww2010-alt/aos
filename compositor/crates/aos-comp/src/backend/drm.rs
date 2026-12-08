//! 裸机 DRM 后端
//!
//! 组成：libseat 会话（拿设备权限）→ udev（发现显卡）→ DRM（接管 CRTC）
//! → GBM + EGL/GLES（渲染）→ libinput（输入）。
//!
//! 约束（C1）：
//! - 只初始化一块 GPU，多 GPU 留到后续
//! - 每个已连接 connector 一个 `DrmCompositor`，各自提交同一份渲染元素
//! - 没有已连接输出时只告警，进程保持运行，等输出热插拔

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use std::cell::RefCell;

use anyhow::Context;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::allocator::Fourcc;
use smithay::backend::drm::compositor::{DrmCompositor, FrameFlags, PrimaryPlaneElement};
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::{DrmDevice, DrmDeviceFd, DrmEvent, DrmNode, DrmSurface};
use smithay::backend::egl::context::EGLContext;
use smithay::backend::egl::EGLDisplay;
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::ImportDma;
use smithay::backend::session::libseat::LibSeatSession;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{UdevBackend, UdevEvent};
use smithay::output::{Mode, Output, OutputModeSource, PhysicalProperties};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, LoopHandle};
use smithay::reexports::drm::control::{connector, crtc, Device as ControlDevice, ModeTypeFlags};
use smithay::reexports::input::Libinput;
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_server::{Display, DisplayHandle, ListeningSocket};
use smithay::utils::{DeviceFd, Size};
use tracing::{debug, info, warn};

use crate::backend::refresh_layer_surfaces;
use crate::state::{AosState, ClientState};
use crate::{ipc_bridge, render};

/// 帧间隔：DRM 路径没有 vblank 驱动，用固定节拍轮询
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

type AosCompositor =
    DrmCompositor<GbmAllocator<DrmDeviceFd>, GbmFramebufferExporter<DrmDeviceFd>, (), DrmDeviceFd>;

/// 一个 connector 对应的输出
struct DrmOutput {
    connector: connector::Handle,
    output: Output,
    compositor: AosCompositor,
    /// 是否已排入一个尚未完成 page-flip 的帧
    pending: bool,
    /// 排队时刻：page-flip 完成事件丢失时用它兜底解卡
    pending_since: Option<std::time::Instant>,
}

/// 一块 GPU 及其输出
struct Gpu {
    node: DrmNode,
    device: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    outputs: HashMap<crtc::Handle, DrmOutput>,
}

/// 判断 DRM 节点是否由 simpledrm 这类软件帧缓冲驱动提供。
///
/// 这类节点只能被动显示内核已画好的内容，没有 GBM 与渲染能力，
/// 用它初始化必然失败，所以设备选择阶段要跳过。
fn is_software_drm(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let link = Path::new("/sys/class/drm").join(name).join("device/driver");
    std::fs::read_link(link)
        .ok()
        .and_then(|target| target.file_name().map(|driver| driver == "simpledrm" || driver == "simple-framebuffer"))
        .unwrap_or(false)
}

/// DRM 后端
pub struct DrmBackend {
    session: LibSeatSession,
    libinput: Libinput,
    renderer: Option<GlesRenderer>,
    gpu: Option<Gpu>,
    ready_notified: bool,
    /// 已完成 page-flip 的 CRTC（由 DRM 事件源写入，渲染循环消费）
    vblank_crtcs: Rc<RefCell<Vec<crtc::Handle>>>,
}

/// 事件循环共享数据
struct LoopData {
    display: Display<AosState>,
    state: AosState,
    backend: DrmBackend,
    socket: ListeningSocket,
    /// 空闲通知定时器用的独立循环，每帧零超时排空
    idle_loop: EventLoop<'static, AosState>,
}

impl DrmBackend {
    fn new(session: LibSeatSession, libinput: Libinput) -> Self {
        Self {
            session,
            libinput,
            renderer: None,
            gpu: None,
            ready_notified: false,
            vblank_crtcs: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// 初始化一块 GPU 并建立全部输出
    fn device_added(
        &mut self,
        state: &mut AosState,
        dh: &DisplayHandle,
        handle: &LoopHandle<'static, LoopData>,
        device_id: u64,
        path: &Path,
    ) -> anyhow::Result<()> {
        if self.gpu.is_some() {
            // 多显卡机器上外接口常挂在第二块卡，这里明确记录被跳过的设备，
            // 便于从日志判断「外屏无信号」是不是因为输出不在第一块 GPU 上。
            info!(?path, "已有 GPU，跳过额外设备");
            return Ok(());
        }

        // simpledrm 由内核的 software framebuffer 提供，没有 GBM/渲染能力；
        // 一旦选中它会初始化失败并导致全黑，必须让位给真正的显卡。
        if is_software_drm(path) {
            info!(?path, "跳过软件帧缓冲设备");
            return Ok(());
        }

        let node = DrmNode::from_dev_id(device_id)
            .map_err(|error| anyhow::anyhow!("无效 DRM 设备号 {device_id}：{error}"))?;
        let fd = self
            .session
            .open(path, OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC)
            .map_err(|error| anyhow::anyhow!("打开 {} 失败：{error}", path.display()))?;
        let fd = DrmDeviceFd::new(DeviceFd::from(fd));

        // disable_connectors 必须是 false。
        //
        // 传 true 会让 smithay 调 reset_state()，把所有 connector 置为 disabled 并提交，
        // 这会把 i915 的 inherited 标志一并清掉。华为 DRR-WXX 的 DSI 补丁
        // （huawei_drr_wxx_firmware_phy_quirk）只在 inherited 为真时接受固件的 pipe 时序
        // （硬件 htotal=2880 vs DTD 算出的 4060、DSC 单链路 1280），一旦走 full modeset
        // 就会把 DSC 重配成单 stream 半宽，另一半屏幕没有编码数据 → 全屏花屏。
        //
        // 传 false 保留内核当前 CRTC 状态，首次 commit 因 mode_changed=false 走 fastset，
        // 继承固件已建立的正确 DSI/DSC 状态。代价是退出时要自己清屏（见 clear_state），
        // 且未使用的 connector 需要显式关闭——本机 DP-1/DP-2 均为 disconnected，无输出。
        let (device, notifier) = DrmDevice::new(fd.clone(), false)
            .map_err(|error| anyhow::anyhow!("初始化 DRM 设备失败：{error}"))?;

        // DRM 的 vblank / page-flip 完成事件必须被消费，否则缓冲交换会卡住；
        // 这里只把完成的 CRTC 记下来，由渲染循环回填 swapchain。
        let vblank_crtcs = self.vblank_crtcs.clone();
        if handle
            .insert_source(
                notifier,
                move |event: DrmEvent,
                      _: &mut Option<smithay::backend::drm::DrmEventMetadata>,
                      _| {
                    match event {
                        DrmEvent::VBlank(crtc) => vblank_crtcs.borrow_mut().push(crtc),
                        DrmEvent::Error(error) => warn!(%error, "DRM 事件错误"),
                    }
                },
            )
            .is_err()
        {
            warn!("DRM 事件源注册失败");
        }

        let gbm = GbmDevice::new(fd.clone())
            .map_err(|error| anyhow::anyhow!("初始化 GBM 失败：{error}"))?;
        let egl_display = unsafe { EGLDisplay::new(gbm.clone()) }
            .map_err(|error| anyhow::anyhow!("初始化 EGL display 失败：{error}"))?;
        let context = EGLContext::new(&egl_display)
            .map_err(|error| anyhow::anyhow!("创建 EGL context 失败：{error}"))?;
        let renderer = unsafe { GlesRenderer::new(context) }
            .map_err(|error| anyhow::anyhow!("创建 GLES 渲染器失败：{error}"))?;
        self.renderer = Some(renderer);

        let mut gpu = Gpu {
            node,
            device,
            gbm,
            outputs: HashMap::new(),
        };
        {
            let renderer = self
                .renderer
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("渲染器未初始化"))?;
            build_outputs(&mut gpu, renderer, state, dh);
        }
        let count = gpu.outputs.len();
        self.gpu = Some(gpu);
        info!(?node, count, "DRM 设备就绪");
        after_output_change(state);
        Ok(())
    }

    /// 设备移除：丢弃输出并释放 GPU
    fn device_removed(&mut self, state: &mut AosState, device_id: u64) {
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        if gpu.node.dev_id() != device_id {
            return;
        }
        let outputs: Vec<Output> = gpu
            .outputs
            .values()
            .map(|entry| entry.output.clone())
            .collect();
        for output in outputs {
            state.remove_output(&output);
        }
        self.gpu = None;
        info!(device_id, "DRM 设备移除");
        after_output_change(state);
    }

    /// 输出热插拔：重新枚举本 GPU 的 connector
    ///
    /// 内核在插拔显示器时只会给 DRM 设备发 udev `change`，不会新增/移除设备节点，
    /// 所以必须在这里重新读 connector 状态：断开的输出摘掉，新连上的补建。
    fn rescan_outputs(&mut self, state: &mut AosState, dh: &DisplayHandle, device_id: u64) {
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        if gpu.node.dev_id() != device_id {
            return;
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };

        let connected: Vec<connector::Handle> = match gpu.device.resource_handles() {
            Ok(resources) => resources
                .connectors()
                .iter()
                .copied()
                .filter(|handle| {
                    gpu.device
                        .get_connector(*handle, false)
                        .map(|info| info.state() == connector::State::Connected)
                        .unwrap_or(false)
                })
                .collect(),
            Err(error) => {
                warn!(%error, "读取 DRM 资源失败");
                return;
            }
        };

        let stale: Vec<crtc::Handle> = gpu
            .outputs
            .iter()
            .filter(|(_, entry)| !connected.contains(&entry.connector))
            .map(|(crtc, _)| *crtc)
            .collect();
        info!(connected = connected.len(), stale = stale.len(), "重扫 connector");
        for crtc in stale {
            if let Some(entry) = gpu.outputs.remove(&crtc) {
                info!(name = %entry.output.name(), "显示器断开，移除输出");
                state.remove_output(&entry.output);
            }
        }

        build_outputs(gpu, renderer, state, dh);
        after_output_change(state);
    }

    /// 会话暂停：释放 DRM 资源，合成器不再出图
    fn session_paused(&mut self, state: &mut AosState) {
        info!("会话暂停，释放 DRM 输出");
        self.libinput.suspend();
        if let Some(gpu) = self.gpu.as_mut() {
            for entry in gpu.outputs.values() {
                state.remove_output(&entry.output);
            }
            gpu.outputs.clear();
            gpu.device.pause();
        }
        after_output_change(state);
    }

    /// 会话恢复：重新激活设备并重建输出
    fn session_activated(&mut self, state: &mut AosState, dh: &DisplayHandle) {
        info!("会话恢复，重建 DRM 输出");
        if let Err(error) = self.libinput.resume() {
            warn!(?error, "libinput 恢复失败");
        }
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        if let Err(error) = gpu.device.activate(true) {
            warn!(%error, "激活 DRM 设备失败");
            return;
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        build_outputs(gpu, renderer, state, dh);
        after_output_change(state);
    }

    /// 渲染一帧到所有输出
    fn render(&mut self, state: &mut AosState) -> anyhow::Result<()> {
        // 先把已完成的 page-flip 回填给 swapchain，否则缓冲槽很快就耗尽
        let completed: Vec<crtc::Handle> = self.vblank_crtcs.borrow_mut().drain(..).collect();

        let Some(gpu) = self.gpu.as_mut() else {
            return Ok(());
        };
        let Some(renderer) = self.renderer.as_mut() else {
            return Ok(());
        };
        if gpu.outputs.is_empty() {
            return Ok(());
        }

        // 截图请求：先离屏渲染一份同样的画面再回读给客户端
        if state.screencopy.has_pending() {
            if let Some(name) = state.primary_name() {
                if let Some(rect) = state.output_rect(&name) {
                    // `output_rect` 给的是逻辑尺寸；离屏纹理与回读都按物理像素，
                    // 漏掉这一步会把 2 倍桌面只画进左上四分之一（其余全黑）。
                    let size = render::physical_size(rect.size, render::output_scale(state, &name));
                    if let Err(error) =
                        render::render_offscreen(state, renderer, &name, rect.loc, size)
                    {
                        debug!(%error, "离屏截图渲染失败");
                    }
                }
            }
        }

        // 镜像模式：先把主屏整帧渲进离屏缓冲，第二屏直接投这张图
        if let Err(error) = render::update_mirror_texture(state, renderer) {
            debug!(%error, "更新镜像缓冲失败");
        }

        for crtc in completed {
            if let Some(entry) = gpu.outputs.get_mut(&crtc) {
                match entry.compositor.frame_submitted() {
                    // 拿到 Some 说明确实完成了一次 flip，可以排下一帧
                    Ok(Some(())) => {
                        entry.pending = false;
                        entry.pending_since = None;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        debug!(%error, "回填已提交帧失败");
                        entry.pending = false;
                        entry.pending_since = None;
                    }
                }
            }
        }

        // 每个输出只绘制自己那一块虚拟桌面
        state.finish_workspace_anim();
        let mut submitted = false;

        for entry in gpu.outputs.values_mut() {
            // 上一帧还没 flip 完成时不能准备新帧：queue_frame 会覆盖尚未提交的帧，
            // 这一帧的 damage 就被永久丢掉（HUD 只剩顶部一条正是这个原因）。
            //
            // simpledrm / 虚拟输出上，page-flip 完成事件偶尔会丢；此时 pending 会永远为真，
            // 输出就再也不出帧——表现为「画面冻结、状态都变了但屏幕不动」。
            // 超过 500ms 仍未完成就认为事件丢了，清掉 pending 重排一帧。
            if entry.pending {
                let stuck = entry
                    .pending_since
                    .map(|at| at.elapsed() > Duration::from_millis(500))
                    .unwrap_or(true);
                if !stuck {
                    continue;
                }
                warn!(name = %entry.output.name(), "page-flip 完成事件超时，重置输出");
                entry.pending = false;
                entry.pending_since = None;
                entry.compositor.reset_buffer_ages();
            }
            let name = entry.output.name();
            let (viewport, _size) = match state.output_rect(&name) {
                Some(rect) => (rect.loc, rect.size),
                None => continue,
            };
            let elements = render::collect_elements(state, renderer, &name, viewport);
            let result = match entry.compositor.render_frame(
                renderer,
                &elements,
                render::background(state),
                FrameFlags::DEFAULT,
            ) {
                Ok(result) => result,
                Err(error) => {
                    debug!(%error, %name, "准备 DRM 帧失败");
                    entry.compositor.reset_buffer_ages();
                    continue;
                }
            };

            if result.is_empty {
                continue;
            }

            // GL 渲染是异步的：没有可导出的 fence 时必须等命令执行完再提交 flip，
            // 否则可能翻出只画了一半的缓冲（表现为 HUD 只剩顶部一条、其余仍是黑的）。
            if result.needs_sync() {
                if let PrimaryPlaneElement::Swapchain(element) = &result.primary_element {
                    if let Err(error) = element.sync.wait() {
                        debug!(%error, %name, "等待渲染同步失败");
                    }
                }
            }

            // queue_frame 内部会提交原子请求；commit_frame 只用于「提交挂起」的特殊场景，
            // 这里再调一次会因为 next_frame 已被取走而报 EmptyFrame。
            if let Err(error) = entry.compositor.queue_frame(()) {
                warn!(%error, "提交 DRM 帧失败");
                entry.compositor.reset_buffer_ages();
                continue;
            }
            entry.pending = true;
            entry.pending_since = Some(std::time::Instant::now());
            submitted = true;
        }

        if submitted && !self.ready_notified {
            self.ready_notified = true;
            notify_ready();
        }
        Ok(())
    }
}

impl LoopData {
    /// 一次完整迭代：接入客户端 → 分发 → 渲染 → IPC
    fn frame(&mut self) -> anyhow::Result<()> {
        if let Some(stream) = self.socket.accept()? {
            self.display
                .handle()
                .insert_client(stream, Arc::new(ClientState::default()))?;
        }
        self.display.dispatch_clients(&mut self.state)?;
        self.display.flush_clients()?;

        ipc_bridge::poll(&mut self.state);

        if let Err(error) = self.idle_loop.dispatch(Duration::ZERO, &mut self.state) {
            debug!(%error, "空闲事件循环出错");
        }

        let time = self.state.elapsed_ms();
        // 先出帧再回 frame 回调：回调语义是「上一帧已上屏」。
        // 反过来的话客户端会在本帧渲染前就收到通知，立刻又提交一帧，
        // 空转成常驻 CPU 占用，还可能撞上尚未完成 flip 的 pending 窗口。
        self.backend.render(&mut self.state)?;
        render::send_frame_callbacks(&self.state, time);
        Ok(())
    }
}

/// 启动 DRM 后端主循环
pub fn run(
    display: Display<AosState>,
    state: AosState,
    socket: ListeningSocket,
    idle_loop: EventLoop<'static, AosState>,
) -> anyhow::Result<()> {
    let mut event_loop: EventLoop<'static, LoopData> = EventLoop::try_new()?;
    let handle = event_loop.handle();

    let (session, session_notifier) = LibSeatSession::new()
        .map_err(|error| anyhow::anyhow!("libseat 会话初始化失败：{error}"))?;
    let seat_name = session.seat();
    info!(%seat_name, "libseat 会话就绪");

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat_name)
        .map_err(|()| anyhow::anyhow!("libinput 绑定 seat 失败"))?;

    let backend = DrmBackend::new(session, libinput.clone());
    let mut data = LoopData {
        display,
        state,
        backend,
        socket,
        idle_loop,
    };

    // XWayland 事件源挂到每帧排空的 idle 循环上
    let dh = data.display.handle();
    let idle_handle = data.idle_loop.handle();
    crate::xwayland::start(&mut data.state, &dh, &idle_handle);

    // 会话启停
    handle
        .insert_source(
            session_notifier,
            |event: SessionEvent, _: &mut (), data: &mut LoopData| match event {
                SessionEvent::PauseSession => data.backend.session_paused(&mut data.state),
                SessionEvent::ActivateSession => {
                    let dh = data.display.handle();
                    data.backend.session_activated(&mut data.state, &dh);
                    refresh_layer_surfaces(&mut data.state);
                }
            },
        )
        .map_err(|_| anyhow::anyhow!("注册会话事件源失败"))?;

    // 设备发现与热插拔
    let udev = UdevBackend::new(&seat_name).context("udev 后端初始化失败")?;
    let udev_handle = handle.clone();
    let initial: Vec<_> = udev
        .device_list()
        .map(|(device_id, path)| (device_id, path.to_path_buf()))
        .collect();
    handle
        .insert_source(
            udev,
            move |event: UdevEvent, _: &mut (), data: &mut LoopData| match event {
                UdevEvent::Added { device_id, path } => {
                    let dh = data.display.handle();
                    if let Err(error) = data.backend.device_added(
                        &mut data.state,
                        &dh,
                        &udev_handle,
                        device_id,
                        &path,
                    ) {
                        warn!(%error, path = %path.display(), "初始化 DRM 设备失败");
                    }
                    refresh_layer_surfaces(&mut data.state);
                }
                UdevEvent::Removed { device_id } => {
                    data.backend.device_removed(&mut data.state, device_id);
                    refresh_layer_surfaces(&mut data.state);
                }
                UdevEvent::Changed { device_id, .. } => {
                    // connector 插拔/状态变化只会走 change 事件
                    let dh = data.display.handle();
                    data.backend
                        .rescan_outputs(&mut data.state, &dh, device_id);
                    refresh_layer_surfaces(&mut data.state);
                }
            },
        )
        .map_err(|_| anyhow::anyhow!("注册 udev 事件源失败"))?;

    // 首轮扫描：优先初始化能用的第一块 GPU
    let mut initialized = false;
    for (device_id, path) in initial {
        let dh = data.display.handle();
        match data
            .backend
            .device_added(&mut data.state, &dh, &handle, device_id, &path)
        {
            Ok(()) => {
                initialized = true;
                break;
            }
            Err(error) => {
                debug!(%error, path = %path.display(), "跳过 DRM 设备");
            }
        }
    }
    if !initialized {
        warn!("未发现可用 GPU，DRM 后端空转");
    }
    if data
        .backend
        .gpu
        .as_ref()
        .map(|gpu| gpu.outputs.is_empty())
        .unwrap_or(true)
    {
        warn!("未发现已连接输出，等待热插拔");
    }
    refresh_layer_surfaces(&mut data.state);

    let libinput_backend = LibinputInputBackend::new(libinput);
    handle
        .insert_source(
            libinput_backend,
            |event, _: &mut (), data: &mut LoopData| match event {
                // 新设备接入时先按桌面习惯配置（触摸板轻点 / 自然滚动），
                // 再交给通用输入处理；libinput 后端的事件携带具体 Device 类型
                smithay::backend::input::InputEvent::DeviceAdded { mut device } => {
                    crate::input::configure_device(&mut device);
                }
                other => crate::input::handle_input_event(&mut data.state, other),
            },
        )
        .map_err(|_| anyhow::anyhow!("注册 libinput 事件源失败"))?;

    // 固定节拍出图
    let timer = Timer::from_duration(FRAME_INTERVAL);
    handle
        .insert_source(
            timer,
            |_: std::time::Instant, _: &mut (), data: &mut LoopData| {
                crate::input::tick_idle_drawers(&mut data.state);
                if let Err(error) = data.frame() {
                    warn!(%error, "DRM 渲染循环出错");
                }
                TimeoutAction::ToDuration(FRAME_INTERVAL)
            },
        )
        .map_err(|_| anyhow::anyhow!("注册渲染定时器失败"))?;

    info!("DRM 后端进入主循环");
    loop {
        event_loop.dispatch(None, &mut data)?;
    }
}

/// 枚举 connector 并建立输出
fn build_outputs(
    gpu: &mut Gpu,
    renderer: &mut GlesRenderer,
    state: &mut AosState,
    dh: &DisplayHandle,
) {
    let resources = match gpu.device.resource_handles() {
        Ok(resources) => resources,
        Err(error) => {
            warn!(%error, "读取 DRM 资源失败");
            return;
        }
    };

    let candidates: Vec<crtc::Handle> = resources.crtcs().to_vec();
    let connected_names: Vec<String> = resources
        .connectors()
        .iter()
        .filter_map(|handle| gpu.device.get_connector(*handle, false).ok())
        .filter(|info| info.state() == connector::State::Connected)
        .map(|info| info.interface().as_str().to_string())
        .collect();
    info!(?connected_names, "扫描 connector");
    let gbm = gpu.gbm.clone();
    let cursor_size = gpu.device.cursor_size();
    let renderer_formats = renderer.dmabuf_formats();

    for conn_handle in resources.connectors().iter().copied() {
        if gpu
            .outputs
            .values()
            .any(|entry| entry.connector == conn_handle)
        {
            continue;
        }

        let conn = match gpu.device.get_connector(conn_handle, true) {
            Ok(conn) => conn,
            Err(error) => {
                warn!(?conn_handle, %error, "读取 connector 失败");
                continue;
            }
        };
        if conn.state() != connector::State::Connected {
            continue;
        }
        let Some(mode) = pick_mode(&conn) else {
            warn!(name = conn.interface().as_str(), "connector 没有可用模式");
            continue;
        };

        let used: Vec<crtc::Handle> = gpu.outputs.keys().copied().collect();
        let Some(crtc_handle) = pick_crtc(&gpu.device, &conn, &used, &candidates) else {
            warn!(name = conn.interface().as_str(), "没有空闲 CRTC");
            continue;
        };

        let surface = match gpu.device.create_surface(crtc_handle, mode, &[conn_handle]) {
            Ok(surface) => surface,
            Err(error) => {
                warn!(name = conn.interface().as_str(), %error, "创建 DRM surface 失败");
                continue;
            }
        };

        // 按面板物理尺寸决定缩放倍数：高 DPI 屏若按 1:1 渲染，字号与光标都会小到看不清
        let (mm_width, mm_height) = conn.size().unwrap_or((0, 0));
        let scale = crate::scale::detect(
            (mode.size().0 as u32, mode.size().1 as u32),
            (mm_width, mm_height),
        );

        let entry = match make_output(
            &gbm,
            gpu.node,
            conn_handle,
            &conn,
            mode,
            surface,
            &renderer_formats,
            cursor_size,
            scale,
        ) {
            Ok(entry) => entry,
            Err(error) => {
                warn!(name = conn.interface().as_str(), %error, "创建输出失败");
                continue;
            }
        };

        info!(
            name = entry.output.name(),
            width = mode.size().0,
            height = mode.size().1,
            scale,
            "输出已启用"
        );
        state.add_output(dh, entry.output.clone(), scale);
        gpu.outputs.insert(crtc_handle, entry);
    }
}

/// 输出集合变化后重排窗口与 layer，并把新的可用尺寸通知 Shell
fn after_output_change(state: &mut AosState) {
    refresh_layer_surfaces(state);
    crate::input::relayout(state);
    if let Some(primary) = state.primary_output() {
        let (size, scale) = (primary.size(), primary.scale);
        ipc_bridge::broadcast_output(state, size.w, size.h, scale);
    }
}

/// 组装单个输出及其 `DrmCompositor`
#[allow(clippy::too_many_arguments)]
fn make_output(
    gbm: &GbmDevice<DrmDeviceFd>,
    node: DrmNode,
    connector: connector::Handle,
    conn: &connector::Info,
    mode: smithay::reexports::drm::control::Mode,
    surface: DrmSurface,
    renderer_formats: &smithay::backend::allocator::format::FormatSet,
    cursor_size: Size<u32, smithay::utils::Buffer>,
    scale: f64,
) -> anyhow::Result<DrmOutput> {
    let name = conn.interface().as_str().to_string();
    let (mm_width, mm_height) = conn.size().unwrap_or((0, 0));
    let output = Output::new(
        name.clone(),
        PhysicalProperties {
            size: Size::from((mm_width as i32, mm_height as i32)),
            subpixel: conn.subpixel().into(),
            make: "AOS".to_string(),
            model: name,
        },
    );

    let (width, height) = mode.size();
    let wl_mode = Mode {
        size: Size::from((width as i32, height as i32)),
        refresh: mode.vrefresh() as i32 * 1000,
    };
    output.set_preferred(wl_mode);
    output.change_current_state(
        Some(wl_mode),
        None,
        Some(smithay::output::Scale::Integer(scale.round() as i32)),
        None,
    );

    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node));
    let compositor = DrmCompositor::new(
        OutputModeSource::Auto(output.clone()),
        surface,
        None,
        allocator,
        exporter,
        [Fourcc::Argb8888, Fourcc::Xrgb8888],
        renderer_formats.clone(),
        cursor_size,
        Some(gbm.clone()),
    )
    .map_err(|error| anyhow::anyhow!("DrmCompositor 创建失败：{error}"))?;

    Ok(DrmOutput {
        connector,
        output,
        compositor,
        pending: false,
        pending_since: None,
    })
}

/// 优先首选模式，否则取分辨率最大的模式
fn pick_mode(conn: &connector::Info) -> Option<smithay::reexports::drm::control::Mode> {
    conn.modes()
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .copied()
        .or_else(|| {
            conn.modes()
                .iter()
                .max_by_key(|mode| {
                    let (width, height) = mode.size();
                    width as u32 * height as u32
                })
                .copied()
        })
}

/// connector 已绑定的 CRTC 优先，否则取第一个空闲 CRTC
fn pick_crtc(
    device: &DrmDevice,
    conn: &connector::Info,
    used: &[crtc::Handle],
    candidates: &[crtc::Handle],
) -> Option<crtc::Handle> {
    if let Some(encoder) = conn.current_encoder() {
        if let Ok(info) = device.get_encoder(encoder) {
            if let Some(crtc) = info.crtc() {
                if !used.contains(&crtc) {
                    return Some(crtc);
                }
            }
        }
    }
    candidates.iter().copied().find(|crtc| !used.contains(crtc))
}

/// 通知 systemd 合成器已就绪
fn notify_ready() {
    use sd_notify::NotifyState;
    match sd_notify::notify(false, &[NotifyState::Ready]) {
        Ok(()) => info!("已通知 systemd 就绪"),
        Err(error) => debug!(%error, "sd_notify 不可用"),
    }
}
