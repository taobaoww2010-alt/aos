//! 合成渲染
//!
//! 层叠顺序（自下而上）：背景 → 当前工作区窗口 → layer surface（顶栏 / overlay）→ 光标。
//! 有 buffer age 的后端只提交变化区域；光标由 winit 后端自己绘制。

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
};
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::{Id, Kind};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::draw_render_elements;
use smithay::backend::renderer::{
    Bind, Color32F, Frame, Offscreen, Renderer, RendererSuper,
};
use smithay::input::pointer::{CursorImageStatus, CursorImageSurfaceData};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::compositor::{
    with_states, with_surface_tree_downward, SurfaceAttributes, TraversalAction,
};
use smithay::wayland::shell::wlr_layer::Layer;

use crate::input::usable_area;
use crate::scale::DisplayMode;
use crate::state::{AosState, LAYER_ORDER};

// 一帧里可能出现的渲染元素：Wayland surface、纯色遮罩、壁纸与镜像纹理
smithay::render_elements! {
    pub OutputRenderElement<=GlesRenderer>;
    Surface = WaylandSurfaceRenderElement<GlesRenderer>,
    Solid = SolidColorRenderElement,
    Memory = MemoryRenderBufferRenderElement<GlesRenderer>,
    Texture = TextureRenderElement<GlesTexture>,
}

/// 空闲调暗遮罩：半透明黑，覆盖整个输出
const DIM_COLOR: Color32F = Color32F::new(0.0, 0.0, 0.0, 0.45);

/// 当前主题下的背景色；解析失败时退回 tron 深色底
pub(crate) fn background(state: &AosState) -> Color32F {
    let hex = &state.active_colors().bg;
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x0d1015);
    Color32F::new(
        ((value >> 16) & 0xff) as f32 / 255.0,
        ((value >> 8) & 0xff) as f32 / 255.0,
        (value & 0xff) as f32 / 255.0,
        1.0,
    )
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
    /// 输出尺寸（物理像素）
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
    // 输出缩放：元素按逻辑坐标摆放，这里交给渲染器换算成物理像素
    let scale = output_scale(state, name);
    // 先收集渲染元素（需要可变借用 renderer 上传纹理），再开始一帧
    let elements = collect_elements(state, renderer, name, viewport);
    let background = background(state);

    let damage = if state.screencopy.has_pending() {
        // 整帧重绘，保证回读到的就是当前画面
        let full = Rectangle::from_size(size);
        let mut frame = renderer.render(framebuffer, size, Transform::Flipped180)?;
        frame.clear(background, &[full])?;
        draw_render_elements(&mut frame, scale, &elements, &[full])?;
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
///
/// `size` 必须是**物理像素**：元素按输出缩放绘制，纹理若只按逻辑尺寸创建，
/// 右半边与下半屏会直接落在纹理之外（表现为截图只有左上角一块）。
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
    let scale = output_scale(state, output);
    let background = background(state);
    let full = Rectangle::from_size(size);

    {
        let mut frame = renderer.render(&mut framebuffer, size, Transform::Flipped180)?;
        frame.clear(background, &[full])?;
        draw_render_elements(&mut frame, scale, &elements, &[full])?;
        let _ = frame.finish()?;
    }

    crate::screencopy::service(state, renderer, &framebuffer);
    Ok(())
}

/// 会镜像到第二屏的层：星图背景与顶栏 / 侧轨 / 底栏
///
/// overlay 层（启动器、通知、面板、文件抽屉）只属于主屏，避免同一份弹层
/// 在多块屏上重复出现、抢占输入。
pub(crate) fn mirrored_layer(layer: Layer) -> bool {
    matches!(layer, Layer::Background | Layer::Bottom | Layer::Top)
}

