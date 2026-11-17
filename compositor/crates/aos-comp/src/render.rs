//! 合成渲染
//!
//! 层叠顺序（自下而上）：背景 → 当前工作区窗口 → layer surface（顶栏 / overlay）→ 光标。
//! 有 buffer age 的后端只提交变化区域；光标由 winit 后端自己绘制。

use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
};
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::draw_render_elements;
use smithay::backend::renderer::{
    Bind, Color32F, Frame, ImportAll, Offscreen, Renderer, RendererSuper,
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::compositor::{
    with_surface_tree_downward, SurfaceAttributes, TraversalAction,
};

use crate::input::usable_area;
use crate::state::{AosState, LAYER_ORDER};

// 一帧里可能出现的渲染元素：Wayland surface 与纯色遮罩
smithay::render_elements! {
    pub OutputRenderElement<R> where R: ImportAll;
    Surface = WaylandSurfaceRenderElement<R>,
    Solid = SolidColorRenderElement,
}

/// 空闲调暗遮罩：半透明黑，覆盖整个输出
const DIM_COLOR: Color32F = Color32F::new(0.0, 0.0, 0.0, 0.45);

/// 深色背景（与 `theme.slint` 的深色 `bg` 一致，#0d1015）
const BACKGROUND_DARK: Color32F = Color32F::new(0.0510, 0.0627, 0.0824, 1.0);
/// 浅色背景（与 `theme.slint` 的浅色 `bg` 一致）
const BACKGROUND_LIGHT: Color32F = Color32F::new(0.9333, 0.9490, 0.9569, 1.0);

/// 当前主题下的背景色
pub(crate) fn background(state: &AosState) -> Color32F {
    if state.theme_dark {
        BACKGROUND_DARK
    } else {
        BACKGROUND_LIGHT
    }
}

/// 渲染一帧，返回本次需要提交的 damage
///
/// `age` 表示当前缓冲距上次绘制隔了几帧：后端知道缓冲年龄时传真实值，
/// 只重绘变化区域；截图请求会强制整帧渲染，因为回读依赖 framebuffer 的完整内容。
/// 一次渲染的目标输出
pub struct Target<'a> {
    /// 输出名
    pub name: &'a str,
    /// 输出在虚拟桌面中的原点
    pub viewport: Point<i32, Logical>,
    /// 输出尺寸（物理像素，缩放 1.0）
    pub size: Size<i32, Physical>,
}

pub fn render<'buffer>(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    framebuffer: &mut <GlesRenderer as RendererSuper>::Framebuffer<'buffer>,
    tracker: &mut OutputDamageTracker,
    target: Target<'_>,
    age: usize,
) -> anyhow::Result<Vec<Rectangle<i32, Physical>>> {
    let Target {
        name,
        viewport,
        size,
    } = target;
    // 先收集渲染元素（需要可变借用 renderer 上传纹理），再开始一帧
    let elements = collect_elements(state, renderer, name, viewport);
    let background = background(state);

    let damage = if state.screencopy.has_pending() {
        // 整帧重绘，保证回读到的就是当前画面
        let full = Rectangle::from_size(size);
        let mut frame = renderer.render(framebuffer, size, Transform::Flipped180)?;
        frame.clear(background, &[full])?;
        draw_render_elements(&mut frame, 1.0, &elements, &[full])?;
        let _ = frame.finish()?;
        vec![full]
    } else {
        let result = tracker
            .render_output(renderer, framebuffer, age, &elements, background)
            .map_err(|error| anyhow::anyhow!("渲染输出失败：{error}"))?;
        let damage = result.damage.cloned().unwrap_or_default();
        if damage.is_empty() {
            return Ok(damage);
        }
        damage
    };

    // 截图回读必须在帧结束后进行；回读会把 EGL 上下文切到无 surface，
    // 需要再渲染一次（不绘制任何内容）来恢复绑定。
    if crate::screencopy::service(state, renderer, framebuffer) {
        let restore = renderer.render(framebuffer, size, Transform::Flipped180)?;
        drop(restore);
    }

    Ok(damage)
}

/// 离屏渲染一帧并回读给挂起的截图请求
///
/// DRM 后端没有可直接借用的扫描缓冲，这里新建一个离屏纹理渲染同样的内容，
/// 再交给 `screencopy::service` 写入客户端缓冲。
pub(crate) fn render_offscreen(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    output: &str,
    viewport: Point<i32, Logical>,
    size: Size<i32, Physical>,
) -> anyhow::Result<()> {
    let buffer_size: Size<i32, Buffer> = Size::from((size.w, size.h));
    let mut texture: GlesTexture = renderer
        .create_buffer(smithay::backend::allocator::Fourcc::Argb8888, buffer_size)
        .map_err(|error| anyhow::anyhow!("创建截图缓冲失败：{error}"))?;
    let mut framebuffer = renderer
        .bind(&mut texture)
        .map_err(|error| anyhow::anyhow!("绑定截图缓冲失败：{error}"))?;

    let elements = collect_elements(state, renderer, output, viewport);
    let background = background(state);
    let full = Rectangle::from_size(size);

    {
        let mut frame = renderer.render(&mut framebuffer, size, Transform::Flipped180)?;
        frame.clear(background, &[full])?;
        draw_render_elements(&mut frame, 1.0, &elements, &[full])?;
        let _ = frame.finish()?;
    }

    crate::screencopy::service(state, renderer, &framebuffer);
    Ok(())
}

