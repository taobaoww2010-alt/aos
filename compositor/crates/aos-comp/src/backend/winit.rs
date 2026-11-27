//! winit 嵌套后端
//!
//! 在已有 Wayland/X11 会话里开一个窗口跑合成器，用于日常回归调试。
//! 逻辑与 C0 一致，只是整体从 `main.rs` 搬到这里，并补上一个 `wl_output`。

use std::sync::Arc;
use std::time::Duration;

use ::winit::platform::pump_events::PumpStatus;
use smithay::backend::input::InputEvent;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::wayland_server::{Display, DisplayHandle, ListeningSocket};
use smithay::utils::{Physical, Size, Transform};
use tracing::info;

use crate::backend::refresh_layer_surfaces;
use crate::state::{AosState, ClientState};
use crate::{ipc_bridge, render};

/// 提交 damage 时假定的缓冲年龄
///
/// winit 的 EGL surface 不暴露缓冲年龄，按常见的双缓冲取 2：
/// 相当于同时重绘上一帧与本帧的 damage，避免读到两帧前的旧内容。
const BUFFER_AGE: usize = 2;

/// 创建与当前窗口尺寸匹配的 `wl_output`
///
/// 全局由 `AosState::add_output` 统一创建，这里只准备模式与属性。
fn create_output(size: Size<i32, Physical>, scale: f64) -> Output {
    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: Size::from((0, 0)),
            subpixel: Subpixel::Unknown,
            make: "AOS".to_string(),
            model: "winit".to_string(),
        },
    );
    let mode = Mode {
        size,
        refresh: 60_000,
    };
    output.set_preferred(mode);
    output.change_current_state(Some(mode), None, Some(Scale::Integer(scale.round() as i32)), None);
    output
}

/// 让嵌套窗口拿到 X11 输入焦点
///
/// winit 的 `focus_window` 只给窗口管理器发 `_NET_ACTIVE_WINDOW`；Xvfb 这类没有
/// 窗口管理器的环境没人处理，键盘事件会全部落到根窗口，因此这里直接调 XSetInputFocus。
fn force_x11_focus(window: &::winit::window::Window) {
    use ::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection;

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Xlib(xlib) = handle.as_raw() else {
        return;
    };
    let Ok((conn, _)) = x11rb::connect(None) else {
        return;
    };
    let result = x11rb::protocol::xproto::set_input_focus(
        &conn,
        x11rb::protocol::xproto::InputFocus::PARENT,
        xlib.window as u32,
        x11rb::CURRENT_TIME,
    );
    if let Err(error) = result {
        tracing::warn!(%error, "设置 X11 输入焦点失败");
        return;
    }
    let _ = conn.flush();
}

/// 启动 winit 嵌套后端主循环
pub fn run(
    mut display: Display<AosState>,
    mut state: AosState,
    socket: ListeningSocket,
    mut idle_loop: EventLoop<'static, AosState>,
) -> anyhow::Result<()> {
    let (mut backend, mut event_loop) =
        winit::init::<GlesRenderer>().map_err(|e| anyhow::anyhow!("winit 后端初始化失败：{e}"))?;
    info!("winit 嵌套后端初始化完成");

    let dh: DisplayHandle = display.handle();
    // 嵌套后端拿不到面板物理尺寸，按窗口分辨率（或 AOS_SCALE）选缩放倍数
    let size = backend.window_size();
    let scale = crate::scale::detect((size.w as u32, size.h as u32), (0, 0));
    let output = create_output(size, scale);
    state.add_output(&dh, output.clone(), scale);

    // XWayland 事件源挂到每帧排空的 idle 循环上
    crate::xwayland::start(&mut state, &dh, &idle_loop.handle());

    let mut damage_tracker =
        OutputDamageTracker::new(backend.window_size(), scale, Transform::Flipped180);

    // Xvfb 这类没有窗口管理器的环境不会把焦点交给新窗口，键盘事件会全部丢给根窗口；
    // 启动时主动设置一次焦点，之后每次指针按下再设置，等价于窗口管理器的点击聚焦。
    backend.window().focus_window();
    force_x11_focus(backend.window());
    let mut request_focus = false;

    loop {
        let status = event_loop.dispatch_new_events(|event| {
            if let WinitEvent::Input(input) = event {
                if matches!(input, InputEvent::PointerButton { .. }) {
                    request_focus = true;
                }
                crate::input::handle_input_event(&mut state, input);
            }
        });

        if request_focus {
            request_focus = false;
            backend.window().focus_window();
            force_x11_focus(backend.window());
        }

        // 排空空闲计时器：有输入时已由 handle_input_event 重置
        if let Err(error) = idle_loop.dispatch(Duration::ZERO, &mut state) {
            tracing::warn!(%error, "空闲事件循环出错");
        }

        if let PumpStatus::Exit(_) = status {
            info!("嵌套窗口关闭，合成器退出");
            break;
        }

        let size = backend.window_size();
        if state.output_size != size {
            state.output_size = size;
            let mode = Mode {
                size,
                refresh: 60_000,
            };
            output.change_current_state(Some(mode), None, Some(Scale::Integer(scale.round() as i32)), None);
            ipc_bridge::broadcast_output(&mut state, size.w, size.h, scale);
            refresh_layer_surfaces(&mut state);
            crate::input::relayout(&mut state);
            damage_tracker = OutputDamageTracker::new(size, scale, Transform::Flipped180);
        }

        state.finish_workspace_anim();

        let damage = {
            let (renderer, mut framebuffer) = backend.bind()?;
            let output = state.primary_name().unwrap_or_default();
            let viewport = state
                .output_rect(&output)
                .map(|rect| rect.loc)
                .unwrap_or_default();
            let damage = render::render(
                &mut state,
                renderer,
                &mut framebuffer,
                &mut damage_tracker,
                render::Target {
                    name: &output,
                    viewport,
                    size,
                },
                BUFFER_AGE,
            )?;

            // 必须在 submit 之前完成客户端事件分发
            if let Some(stream) = socket.accept()? {
                display
                    .handle()
                    .insert_client(stream, Arc::new(ClientState::default()))?;
            }
            display.dispatch_clients(&mut state)?;
            display.flush_clients()?;
            damage
        };

        let time = state.elapsed_ms();
        render::send_frame_callbacks(&state, time);

        // 没有变化就不交换缓冲，省掉一次拷贝
        if !damage.is_empty() {
            backend.submit(Some(&damage))?;
        }

        ipc_bridge::poll(&mut state);
    }

    Ok(())
}