/// 收集某个输出的渲染元素
///
/// 窗口与 layer 用虚拟桌面坐标摆放，这里统一减去输出原点，得到输出内的局部坐标。
pub(crate) fn collect_elements(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    output: &str,
    viewport: Point<i32, Logical>,
) -> Vec<OutputRenderElement> {
    let mut elements = Vec::new();
    let scale = output_scale(state, output);
    // 第二屏镜像主屏的顶栏与星图；overlay（启动器 / 通知 / 抽屉）只在主屏出现
    let primary = state.primary_name();
    let primary_viewport = primary
        .as_deref()
        .and_then(|name| state.output_rect(name))
        .map(|rect| rect.loc);
    let mirror = primary.as_deref() != Some(output);

    // 镜像模式下整屏只有一张主屏画面；锁定时仍走各自的锁屏 surface
    if mirror && !state.locked {
        if let Some(element) = mirror_element(state, renderer, output) {
            return vec![element];
        }
    }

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
                    physical((-viewport.x, -viewport.y), scale),
                    scale,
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

    // 主题壁纸铺在最底层，随后窗口与 layer 覆盖其上
    if let Some((buffer, image_size)) = &state.wallpaper {
        let size = state
            .output_rect(output)
            .map(|rect| rect.size)
            .unwrap_or_default();
        let src = Rectangle::from_size(Size::from((image_size.w as f64, image_size.h as f64)));
        match MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (0.0, 0.0),
            buffer,
            None,
            Some(src),
            Some(Size::from((size.w, size.h))),
            Kind::Unspecified,
        ) {
            Ok(element) => elements.push(OutputRenderElement::Memory(element)),
            Err(error) => tracing::debug!(%error, "壁纸渲染失败"),
        }
    }

    // Background 层（知识库星图）铺在壁纸之上、窗口之下
    //
    // 第二屏没有自己的星图实例，直接把主屏那张投过去：位置按主屏左上角换算，
    // 这样两块屏的星域对齐，视觉上像同一套桌面延伸到第二块屏。
    for entry in state
        .layer_surfaces
        .iter()
        .filter(|entry| entry.layer == Layer::Background)
    {
        let surface = &entry.surface;
        let origin = state.layer_origin(surface);
        let bound = state.layer_output(surface);
        let local = if bound.as_deref() == Some(output) {
            Some((origin.x - viewport.x, origin.y - viewport.y))
        } else if let (true, Some(primary_viewport)) =
            (mirror && bound.as_deref() == primary.as_deref(), primary_viewport)
        {
            Some((
                origin.x - primary_viewport.x,
                origin.y - primary_viewport.y,
            ))
        } else {
            None
        };
        let Some((x, y)) = local else {
            continue;
        };
        elements.extend(
            render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                physical((x, y), scale),
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .map(OutputRenderElement::Surface),
        );
    }

    for (window, rect) in arranged_windows(state, output) {
        push_window(&mut elements, renderer, &window, rect, viewport, scale);
    }

    // X11 override-redirect 窗口（菜单、提示框）盖在普通窗口之上
    for surface in &state.x11_override_windows {
        if !surface.alive() {
            continue;
        }
        let Some(wl_surface) = surface.wl_surface() else {
            continue;
        };
        let geometry = surface.geometry();
        elements.extend(
            render_elements_from_surface_tree(
                renderer,
                &wl_surface,
                physical(
                    (geometry.loc.x - viewport.x, geometry.loc.y - viewport.y),
                    scale,
                ),
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .map(OutputRenderElement::Surface),
        );
    }

    // layer surface 覆盖在窗口之上；Background 已在窗口之前单独绘制
    for layer in LAYER_ORDER {
        if layer == Layer::Background {
            continue;
        }
        for entry in state
            .layer_surfaces
            .iter()
            .filter(|entry| entry.layer == layer)
        {
            let surface = &entry.surface;
            let origin = state.layer_origin(surface);
            let bound = state.layer_output(surface);
            let local = if bound.as_deref() == Some(output) {
                Some((origin.x - viewport.x, origin.y - viewport.y))
            } else if let (true, Some(primary_viewport), true) = (
                mirror,
                primary_viewport,
                mirrored_layer(layer),
            ) {
                if bound.as_deref() != primary.as_deref() {
                    None
                } else {
                    // 主屏的顶栏 / 侧轨 / 底部栏按主屏左上角平移到本屏
                    Some((
                        origin.x - primary_viewport.x,
                        origin.y - primary_viewport.y,
                    ))
                }
            } else {
                None
            };
            let Some((x, y)) = local else {
                continue;
            };
            elements.extend(
                render_elements_from_surface_tree(
                    renderer,
                    surface.wl_surface(),
                    physical((x, y), scale),
                    scale,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(OutputRenderElement::Surface),
            );
        }
    }

    // 输入法候选窗位于所有 layer 之上；最后收集，reverse 后自然排在最上层
    if let Some(popup) = &state.ime_popup {
        if popup.alive() {
            if let Some(origin) = crate::input::popup_origin(popup) {
                elements.extend(
                    render_elements_from_surface_tree(
                        renderer,
                        popup.wl_surface(),
                        physical((origin.x - viewport.x, origin.y - viewport.y), scale),
                        scale,
                        1.0,
                        Kind::Unspecified,
                    )
                    .into_iter()
                    .map(OutputRenderElement::Surface),
                );
            }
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
                scale,
                1.0,
                Kind::Unspecified,
            )),
        );
    }

    // 光标永远压在最上层
    if let Some(cursor) = cursor_element(state, renderer, output, viewport, scale) {
        elements.insert(0, cursor);
    }

    elements
}

