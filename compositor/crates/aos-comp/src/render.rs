//! 合成渲染
//!
//! 层叠顺序（自下而上）：背景 → 当前工作区窗口 → layer surface（顶栏 / overlay）→ 光标。
//! C0 全屏提交 damage，光标由 winit 后端自己绘制。

use smithay::backend::renderer::element::surface::{
    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
};
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::utils::draw_render_elements;
use smithay::backend::renderer::{Color32F, Frame, Renderer, RendererSuper};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Physical, Rectangle, Size, Transform};
use smithay::wayland::compositor::{
    with_surface_tree_downward, SurfaceAttributes, TraversalAction,
};

use crate::input::usable_area;
use crate::state::{AosState, LAYER_ORDER};

/// 背景色（深色）
pub(crate) const BACKGROUND: Color32F = Color32F::new(0.055, 0.063, 0.075, 1.0);

/// 渲染一帧
pub fn render<'buffer>(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    framebuffer: &mut <GlesRenderer as RendererSuper>::Framebuffer<'buffer>,
    size: Size<i32, Physical>,
) -> anyhow::Result<()> {
    let damage = Rectangle::from_size(size);

    // 先收集渲染元素（需要可变借用 renderer 上传纹理），再开始一帧
    let elements = collect_elements(state, renderer);

    let mut frame = renderer.render(framebuffer, size, Transform::Flipped180)?;

    frame.clear(BACKGROUND, &[damage])?;
    draw_render_elements(&mut frame, 1.0, &elements, &[damage])?;

    let _ = frame.finish()?;

    // 截图回读必须在帧结束后进行；回读会把 EGL 上下文切到无 surface，
    // 需要再渲染一次（不绘制任何内容）来恢复绑定。
    if crate::screencopy::service(state, renderer, framebuffer) {
        let restore = renderer.render(framebuffer, size, Transform::Flipped180)?;
        drop(restore);
    }

    Ok(())
}

pub(crate) fn collect_elements(
    state: &AosState,
    renderer: &mut GlesRenderer,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();

    // 锁定时只渲染锁屏 surface，锁屏以下内容既不绘制也不收 frame callback
    if state.locked {
        for surface in &state.lock_surfaces {
            elements.extend(render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                (0, 0),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
        }
        elements.reverse();
        return elements;
    }

    for (window, rect) in state.workspace.arrange(usable_area(state)) {
        elements.extend(render_elements_from_surface_tree(
            renderer,
            window.wl_surface(),
            (rect.loc.x, rect.loc.y),
            1.0,
            1.0,
            Kind::Unspecified,
        ));
    }

    // layer surface 覆盖在窗口之上；按层序与 anchor 位置合成
    for layer in LAYER_ORDER {
        for entry in state
            .layer_surfaces
            .iter()
            .filter(|entry| entry.layer == layer)
        {
            let surface = &entry.surface;
            let origin = state.layer_origin(surface);
            elements.extend(render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                (origin.x, origin.y),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
        }
    }

    // `draw_render_elements` 会把传入列表倒序绘制（便于剔除被遮挡元素），
    // 这里先反转，保证「先收集的在下、后收集的在上」。
    elements.reverse();
    elements
}

/// 向所有 surface 发送 frame callback
pub fn send_frame_callbacks(state: &AosState, time: u32) {
    if state.locked {
        for surface in &state.lock_surfaces {
            send_frames_surface_tree(surface.wl_surface(), time);
        }
        return;
    }
    for window in state.workspace.all() {
        send_frames_surface_tree(window.wl_surface(), time);
    }
    for entry in &state.layer_surfaces {
        send_frames_surface_tree(entry.surface.wl_surface(), time);
    }
}

/// Smithay 的 `send_frames_surface_tree` 需要 `Output`，C0 没有 `wl_output`，
/// 这里用与官方 winit 示例等价的实现。
fn send_frames_surface_tree(surface: &WlSurface, time: u32) {
    with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| TraversalAction::DoChildren(()),
        |_, states, &()| {
            for callback in states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .frame_callbacks
                .drain(..)
            {
                callback.done(time);
            }
        },
        |_, _, &()| true,
    );
}
