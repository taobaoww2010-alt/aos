//! Shell 进程主循环
//!
//! 负责：连接 Wayland、创建 layer surface、把 Slint 输出写进 wl_shm 缓冲、
//! 驱动 calloop 事件循环，并把 Wayland / IPC 事件翻译成 [`ShellEvent`]。

use std::time::Duration;

use anyhow::{Context, Result};
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::software_renderer::{PremultipliedRgbaColor, TargetPixel};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_registry,
    delegate_seat, delegate_shm, registry_handlers,
};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};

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
    keyboard: Option<WlKeyboard>,
    modifiers: Modifiers,
    keyboard_focus: bool,
    configured: bool,
    width: u32,
    height: u32,
    events: Vec<ShellEvent>,
}

/// 启动一个 Shell 组件
pub fn run<A: ShellApp + 'static>(mut app: A) -> Result<()> {
    // 每帧从 SlotPool 取新缓冲，必须用 NewBuffer 让 Slint 全量重绘
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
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

    // 覆盖 4K 双缓冲所需的空间
    let mut pool = SlotPool::new(64 * 1024 * 1024, &shm)?;

    let surface = compositor_state.create_surface(&qh);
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
    layer.set_exclusive_zone(A::exclusive_zone());
    layer.set_keyboard_interactivity(A::keyboard_interactivity());

    // 不接收指针的组件（通知层）设置空输入区域，实现点击穿透
    if !A::accept_pointer() {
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
        keyboard: None,
        modifiers: Modifiers::default(),
        keyboard_focus: false,
        configured: false,
        width: width.max(1),
        height: height.max(1),
        events: Vec::new(),
    };

    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;

    let mut last_tick = std::time::Instant::now();

    loop {
        slint::platform::update_timers_and_animations();

        if last_tick.elapsed() >= Duration::from_millis(500) {
            last_tick = std::time::Instant::now();
            state.events.push(ShellEvent::Tick);
        }

        if state.configured {
            window.set_size(slint::PhysicalSize::new(state.width, state.height));

            // wl_shm 的 stride 以字节计
            let byte_stride = state.width as i32 * 4;
            // Slint 的 render 以像素计
            let pixel_stride = state.width as usize;
            let (buffer, canvas) = pool.create_buffer(
                state.width as i32,
                state.height as i32,
                byte_stride,
                Format::Argb8888,
            )?;

            // Slint 的 TargetPixel 是 4 字节、repr(C)，与 wl_shm 缓冲一一对应
            let pixels: &mut [AosPixel] = unsafe {
                std::slice::from_raw_parts_mut(
                    canvas.as_mut_ptr() as *mut AosPixel,
                    canvas.len() / 4,
                )
            };

            // NewBuffer 模式下缓冲内容是未定义的；先清零，透明 overlay 才能正确叠加
            canvas.fill(0);

            let mut dirty = false;
            window.draw_if_needed(|renderer| {
                renderer.render(pixels, pixel_stride);
                dirty = true;
            });

            if dirty {
                buffer.attach_to(&state.surface)?;
                state
                    .surface
                    .damage_buffer(0, 0, state.width as i32, state.height as i32);
                state.surface.commit();
            }
        }

        event_loop.dispatch(Duration::from_millis(16), &mut state)?;

        let events = std::mem::take(&mut state.events);
        for event in events {
            if matches!(event, ShellEvent::Quit) {
                return Ok(());
            }
            if app.on_event(&ui, event) == ShellAction::Exit {
                return Ok(());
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

delegate_registry!(State);
delegate_compositor!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_keyboard!(State);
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