/// 把主屏整帧渲染进镜像纹理
///
/// 镜像模式下第二屏不重新收集元素，而是直接复用主屏这张图：先把主屏完整渲染到
/// 一张离屏纹理，第二输出只画缩放后的纹理。这样弹层、工作区动画、输入法候选窗
/// 与光标都和主屏完全一致，不必为第二屏逐元素换算位置。
pub(crate) fn update_mirror_texture(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
) -> anyhow::Result<()> {
    if state.display_mode != DisplayMode::Mirror || state.locked || state.outputs.len() < 2 {
        return Ok(());
    }
    let Some(primary) = state.primary_name() else {
        return Ok(());
    };
    let Some(rect) = state.output_rect(&primary) else {
        return Ok(());
    };
    let size = physical_size(rect.size, output_scale(state, &primary));
    if size.w <= 0 || size.h <= 0 {
        return Ok(());
    }

    // 主屏分辨率或缩放变化后旧纹理尺寸不再匹配，重建一次
    let stale = state
        .mirror_texture
        .as_ref()
        .map(|(_, current)| *current != size)
        .unwrap_or(true);
    if stale {
        let texture = renderer
            .create_buffer(Fourcc::Argb8888, Size::from((size.w, size.h)))
            .map_err(|error| anyhow::anyhow!("创建镜像缓冲失败：{error}"))?;
        state.mirror_texture = Some((texture, size));
    }

    // 渲染期间把纹理取出来单独借用，结束后无论成败都放回复用
    let Some((mut texture, _)) = state.mirror_texture.take() else {
        return Ok(());
    };
    let result = render_into_mirror(state, renderer, &primary, rect.loc, &mut texture, size);
    state.mirror_texture = Some((texture, size));
    result
}

/// 用主屏的元素集合填充镜像纹理
fn render_into_mirror(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    output: &str,
    viewport: Point<i32, Logical>,
    texture: &mut GlesTexture,
    size: Size<i32, Physical>,
) -> anyhow::Result<()> {
    let elements = collect_elements(state, renderer, output, viewport);
    let scale = output_scale(state, output);
    let background = background(state);
    let full = Rectangle::from_size(size);
    let mut framebuffer = renderer
        .bind(texture)
        .map_err(|error| anyhow::anyhow!("绑定镜像缓冲失败：{error}"))?;
    {
        let mut frame = renderer.render(&mut framebuffer, size, Transform::Normal)?;
        frame.clear(background, &[full])?;
        draw_render_elements(&mut frame, scale, &elements, &[full])?;
        let _ = frame.finish()?;
    }
    Ok(())
}

/// 第二屏的镜像元素：把主屏纹理等比缩放并居中
///
/// 两块屏分辨率通常不同，直接拉伸会变形，因此取较小的缩放比、两侧留边。
/// 元素位置是物理像素，尺寸按第二屏自己的缩放倍数换算。
fn mirror_element(
    state: &AosState,
    renderer: &GlesRenderer,
    output: &str,
) -> Option<OutputRenderElement> {
    if state.display_mode != DisplayMode::Mirror {
        return None;
    }
    let (texture, src_size) = state.mirror_texture.as_ref()?;
    let entry = state.outputs.iter().find(|entry| entry.name == output)?;
    let target = entry.output.current_mode()?.size;
    let (draw_size, offset) = fit_to(*src_size, target);

    let scale = entry.scale.max(1.0);
    let logical_size = Size::<i32, Logical>::from((
        (draw_size.w as f64 / scale).round() as i32,
        (draw_size.h as f64 / scale).round() as i32,
    ));
    let src = Rectangle::from_size(Size::from((src_size.w as f64, src_size.h as f64)));
    Some(OutputRenderElement::Texture(
        TextureRenderElement::from_static_texture(
            Id::new(),
            renderer.context_id(),
            Point::from((offset.x as f64, offset.y as f64)),
            texture.clone(),
            1,
            Transform::Normal,
            None,
            Some(src),
            Some(logical_size),
            None,
            Kind::Unspecified,
        ),
    ))
}

