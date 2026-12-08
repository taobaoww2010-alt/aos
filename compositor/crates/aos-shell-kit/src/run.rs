//! Shell 进程主循环
//!
//! 负责：连接 Wayland、创建 layer surface、把 Slint 输出写进 wl_shm 缓冲、
//! 驱动 calloop 事件循环，并把 Wayland / IPC 事件翻译成 [`ShellEvent`]。

use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::software_renderer::{PremultipliedRgbaColor, TargetPixel};
use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent as SlintWindowEvent};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, registry_handlers,
};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{self, ZwpTextInputV3};

use crate::app::{ShellAction, ShellApp, ShellEvent};
use crate::platform::AosPlatform;

/// 写入 wl_shm 的像素
///
/// wl_shm 的 `Argb8888` 在小端机器上的字节序是 B、G、R、A，
/// 所以这里按 BGRX 存储，Slint 侧只通过 [`TargetPixel`] 接口写入。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AosPixel([u8; 4]);

const _: () = assert!(std::mem::size_of::<AosPixel>() == 4);

impl TargetPixel for AosPixel {
    fn blend(&mut self, color: PremultipliedRgbaColor) {
        let inv = 255 - color.alpha as u32;
        self.0[2] = (color.red as u32 + self.0[2] as u32 * inv / 255) as u8;
        self.0[1] = (color.green as u32 + self.0[1] as u32 * inv / 255) as u8;
        self.0[0] = (color.blue as u32 + self.0[0] as u32 * inv / 255) as u8;
        self.0[3] = (color.alpha as u32 + self.0[3] as u32 * inv / 255) as u8;
    }

    fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self([blue, green, red, 255])
    }

    /// 窗口背景的底色必须是全透明。
    ///
    /// Slint 用 `TargetPixel::background()` 铺窗口背景色再叠加 `background: transparent`，
    /// 默认实现返回不透明黑，于是透明 overlay（例如通知层）会变成一块纯黑盖住下面的 HUD。
    fn background() -> Self {
        Self([0, 0, 0, 0])
    }
}

/// Wayland 侧状态
///
/// `compositor_state` 与 `layer` 需要在整个会话期间保持存活（持有 wl_surface 的归属），
/// 即使当前没有直接读取。
#[allow(dead_code)]
struct State {
    registry_state: RegistryState,
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    layer: LayerSurface,
    surface: WlSurface,
    window: Rc<MinimalSoftwareWindow>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    /// 输入法上下文；只有 `wants_text_input()` 的组件才创建
    text_input: Option<ZwpTextInputV3>,
    /// 是否已向输入法发送 enable
    ime_enabled: bool,
    /// 上次同步给输入法的光标矩形
    ime_cursor: Option<(i32, i32, i32, i32)>,
    /// 输入法在一帧内累积的改动，`done` 时一次性交给组件
    pending_preedit: Option<String>,
    pending_commit: Option<String>,
    modifiers: Modifiers,
    keyboard_focus: bool,
    configured: bool,
    /// 输出缩放倍数：缓冲区按逻辑尺寸 × 该值渲染
    scale: i32,
    width: u32,
    height: u32,
    /// 上次同步给 Slint 的窗口尺寸，避免每轮都触发重绘
    last_size: Option<slint::PhysicalSize>,
    /// 软件渲染暂存区：只有真的需要重绘时才创建 wl_shm 缓冲
    pixels: Vec<AosPixel>,
    events: Vec<ShellEvent>,
    /// 上次下发的输入区域；`None` 表示整个 surface 可点击
    applied_region: Option<Option<(i32, i32, i32, i32)>>,
}

/// 主输出逻辑尺寸缓存
///
/// 三栏布局按屏幕宽度的比例切分，`ShellApp::size` / `exclusive_zone` /
/// `margin` 需要知道实际屏幕尺寸。`run` 在创建 layer surface 前探测一次。
static SCREEN_SIZE: OnceLock<(i32, i32)> = OnceLock::new();

/// 主输出逻辑尺寸；未探测到（例如无 Wayland 输出）时按 1024×768 处理
pub fn screen_size() -> (i32, i32) {
    SCREEN_SIZE.get().copied().unwrap_or((1024, 768))
}

