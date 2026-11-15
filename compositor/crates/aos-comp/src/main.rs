//! AOS 合成器主程序

mod backend;
mod handlers;
mod input;
mod ipc_bridge;
mod keybindings;
mod render;
mod state;
mod workspace;

use std::sync::Arc;

use aos_ipc::IpcServer;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit;
use smithay::reexports::wayland_server::{Display, ListeningSocket};
use smithay::utils::Rectangle;
use tracing::info;
use tracing_subscriber::EnvFilter;
use ::winit::platform::pump_events::PumpStatus;

use crate::state::{AosState, ClientState};

/// C0 固定 socket 名，便于与现有桌面里的客户端手动联调
const SOCKET_NAME: &str = "wayland-5";

fn main() -> anyhow::Result<()> {
    init_logging();
    info!(version = env!("CARGO_PKG_VERSION"), "AOS 合成器启动");

    let mut display: Display<AosState> = Display::new()?;
    let dh = display.handle();

    let socket = ListeningSocket::bind(SOCKET_NAME)?;
    info!(socket = SOCKET_NAME, "Wayland socket 就绪");

    let ipc = IpcServer::bind(aos_ipc::default_socket_path())?;
    let mut state = AosState::new(&dh, ipc)?;

    let (mut backend, mut event_loop) = winit::init::<GlesRenderer>()
        .map_err(|e| anyhow::anyhow!("winit 后端初始化失败：{e}"))?;
    info!("winit 嵌套后端初始化完成");

    loop {
        let status = event_loop.dispatch_new_events(|event| {
            backend::winit::handle_event(&mut state, event);
        });

        if let PumpStatus::Exit(_) = status {
            info!("嵌套窗口关闭，合成器退出");
            break;
        }

        let size = backend.window_size();
        if state.output_size != size {
            state.output_size = size;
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

/// 输出尺寸变化后重新给 layer surface 下发 configure
fn refresh_layer_surfaces(state: &mut AosState) {
    let surfaces = state.layer_surfaces.clone();
    for surface in surfaces {
        let size = state.layer_configure_size(&surface);
        surface.with_pending_state(|layer_state| {
            layer_state.size = Some(size);
        });
        surface.send_configure();
    }
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