/// 源画面等比缩放到目标尺寸并居中
///
/// 返回绘制尺寸与左上角偏移；缩放比取宽高两个方向中较小的一个，保证画面完整。
pub(crate) fn fit_to(
    src: Size<i32, Physical>,
    dst: Size<i32, Physical>,
) -> (Size<i32, Physical>, Point<i32, Physical>) {
    let scale = (dst.w as f64 / src.w.max(1) as f64).min(dst.h as f64 / src.h.max(1) as f64);
    let scaled = Size::<i32, Physical>::from((
        (src.w as f64 * scale).round().max(1.0) as i32,
        (src.h as f64 * scale).round().max(1.0) as i32,
    ));
    let offset = Point::<i32, Physical>::from((
        (dst.w - scaled.w) / 2,
        (dst.h - scaled.h) / 2,
    ));
    (scaled, offset)
}

/// 逻辑尺寸换算成物理像素
///
/// `OutputEntry::size()` / `output_rect()` 给的都是逻辑坐标，离屏缓冲与回读接口
/// 要物理像素，换算只在这里做一次，避免调用方各自四舍五入。
pub(crate) fn physical_size(size: Size<i32, Logical>, scale: f64) -> Size<i32, Physical> {
    let scale = scale.max(1.0);
    Size::from((
        (size.w as f64 * scale).round() as i32,
        (size.h as f64 * scale).round() as i32,
    ))
}

/// 输出的缩放倍数
pub(crate) fn output_scale(state: &AosState, output: &str) -> f64 {
    state
        .outputs
        .iter()
        .find(|entry| entry.name == output)
        .map(|entry| entry.scale.max(1.0))
        .unwrap_or(1.0)
}

/// 构造光标渲染元素
///
/// 客户端通过 `wl_pointer.set_cursor` 指定了位图时用客户端的，否则画内置箭头：
/// 纯 layer-shell 桌面没有客户端设置光标，不内置就完全看不到指针。
fn cursor_element(
    state: &AosState,
    renderer: &mut GlesRenderer,
    output: &str,
    viewport: Point<i32, Logical>,
    scale: f64,
) -> Option<OutputRenderElement> {
    if state.locked {
        return None;
    }
    let location = state.pointer_location;
    // 光标只画在指针所在的那块输出上
    if state.output_at(location)?.name != output {
        return None;
    }
    let local = Point::from((
        location.x - viewport.x as f64,
        location.y - viewport.y as f64,
    ));

    match &state.cursor {
        CursorImageStatus::Hidden => None,
        CursorImageStatus::Named(_) => builtin_cursor(state, renderer, local, scale),
        CursorImageStatus::Surface(surface) => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .map(|data| data.lock().unwrap().hotspot)
            })
            .unwrap_or_default();
            let at = (
                ((local.x - hotspot.x as f64) * scale).round() as i32,
                ((local.y - hotspot.y as f64) * scale).round() as i32,
            );
            let mut elements = render_elements_from_surface_tree(
                renderer,
                surface,
                at,
                scale,
                1.0,
                Kind::Unspecified,
            );
            match elements.pop() {
                Some(element) => Some(OutputRenderElement::Surface(element)),
                // 客户端还没提交光标缓冲时退回内置箭头，避免指针消失
                None => builtin_cursor(state, renderer, local, scale),
            }
        }
    }
}