/// 通过一次独立的 Wayland 往返读取主输出的逻辑尺寸与缩放倍数
fn probe_output() -> Option<(i32, i32, i32)> {
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::wl_output;
    use wayland_client::protocol::wl_registry;

    struct Probe {
        physical: Option<(i32, i32)>,
        scale: i32,
    }

    impl Dispatch<wl_output::WlOutput, ()> for Probe {
        fn event(
            state: &mut Self,
            _proxy: &wl_output::WlOutput,
            event: wl_output::Event,
            _data: &(),
            _conn: &Connection,
            _qh: &QueueHandle<Self>,
        ) {
            match event {
                wl_output::Event::Mode { width, height, .. } => {
                    state.physical = Some((width, height));
                }
                wl_output::Event::Scale { factor } => {
                    state.scale = factor.max(1);
                }
                _ => {}
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Probe {
        fn event(
            _state: &mut Self,
            _proxy: &wl_registry::WlRegistry,
            _event: <wl_registry::WlRegistry as wayland_client::Proxy>::Event,
            _data: &GlobalListContents,
            _conn: &Connection,
            _qh: &QueueHandle<Self>,
        ) {
        }
    }

    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<Probe>(&conn).ok()?;
    let qh = queue.handle();
    let _output = globals
        .bind::<wl_output::WlOutput, _, _>(&qh, 1..=4, ())
        .ok()?;
    let mut probe = Probe {
        physical: None,
        scale: 1,
    };
    queue.roundtrip(&mut probe).ok()?;
    // probe 连接用完即弃，服务端会随之清理 wl_output
    let (width, height) = probe.physical?;
    let scale = probe.scale.max(1);
    Some((width / scale, height / scale, scale))
}

/// 启动一个 Shell 组件
pub fn run<A: ShellApp + 'static>(mut app: A) -> Result<()> {
    // 缩放倍数与逻辑屏幕尺寸必须在创建 Slint 组件之前确定：
    // 界面里的字号、间距都是逻辑像素，由 Slint 按缩放倍数换算成物理像素。
    let (screen_w, screen_h, scale) = probe_output().unwrap_or((1024, 768, 1));
    let _ = SCREEN_SIZE.set((screen_w, screen_h));

    // 全屏动态背景可以按更低倍数渲染，由合成器放大，省下像素填充与共享内存拷贝
    let scale = A::render_scale().unwrap_or(scale).clamp(1, 4);

    // 每帧从 SlotPool 取新缓冲，必须用 NewBuffer 让 Slint 全量重绘
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    // Slint 没有直接设置缩放的公开接口，通过 ScaleFactorChanged 事件下发初始缩放
    window.dispatch_event(SlintWindowEvent::ScaleFactorChanged {
        scale_factor: scale as f32,
    });
    slint::platform::set_platform(Box::new(AosPlatform::new(window.clone())))
        .map_err(|e| anyhow::anyhow!("Slint 平台初始化失败：{e}"))?;
    let ui = A::build_ui();

    let conn = Connection::connect_to_env().context("无法连接 Wayland 显示")?;
    let (globals, event_queue) = registry_queue_init::<State>(&conn)?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let shm = Shm::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh)?;
    let registry_state = RegistryState::new(&globals);

    // 只有真正有文本输入的组件才绑定输入法，避免 fcitx5 为纯展示层抢键盘
    let text_input = if A::wants_text_input() {
        seat_state.seats().next().and_then(|seat| {
            globals
                .bind::<ZwpTextInputManagerV3, _, _>(&qh, 1..=1, ())
                .ok()
                .map(|manager| manager.get_text_input(&seat, &qh, ()))
        })
    } else {
        None
    };

    // 覆盖 4K 双缓冲所需的空间
    let mut pool = SlotPool::new(64 * 1024 * 1024, &shm)?;

    let surface = compositor_state.create_surface(&qh);
    // 缓冲按缩放倍数放大，合成器据此还原成逻辑尺寸
    surface.set_buffer_scale(scale);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface.clone(),
        A::layer(),
        Some(A::namespace()),
        None,
    );

    layer.set_anchor(A::anchor());
    let (width, height) = A::size();
    layer.set_size(width, height);
    let (top, right, bottom, left) = A::margin();
    if (top, right, bottom, left) != (0, 0, 0, 0) {
        layer.set_margin(top, right, bottom, left);
    }
    layer.set_exclusive_zone(A::exclusive_zone());
    layer.set_keyboard_interactivity(A::keyboard_interactivity());

    // 不接收指针的组件（通知层）设置空输入区域，实现点击穿透
    let fixed_region = !A::accept_pointer();
    if fixed_region {
        let region: WlRegion = compositor_state.wl_compositor().create_region(&qh, ());
        surface.set_input_region(Some(&region));
        region.destroy();
    }

    layer.commit();

    let mut state = State {
        registry_state,
        compositor_state,
        output_state,
        seat_state,
        shm,
        layer,
        surface,
        window: window.clone(),
        keyboard: None,
        pointer: None,
        text_input,
        ime_enabled: false,
        ime_cursor: None,
        pending_preedit: None,
        pending_commit: None,
        modifiers: Modifiers::default(),
        keyboard_focus: false,
        configured: false,
        scale,
        width: width.max(1),
        height: height.max(1),
        last_size: None,
        pixels: Vec::new(),
        events: Vec::new(),
        applied_region: if fixed_region {
            // 空区域已在启动时下发，之后不再更新
            Some(Some((0, 0, 0, 0)))
        } else {
            None
        },
    };

    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;

    let mut last_tick = std::time::Instant::now();
    let mut last_frame = std::time::Instant::now();

    loop {
        slint::platform::update_timers_and_animations();

        if last_tick.elapsed() >= Duration::from_millis(500) {
            last_tick = std::time::Instant::now();
            state.events.push(ShellEvent::Tick);
        }

        if let Some(interval) = A::frame_interval() {
            if last_frame.elapsed() >= interval {
                last_frame = std::time::Instant::now();
                state.events.push(ShellEvent::Frame);
            }
        }

        if state.configured {
            // configure 下发的是逻辑尺寸，缓冲按缩放倍数的物理像素渲染
            let scale = state.scale.max(1) as u32;
            let phys_w = state.width * scale;
            let phys_h = state.height * scale;
            // set_size 会请求重绘，尺寸没变时不要每轮都调用
            let size = slint::PhysicalSize::new(phys_w, phys_h);
            if state.last_size != Some(size) {
                state.last_size = Some(size);
                window.set_size(size);
            }

            // 先渲染到内存暂存区；只有真的需要重绘时才创建 wl_shm 缓冲，
            // 避免空闲时每轮都 create/destroy buffer（会引发 delete_id 事件风暴）
            let pixels_len = phys_w as usize * phys_h as usize;
            if state.pixels.len() != pixels_len {
                state.pixels = vec![AosPixel([0; 4]); pixels_len];
            }

            let mut dirty = false;
            window.draw_if_needed(|renderer| {
                // NewBuffer 模式下缓冲内容是未定义的；先清零，透明 overlay 才能正确叠加
                state.pixels.fill(AosPixel([0; 4]));
                renderer.render(&mut state.pixels, phys_w as usize);
                dirty = true;
            });

            if dirty {
                let (buffer, canvas) = pool.create_buffer(
                    phys_w as i32,
                    phys_h as i32,
                    phys_w as i32 * 4,
                    Format::Argb8888,
                )?;
                let destination: &mut [AosPixel] = unsafe {
                    std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut AosPixel, pixels_len)
                };
                destination.copy_from_slice(&state.pixels);
                buffer.attach_to(&state.surface)?;
                state
                    .surface
                    .damage_buffer(0, 0, phys_w as i32, phys_h as i32);
                state.surface.commit();
            }
        }

        // 有动画时 16ms 一轮保证流畅；否则放慢轮询，Wayland 事件仍会立即唤醒
        let mut timeout = if window.window().has_active_animations() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(100)
        };
        // 自驱动画按帧间隔唤醒，避免等满整段 timeout 才推进一帧
        if let Some(interval) = A::frame_interval() {
            timeout = timeout.min(interval);
        }
        event_loop.dispatch(timeout, &mut state)?;

        let events = std::mem::take(&mut state.events);
        for event in events {
            if matches!(event, ShellEvent::Quit) {
                return Ok(());
            }
            if app.on_event(&ui, event) == ShellAction::Exit {
                return Ok(());
            }
        }

        // 输入法生命周期：焦点进入时 enable 并同步光标矩形，
        // 失焦时 disable，让 fcitx5 立刻释放键盘 grab。
        if let Some(text_input) = state.text_input.as_ref() {
            if state.keyboard_focus {
                let cursor = app.text_cursor().unwrap_or((0, 0, 0, 0));
                if !state.ime_enabled {
                    state.ime_enabled = true;
                    state.ime_cursor = Some(cursor);
                    text_input.enable();
                    if cursor != (0, 0, 0, 0) {
                        let (x, y, width, height) = cursor;
                        text_input.set_cursor_rectangle(x, y, width, height);
                    }
                    text_input.commit();
                } else if state.ime_cursor != Some(cursor) {
                    state.ime_cursor = Some(cursor);
                    let (x, y, width, height) = cursor;
                    text_input.set_cursor_rectangle(x, y, width, height);
                    text_input.commit();
                }
            } else if state.ime_enabled {
                state.ime_enabled = false;
                state.ime_cursor = None;
                text_input.disable();
                text_input.commit();
            }
        }

        // 组件可以随内容变化收放可点击区域（通知卡片），其余区域保持点击穿透
        if !fixed_region {
            let desired = app.input_region();
            if state.applied_region != Some(desired) {
                match desired {
                    Some((x, y, width, height)) => {
                        let region: WlRegion = state
                            .compositor_state
                            .wl_compositor()
                            .create_region(&qh, ());
                        region.add(x, y, width.max(0), height.max(0));
                        state.surface.set_input_region(Some(&region));
                        region.destroy();
                    }
                    // `None` 表示整个 surface 可点击，清掉输入区域
                    None => state.surface.set_input_region(None),
                }
                // 输入区域是双缓冲状态，必须 commit 才生效
                state.surface.commit();
                state.applied_region = Some(desired);
            }
        }
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers!(OutputState, SeatState);
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &WlSurface,
        _scale_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &WlSurface,
        _transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &WlSurface,
        _output: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &WlSurface,
        _output: &WlOutput,
    ) {
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _output: WlOutput) {}

    fn update_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _output: WlOutput) {}

    fn output_destroyed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _output: WlOutput) {
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.events.push(ShellEvent::Quit);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        // sctk 已在内部 ack，这里只记录新尺寸
        self.configured = true;
        let (width, height) = configure.new_size;
        tracing::info!(width, height, "收到 layer configure");
        if width > 0 {
            self.width = width;
        }
        if height > 0 {
            self.height = height;
        }
        self.events.push(ShellEvent::Configure {
            width: self.width,
            height: self.height,
        });
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(error) => tracing::warn!(%error, "无法创建键盘对象"),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            match self.seat_state.get_pointer(qh, &seat) {
                Ok(pointer) => self.pointer = Some(pointer),
                Err(error) => tracing::warn!(%error, "无法创建指针对象"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
            if self.keyboard_focus {
                self.keyboard_focus = false;
                self.events.push(ShellEvent::KeyboardFocus(false));
            }
        }
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
        if !self.keyboard_focus {
            self.keyboard_focus = true;
            self.events.push(ShellEvent::KeyboardFocus(true));
        }
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &WlSurface,
        _serial: u32,
    ) {
        if self.keyboard_focus {
            self.keyboard_focus = false;
            self.events.push(ShellEvent::KeyboardFocus(false));
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        self.events.push(ShellEvent::Key {
            keysym: event.keysym,
            text: event.utf8,
            modifiers: self.modifiers,
        });
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _layout: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl Dispatch<WlRegion, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegion,
        _event: <WlRegion as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

/// 指针事件转成 Slint 的窗口事件
///
/// 坐标由 wl_pointer 给出，已经是 surface 局部坐标（scale 1.0）。
impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if event.surface != self.surface {
                continue;
            }
            let position =
                slint::LogicalPosition::new(event.position.0 as f32, event.position.1 as f32);
            let window_event = match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    SlintWindowEvent::PointerMoved { position }
                }
                PointerEventKind::Leave { .. } => SlintWindowEvent::PointerExited,
                PointerEventKind::Press { button, .. } => {
                    // 只处理左键（BTN_LEFT = 0x110）
                    if button != 0x110 {
                        continue;
                    }
                    SlintWindowEvent::PointerPressed {
                        position,
                        button: PointerEventButton::Left,
                    }
                }
                PointerEventKind::Release { button, .. } => {
                    if button != 0x110 {
                        continue;
                    }
                    SlintWindowEvent::PointerReleased {
                        position,
                        button: PointerEventButton::Left,
                    }
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => SlintWindowEvent::PointerScrolled {
                    position,
                    delta_x: horizontal.absolute as f32,
                    delta_y: vertical.absolute as f32,
                },
            };
            self.window.dispatch_event(window_event);
        }
    }
}
impl Dispatch<ZwpTextInputManagerV3, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwpTextInputManagerV3,
        _event: <ZwpTextInputManagerV3 as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

/// 输入法事件：`preedit_string` / `commit_string` 先累积，`done` 时成帧下发，
/// 组件只需处理「预编辑变化」和「上屏」两个语义事件。
impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ZwpTextInputV3,
        event: <ZwpTextInputV3 as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::PreeditString { text, .. } => {
                state.pending_preedit = Some(text.unwrap_or_default());
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                state.pending_commit = Some(text.unwrap_or_default());
            }
            zwp_text_input_v3::Event::Done { .. } => {
                if let Some(preedit) = state.pending_preedit.take() {
                    state.events.push(ShellEvent::Preedit(preedit));
                }
                if let Some(commit) = state.pending_commit.take() {
                    state.events.push(ShellEvent::Commit(commit));
                }
            }
            _ => {}
        }
    }
}

delegate_registry!(State);
delegate_compositor!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_keyboard!(State);
delegate_pointer!(State);
delegate_shm!(State);
delegate_layer!(State);

// 让 `Dispatch` 的泛型参数在编译期被使用，避免 unused import 警告
const _: fn() = || {
    fn assert_dispatch<
        T: Dispatch<wayland_client::protocol::wl_registry::WlRegistry, GlobalListContents>,
    >() {
    }
    let _ = assert_dispatch::<State>;
};
