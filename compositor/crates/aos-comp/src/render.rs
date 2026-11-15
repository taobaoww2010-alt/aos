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
use crate::state::AosState;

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
    Ok(())
}

pub(crate) fn collect_elements(
    state: &AosState,
    renderer: &mut GlesRenderer,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();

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

    // layer surface 覆盖在窗口之上；C0 只有顶栏，统一放在左上角
    for surface in &state.layer_surfaces {
        elements.extend(render_elements_from_surface_tree(
            renderer,
            surface.wl_surface(),
            (0, 0),
            1.0,
            1.0,
            Kind::Unspecified,
        ));
    }

    elements
}

/// 向所有 surface 发送 frame callback
pub fn send_frame_callbacks(state: &AosState, time: u32) {
    for window in state.workspace.all() {
        send_frames_surface_tree(window.wl_surface(), time);
    }
    for surface in &state.layer_surfaces {
        send_frames_surface_tree(surface.wl_surface(), time);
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
