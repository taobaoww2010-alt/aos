//! winit 嵌套后端
//!
//! 在已有 Wayland/X11 会话里开一个窗口跑合成器，用于日常回归调试。
//! 逻辑与 C0 一致，只是整体从 `main.rs` 搬到这里，并补上一个 `wl_output`。

use std::sync::Arc;

use ::winit::platform::pump_events::PumpStatus;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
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

    let mut damage_tracker =
        OutputDamageTracker::new(backend.window_size(), 1.0, Transform::Flipped180);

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
            crate::input::relayout(&mut state);
            damage_tracker = OutputDamageTracker::new(size, 1.0, Transform::Flipped180);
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