/// 内置箭头光标
fn builtin_cursor(
    state: &AosState,
    renderer: &mut GlesRenderer,
    local: Point<f64, Logical>,
    scale: f64,
) -> Option<OutputRenderElement> {
    let buffer = state.cursor_buffer.as_ref()?;
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        (local.x * scale, local.y * scale),
        buffer,
        None,
        None,
        Some(Size::from((
            crate::cursor::CURSOR_LOGICAL,
            crate::cursor::CURSOR_LOGICAL,
        ))),
        Kind::Unspecified,
    )
    .ok()
    .map(OutputRenderElement::Memory)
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

/// 逻辑坐标 → 输出物理像素
///
/// 渲染元素的位置统一是 framebuffer（物理）坐标，尺寸由渲染器按 `scale` 换算，
/// 因此这里只把元素原点乘上缩放倍数。
fn physical(local: (i32, i32), scale: f64) -> (i32, i32) {
    (
        (local.0 as f64 * scale).round() as i32,
        (local.1 as f64 * scale).round() as i32,
    )
}

/// 把一个窗口的 surface 树加入渲染元素
/// 窗口合成不透明度
///
/// 知识库星图铺在窗口之下，窗口用略低于 1 的 alpha 合成，星域会以
/// 极淡的层次透出来，同时保证文字对比度不受影响。
const WINDOW_ALPHA: f32 = 0.88;

fn push_window(
    elements: &mut Vec<OutputRenderElement>,
    renderer: &mut GlesRenderer,
    window: &crate::workspace::Window,
    rect: Rectangle<i32, Logical>,
    viewport: Point<i32, Logical>,
    scale: f64,
) {
    elements.extend(
        render_elements_from_surface_tree(
            renderer,
            window.wl_surface(),
            physical((rect.loc.x - viewport.x, rect.loc.y - viewport.y), scale),
            scale,
            if window.workspace == crate::workspace::BROWSER_WORKSPACE {
                1.0
            } else {
                WINDOW_ALPHA
            },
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
    for surface in &state.x11_override_windows {
        if let Some(wl_surface) = surface.wl_surface() {
            send_frames_surface_tree(&wl_surface, time);
        }
    }
    for entry in &state.layer_surfaces {
        send_frames_surface_tree(entry.surface.wl_surface(), time);
    }
    if let Some(popup) = &state.ime_popup {
        if popup.alive() {
            send_frames_surface_tree(popup.wl_surface(), time);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 离屏缓冲必须是物理像素：2560×1600 面板在 2 倍下逻辑尺寸只有 1280×800
    #[test]
    fn offscreen_size_uses_physical_pixels() {
        assert_eq!(
            physical_size(Size::from((1280, 800)), 2.0),
            Size::from((2560, 1600))
        );
        assert_eq!(
            physical_size(Size::from((1280, 800)), 1.0),
            Size::from((1280, 800))
        );
        // 缩放缺省时按 1 倍处理，避免出现 0 尺寸缓冲
        assert_eq!(
            physical_size(Size::from((2560, 1600)), 0.0),
            Size::from((2560, 1600))
        );
    }

    /// 等比缩放：内屏 1920×1200 投到 1280×1024，宽度受限、上下留边
    #[test]
    fn mirror_fit_letterboxes_wide_source() {
        assert_eq!(
            fit_to(Size::from((1920, 1200)), Size::from((1280, 1024))),
            (
                Size::from((1280, 800)),
                Point::from((0, (1024 - 800) / 2))
            )
        );
    }

    /// 目标更宽时按高度受限，左右留边
    #[test]
    fn mirror_fit_pillarboxes_tall_source() {
        assert_eq!(
            fit_to(Size::from((1000, 2000)), Size::from((1920, 1080))),
            (
                Size::from((540, 1080)),
                Point::from(((1920 - 540) / 2, 0))
            )
        );
    }

    /// 分辨率一致时不缩放、不偏移
    #[test]
    fn mirror_fit_keeps_same_size() {
        assert_eq!(
            fit_to(Size::from((2560, 1600)), Size::from((2560, 1600))),
            (Size::from((2560, 1600)), Point::from((0, 0)))
        );
    }

    /// 源尺寸为 0 时不除零，至少给 1px
    #[test]
    fn mirror_fit_survives_empty_source() {
        let (size, offset) = fit_to(Size::from((0, 0)), Size::from((800, 600)));
        assert_eq!(size, Size::from((1, 1)));
        assert_eq!(offset, Point::from(((800 - 1) / 2, (600 - 1) / 2)));
    }
}
