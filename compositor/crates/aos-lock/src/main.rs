//! AOS 锁屏
//!
//! 由合成器按需 spawn（Super+Ctrl+L）：以 `ext-session-lock-v1` 客户端身份
//! 接管全部输出，显示认证界面；密码通过 PAM 校验，成功后解锁并退出进程。
//!
//! 锁屏期间合成器不向其他客户端发送输入与 frame callback，本进程是唯一
//! 能收到键盘事件的客户端。

slint::include_modules!();

mod pam;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use anyhow::{Context, Result};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::platform::AosPlatform;
use aos_shell_kit::AosPixel;
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::{ComponentHandle, PhysicalSize};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_registry, delegate_seat,
    delegate_shm, registry_handlers,
};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1;
use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_surface_v1::{
    self as lock_surface, ExtSessionLockSurfaceV1,
};
use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::{
    self as session_lock, ExtSessionLockV1,
};

/// 一个输出上的锁屏 surface
struct LockOutput {
    output: WlOutput,
    lock_surface: ExtSessionLockSurfaceV1,
    surface: WlSurface,
    width: u32,
    height: u32,
    configured: bool,
}

/// 锁屏状态提示
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    /// 等待输入密码
    Password,
    /// PAM 验证中
    Verifying,
    /// 认证线程异常退出
    ThreadLost,
    /// 外部消息（PAM 返回的错误）
    External,
}

/// 按语言取文案
fn pick(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    if lang.is_en() {
        en
    } else {
        zh
    }
}

struct State {
    registry_state: RegistryState,
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    lock: ExtSessionLockV1,
    surfaces: Vec<LockOutput>,
    keyboard: Option<WlKeyboard>,
    user: String,
    password: String,
    /// 界面语言（主循环中与 `i18n::current()` 比较以便热切换）
    lang: Lang,
    /// 当前状态提示；`Prompt::External` 时使用 `status`
    prompt: Prompt,
    status: String,
    error: bool,
    auth: Option<Receiver<Result<(), String>>>,
    dirty: bool,
    /// 输出缩放倍数：缓冲按逻辑尺寸 × 该值渲染
    scale: i32,
    /// 已发出解锁请求
    unlocked: bool,
    /// 合成器销毁了锁
    finished: bool,
}

impl State {
    fn set_prompt(&mut self, prompt: Prompt, error: bool) {
        self.prompt = prompt;
        self.error = error;
        self.dirty = true;
    }

    /// 外部（PAM）返回的错误文本
    fn set_external(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.prompt = Prompt::External;
        self.error = true;
        self.dirty = true;
    }

    /// 当前状态提示，按语言取值
    fn status_text(&self) -> &str {
        match self.prompt {
            Prompt::Password => pick(self.lang, "请输入密码", "Enter password"),
            Prompt::Verifying => pick(self.lang, "验证中…", "Verifying…"),
            Prompt::ThreadLost => pick(
                self.lang,
                "认证线程异常退出",
                "Auth thread exited unexpectedly",
            ),
            Prompt::External => &self.status,
        }
    }

