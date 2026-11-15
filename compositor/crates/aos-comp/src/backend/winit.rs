//! winit 嵌套后端
//!
//! 在已有 Wayland/X11 会话里开一个窗口跑合成器，用于日常回归调试。
//! 逻辑与 C0 一致，只是整体从 `main.rs` 搬到这里，并补上一个 `wl_output`。

use std::sync::Arc;

use ::winit::platform::pump_events::PumpStatus;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::wayland_server::{Display, DisplayHandle, ListeningSocket};
use smithay::utils::{Physical, Rectangle, Size};
use tracing::info;

use crate::backend::refresh_layer_surfaces;
use crate::state::{AosState, ClientState};
use crate::{ipc_bridge, render};

/// 创建与当前窗口尺寸匹配的 `wl_output`
///
/// 全局由 `AosState::add_output` 统一创建，这里只准备模式与属性。
fn create_output(size: Size<i32, Physical>) -> Output {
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
    output.change_current_state(Some(mode), None, Some(Scale::Integer(1)), None);
    output
}

/// 启动 winit 嵌套后端主循环
pub fn run(
    mut display: Display<AosState>,
    mut state: AosState,
    socket: ListeningSocket,
) -> anyhow::Result<()> {
    let (mut backend, mut event_loop) =
        winit::init::<GlesRenderer>().map_err(|e| anyhow::anyhow!("winit 后端初始化失败：{e}"))?;
    info!("winit 嵌套后端初始化完成");

    let dh: DisplayHandle = display.handle();
    let output = create_output(backend.window_size());
    state.add_output(&dh, output.clone(), 1.0);

    loop {
        let status = event_loop.dispatch_new_events(|event| {
            if let WinitEvent::Input(input) = event {
                crate::input::handle_input_event(&mut state, input);
            }
        });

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
            output.change_current_state(Some(mode), None, Some(Scale::Integer(1)), None);
            ipc_bridge::broadcast_output(&mut state, size.w, size.h, 1.0);
            refresh_layer_surfaces(&mut state);
        }

        let damage = Rectangle::from_size(size);

        {
            let (renderer, mut framebuffer) = backend.bind()?;
            render::render(&mut state, renderer, &mut framebuffer, size)?;

            // 必须在 submit 之前完成客户端事件分发
            if let Some(stream) = socket.accept()? {
                display
                    .handle()
                    .insert_client(stream, Arc::new(ClientState::default()))?;
            }
            display.dispatch_clients(&mut state)?;
            display.flush_clients()?;
        }

        let time = state.elapsed_ms();
        render::send_frame_callbacks(&state, time);

        backend.submit(Some(&[damage]))?;

        ipc_bridge::poll(&mut state);
    }

    Ok(())
}