/// 收集某个输出的渲染元素
///
/// 窗口与 layer 用虚拟桌面坐标摆放，这里统一减去输出原点，得到输出内的局部坐标。
pub(crate) fn collect_elements(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    output: &str,
    viewport: Point<i32, Logical>,
) -> Vec<OutputRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();

    // 锁定时只渲染锁屏 surface，锁屏以下内容既不绘制也不收 frame callback
    if state.locked {
        for entry in state
            .lock_surfaces
            .iter()
            .filter(|entry| entry.output == output)
        {
            elements.extend(
                render_elements_from_surface_tree(
                    renderer,
                    entry.surface.wl_surface(),
                    (-viewport.x, -viewport.y),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(OutputRenderElement::Surface),
            );
        }
        elements.reverse();
        return elements;
    }

    for (window, rect) in arranged_windows(state, output) {
        push_window(&mut elements, renderer, &window, rect, viewport);
    }

    // layer surface 覆盖在窗口之上；按层序与 anchor 位置合成
    for layer in LAYER_ORDER {
        for entry in state
            .layer_surfaces
            .iter()
            .filter(|entry| entry.layer == layer)
            .filter(|entry| state.layer_output(&entry.surface).as_deref() == Some(output))
        {
            let surface = &entry.surface;
            let origin = state.layer_origin(surface);
            elements.extend(
                render_elements_from_surface_tree(
                    renderer,
                    surface.wl_surface(),
                    (origin.x - viewport.x, origin.y - viewport.y),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(OutputRenderElement::Surface),
            );
        }
    }

    // `draw_render_elements` 会把传入列表倒序绘制（便于剔除被遮挡元素），
    // 这里先反转，保证「先收集的在下、后收集的在上」。
    elements.reverse();

    // 空闲调暗遮罩压在最上层（包括顶栏与 HUD）
    if state.dimmed {
        let size = state
            .output_rect(output)
            .map(|rect| rect.size)
            .unwrap_or_default();
        state.dim_buffer.update(size, DIM_COLOR);
        elements.insert(
            0,
            OutputRenderElement::Solid(SolidColorRenderElement::from_buffer(
                &state.dim_buffer,
                (0, 0),
                1.0,
                1.0,
                Kind::Unspecified,
            )),
        );
    }

    elements
}

/// 某个输出上要绘制的窗口及其矩形（虚拟桌面坐标）
///
/// 无动画时就是当前工作区的布局；切换动画期间同时给出旧工作区（向左/右滑出）
/// 与新工作区（从另一侧滑入），新工作区排在后面以便盖在旧工作区之上。
fn arranged_windows(
    state: &AosState,
    output: &str,
) -> Vec<(crate::workspace::Window, Rectangle<i32, Logical>)> {
    let area = usable_area(state, output);
    let Some(anim) = &state.workspace_anim else {
        return state.workspace.arrange(output, area);
    };
    let progress = anim.progress();
    if progress >= 1.0 {
        return state.workspace.arrange(output, area);
    }

    // 向后切（编号变大）时新工作区从右侧进入
    let direction = if anim.to >= anim.from { 1.0 } else { -1.0 };
    let width = area.size.w as f64;
    let old_shift = (-direction * width * progress as f64).round() as i32;
    let new_shift = (direction * width * (1.0 - progress) as f64).round() as i32;

    let mut result = Vec::new();
    for (window, rect) in state.workspace.arrange_at(anim.from, output, area) {
        let shifted = Rectangle::new(Point::from((rect.loc.x + old_shift, rect.loc.y)), rect.size);
        result.push((window, shifted));
    }
    for (window, rect) in state.workspace.arrange(output, area) {
        let shifted = Rectangle::new(Point::from((rect.loc.x + new_shift, rect.loc.y)), rect.size);
        result.push((window, shifted));
    }
    result
}

/// 把一个窗口的 surface 树加入渲染元素
fn push_window(
    elements: &mut Vec<OutputRenderElement<GlesRenderer>>,
    renderer: &mut GlesRenderer,
    window: &crate::workspace::Window,
    rect: Rectangle<i32, Logical>,
    viewport: Point<i32, Logical>,
) {
    elements.extend(
        render_elements_from_surface_tree(
            renderer,
            window.wl_surface(),
            (rect.loc.x - viewport.x, rect.loc.y - viewport.y),
            1.0,
            1.0,
            Kind::Unspecified,
        )
        .into_iter()
        .map(OutputRenderElement::Surface),
    );
}

/// 向所有 surface 发送 frame callback
pub fn send_frame_callbacks(state: &AosState, time: u32) {
    if state.locked {
        for entry in &state.lock_surfaces {
            send_frames_surface_tree(entry.surface.wl_surface(), time);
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