    /// 语言热切换：`Super+I` 改写 locale 后下一轮生效
    fn sync_lang(&mut self, ui: &Lock) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
        self.dirty = true;
    }

    /// 把密码显示成掩码
    fn masked(&self) -> String {
        "*".repeat(self.password.chars().count())
    }

    fn begin_auth(&mut self) {
        if self.password.is_empty() || self.auth.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let user = self.user.clone();
        let password = std::mem::take(&mut self.password);
        std::thread::spawn(move || {
            let _ = tx.send(pam::authenticate(&user, &password));
        });
        self.auth = Some(rx);
        self.set_prompt(Prompt::Verifying, false);
    }

    /// 检查后台认证结果
    fn poll_auth(&mut self) {
        let Some(rx) = &self.auth else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.auth = None;
                self.unlocked = true;
            }
            Ok(Err(message)) => {
                self.auth = None;
                self.set_external(message);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.auth = None;
                self.set_prompt(Prompt::ThreadLost, true);
            }
        }
    }

    fn on_key(&mut self, keysym: Keysym, text: Option<String>) {
        match keysym {
            Keysym::Return | Keysym::KP_Enter => self.begin_auth(),
            Keysym::BackSpace => {
                if self.password.pop().is_some() {
                    self.dirty = true;
                }
            }
            _ => {
                if let Some(text) = text {
                    let filtered: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if !filtered.is_empty() {
                        self.password.push_str(&filtered);
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// 创建某个输出上的锁 surface
    fn add_output(&mut self, qh: &QueueHandle<Self>, output: &WlOutput) {
        if self.surfaces.iter().any(|item| &item.output == output) {
            return;
        }
        let mode = self
            .output_state
            .info(output)
            .and_then(|info| {
                info.modes
                    .iter()
                    .find(|mode| mode.current)
                    .map(|mode| mode.dimensions)
            })
            .unwrap_or((1280, 800));

        let surface = self.compositor_state.create_surface(qh);
        surface.set_buffer_scale(self.scale.max(1));
        let lock_surface = self.lock.get_lock_surface(&surface, output, qh, ());
        tracing::info!(width = mode.0, height = mode.1, "创建锁屏 surface");
        self.surfaces.push(LockOutput {
            output: output.clone(),
            lock_surface,
            surface,
            width: mode.0.max(1) as u32,
            height: mode.1.max(1) as u32,
            configured: false,
        });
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
        _scale: i32,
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

    fn new_output(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, output: WlOutput) {
        // 输出热插拔后新输出也要被锁住
        self.add_output(qh, &output);
        self.dirty = true;
    }

    fn update_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _output: WlOutput) {}

    fn output_destroyed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: WlOutput) {
        self.surfaces
            .retain(|item| item.output != output && item.lock_surface.is_alive());
        self.dirty = true;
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
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &WlSurface,
        _serial: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        self.on_key(event.keysym, event.utf8);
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
        _modifiers: Modifiers,
        _layout: u32,
    ) {
    }
}

impl Dispatch<ExtSessionLockManagerV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ExtSessionLockManagerV1,
        _event: <ExtSessionLockManagerV1 as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ExtSessionLockV1,
        event: session_lock::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            session_lock::Event::Locked => {
                tracing::info!("合成器确认锁定");
            }
            session_lock::Event::Finished => {
                tracing::warn!("锁已被合成器销毁");
                state.finished = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ExtSessionLockSurfaceV1,
        event: lock_surface::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let lock_surface::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            proxy.ack_configure(serial);
            if let Some(item) = state
                .surfaces
                .iter_mut()
                .find(|item| &item.lock_surface == proxy)
            {
                item.width = width.max(1);
                item.height = height.max(1);
                item.configured = true;
            }
            state.dirty = true;
        }
    }
}

delegate_registry!(State);
delegate_compositor!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_keyboard!(State);
delegate_shm!(State);

/// 把所有锁屏 surface 画一遍
fn draw(state: &mut State, window: &MinimalSoftwareWindow, pool: &mut SlotPool) -> Result<()> {
    let scale = state.scale.max(1) as u32;
    for item in &state.surfaces {
        if !item.configured {
            continue;
        }
        // configure 给的是逻辑尺寸，缓冲按缩放倍数放大
        let (width, height) = (item.width * scale, item.height * scale);
        window.set_size(PhysicalSize::new(width, height));
        window.request_redraw();

        let byte_stride = width as i32 * 4;
        let (buffer, canvas) = pool
            .create_buffer(width as i32, height as i32, byte_stride, Format::Argb8888)
            .context("创建锁屏缓冲失败")?;
        // SAFETY: AosPixel 与 wl_shm 的 4 字节像素一一对应
        let pixels: &mut [AosPixel] = unsafe {
            std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut AosPixel, canvas.len() / 4)
        };
        canvas.fill(0);
        window.draw_if_needed(|renderer| {
            renderer.render(pixels, width as usize);
        });
        buffer.attach_to(&item.surface)?;
        item.surface
            .damage_buffer(0, 0, width as i32, height as i32);
        item.surface.commit();
    }
    state.dirty = false;
    Ok(())
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let conn = Connection::connect_to_env().context("无法连接 Wayland 显示")?;
    let (globals, mut event_queue) = registry_queue_init::<State>(&conn)?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let shm = Shm::bind(&globals, &qh)?;
    let registry_state = RegistryState::new(&globals);

    let manager: ExtSessionLockManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .context("合成器未提供 ext-session-lock-v1")?;
    let lock = manager.lock(&qh, ());

    let mut pool = SlotPool::new(64 * 1024 * 1024, &shm)?;

    let mut state = State {
        registry_state,
        compositor_state,
        output_state,
        seat_state,
        shm,
        lock,
        surfaces: Vec::new(),
        keyboard: None,
        user: pam::current_user(),
        password: String::new(),
        lang: i18n::current(),
        prompt: Prompt::Password,
        status: String::new(),
        error: false,
        auth: None,
        dirty: true,
        scale: 1,
        unlocked: false,
        finished: false,
    };

    // 首轮 roundtrip 让 OutputState 拿到全部输出，`new_output` 里创建锁 surface
    event_queue.roundtrip(&mut state)?;

    // 缩放倍数必须在创建 Slint 组件之前确定：锁屏界面的字号与间距都是逻辑像素
    let scale = state
        .surfaces
        .iter()
        .filter_map(|item| state.output_state.info(&item.output))
        .map(|info| info.scale_factor.max(1))
        .max()
        .unwrap_or(1);
    state.scale = scale;
    for item in &state.surfaces {
        item.surface.set_buffer_scale(scale);
    }

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    // Slint 没有直接设置缩放的公开接口，通过 ScaleFactorChanged 事件下发初始缩放
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: scale as f32,
    });
    slint::platform::set_platform(Box::new(AosPlatform::new(window.clone())))
        .map_err(|error| anyhow::anyhow!("Slint 平台初始化失败：{error}"))?;
    let lang = state.lang;
    let ui = Lock::new().expect("创建锁屏 UI 失败");
    ui.global::<Tr>().set_en(lang.is_en());
    ui.set_user(state.user.as_str().into());

    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;

    loop {
        event_loop.dispatch(Duration::from_millis(50), &mut state)?;
        state.poll_auth();
        state.sync_lang(&ui);

        if state.finished {
            tracing::warn!("锁已失效，锁屏退出");
            break;
        }
        if state.unlocked {
            tracing::info!("认证通过，请求解锁");
            state.lock.unlock_and_destroy();
            let _ = conn.flush();
            break;
        }

        if state.dirty {
            ui.set_masked(state.masked().as_str().into());
            ui.set_status(state.status_text().into());
            ui.set_error(state.error);
            ui.set_user(state.user.as_str().into());
            draw(&mut state, &window, &mut pool)?;
            let _ = conn.flush();
        }
    }

    Ok(())
}
