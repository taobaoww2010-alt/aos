//! 截图：`zwlr_screencopy_v1` 服务端
//!
//! 对外声明协议版本 3（wf-recorder 依赖 `copy_with_damage`），但只支持
//! `wl_shm` 回读：帧对象创建时下发 `buffer`，v3 客户端补一个 `buffer_done`，
//! 再发 `copy`；合成器在下一帧渲染完成后把像素写进该缓冲并发 `ready`。
//!
//! 光标的合成由后端自己完成（winit 后端不绘制光标），因此忽略
//! `overlay_cursor` 参数。

use std::time::{SystemTime, UNIX_EPOCH};

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::{ExportMem, RendererSuper, Texture, TextureMapping};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_frame_v1::{
    Error as FrameError, Flags, Request as FrameRequest, ZwlrScreencopyFrameV1,
};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::{
    Request as ManagerRequest, ZwlrScreencopyManagerV1,
};
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_shm::Format;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use smithay::utils::{Physical, Rectangle, Size};
use smithay::wayland::shm::with_buffer_contents_mut;
use tracing::{info, warn};

use crate::state::AosState;

/// 帧对象创建时记录的区域（输出像素坐标）
struct FrameData {
    region: Rectangle<i32, Physical>,
}

/// 已经收到 `copy`、等待下一帧回读的请求
struct Pending {
    frame: ZwlrScreencopyFrameV1,
    buffer: WlBuffer,
    region: Rectangle<i32, Physical>,
    /// 客户端用 `copy_with_damage` 提交，回读后要补 `damage`
    with_damage: bool,
}

/// 截图状态
#[derive(Default)]
pub struct ScreencopyState {
    pending: Vec<Pending>,
}

impl ScreencopyState {
    /// 是否有等待回读的截图请求
    ///
    /// 有请求时必须整帧重绘，否则回读到的是旧缓冲内容。
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn enqueue(
        &mut self,
        frame: ZwlrScreencopyFrameV1,
        buffer: WlBuffer,
        region: Rectangle<i32, Physical>,
        with_damage: bool,
    ) {
        // 同一帧只允许 copy 一次
        if self.pending.iter().any(|item| item.frame == frame) {
            frame.post_error(FrameError::AlreadyUsed, "该帧已被使用");
            return;
        }
        self.pending.push(Pending {
            frame,
            buffer,
            region,
            with_damage,
        });
    }

    fn forget(&mut self, frame: &ZwlrScreencopyFrameV1) {
        self.pending.retain(|item| &item.frame != frame);
    }
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for AosState {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrScreencopyManagerV1>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for AosState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _manager: &ZwlrScreencopyManagerV1,
        request: ManagerRequest,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let size = state.output_size;
        match request {
            ManagerRequest::CaptureOutput {
                frame,
                overlay_cursor: _,
                output: _,
            } => {
                let region = Rectangle::from_size(size);
                create_frame(data_init, frame, region);
            }
            ManagerRequest::CaptureOutputRegion {
                frame,
                overlay_cursor: _,
                output: _,
                x,
                y,
                width,
                height,
            } => {
                let requested = Rectangle::new(
                    smithay::utils::Point::from((x, y)),
                    Size::from((width.max(0), height.max(0))),
                );
                let clipped = requested.intersection(Rectangle::from_size(size));
                create_frame(data_init, frame, clipped.unwrap_or_default());
            }
            ManagerRequest::Destroy => {}
            _ => {}
        }
    }
}

/// 创建帧对象并下发 `buffer` 事件
fn create_frame(
    data_init: &mut DataInit<'_, AosState>,
    frame: New<ZwlrScreencopyFrameV1>,
    region: Rectangle<i32, Physical>,
) {
    let frame = data_init.init(frame, FrameData { region });
    let stride = (region.size.w.max(1) * 4) as u32;
    frame.buffer(
        Format::Xrgb8888,
        region.size.w.max(0) as u32,
        region.size.h.max(0) as u32,
        stride,
    );
    // v3 的缓冲区协商以 `buffer_done` 结束；不发 dmabuf 表示只支持 shm
    if frame.version() >= 3 {
        frame.buffer_done();
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for AosState {
    fn request(
        state: &mut Self,
        _client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: FrameRequest,
        data: &FrameData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            FrameRequest::Copy { buffer } => {
                if data.region.size.w <= 0 || data.region.size.h <= 0 {
                    frame.failed();
                    return;
                }
                state
                    .screencopy
                    .enqueue(frame.clone(), buffer, data.region, false);
            }
            FrameRequest::CopyWithDamage { buffer } => {
                if data.region.size.w <= 0 || data.region.size.h <= 0 {
                    frame.failed();
                    return;
                }
                state
                    .screencopy
                    .enqueue(frame.clone(), buffer, data.region, true);
            }
            FrameRequest::Destroy => state.screencopy.forget(frame),
            _ => {}
        }
    }
}

/// 在渲染帧末尾把挂起的截图写回客户端缓冲
///
/// 必须在每帧渲染完成、`frame.finish()` 之后调用。
///
/// 返回是否执行过回读：`map_texture` 会把 EGL 上下文切换为无 surface 状态，
/// 调用方需要重新绑定渲染目标，否则后端交换缓冲会失败。
pub fn service(
    state: &mut AosState,
    renderer: &mut GlesRenderer,
    framebuffer: &<GlesRenderer as RendererSuper>::Framebuffer<'_>,
) -> bool {
    if state.screencopy.pending.is_empty() {
        return false;
    }

    let pending = std::mem::take(&mut state.screencopy.pending);
    for item in pending {
        if !item.frame.is_alive() || !item.buffer.is_alive() {
            continue;
        }

        // 渲染目标是物理像素坐标，回读接口要 Buffer 坐标；缩放为 1 时数值一致。
        // GL 的 Y 轴原点在左下，需要把顶左坐标翻到左下。
        let total = framebuffer.size();
        // 帧缓冲比请求区域小时不能回读：越界部分是未定义内容，会静默产出黑图。
        if total.w < item.region.size.w || total.h < item.region.size.h {
            warn!(
                buffer_width = total.w,
                buffer_height = total.h,
                want_width = item.region.size.w,
                want_height = item.region.size.h,
                "截图区域超出帧缓冲，已判定失败"
            );
            item.frame.failed();
            continue;
        }
        let target = Rectangle::new(
            smithay::utils::Point::from((
                item.region.loc.x,
                total.h - item.region.loc.y - item.region.size.h,
            )),
            smithay::utils::Size::from((item.region.size.w, item.region.size.h)),
        );
        let mapping = match renderer.copy_framebuffer(framebuffer, target, Fourcc::Argb8888) {
            Ok(mapping) => mapping,
            Err(error) => {
                warn!(%error, "截图像素回读失败");
                item.frame.failed();
                continue;
            }
        };
        // GL 回读的像素行序自下而上，写进客户端缓冲前需要反向
        let reverse_rows = mapping.flipped();
        let pixels = match renderer.map_texture(&mapping) {
            Ok(pixels) => pixels,
            Err(error) => {
                warn!(%error, "截图映射失败");
                item.frame.failed();
                continue;
            }
        };

        let copied = with_buffer_contents_mut(&item.buffer, |ptr, len, buffer| {
            copy_pixels(ptr, len, &buffer, item.region, pixels, reverse_rows)
        });

        match copied {
            Ok(true) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                let seconds = now.as_secs();
                item.frame.flags(Flags::empty());
                if item.with_damage {
                    // 每帧整屏重绘，这里直接上报完整区域
                    item.frame.damage(
                        0,
                        0,
                        item.region.size.w.max(0) as u32,
                        item.region.size.h.max(0) as u32,
                    );
                }
                item.frame
                    .ready((seconds >> 32) as u32, seconds as u32, now.subsec_nanos());
                info!(
                    width = item.region.size.w,
                    height = item.region.size.h,
                    "截图已回读"
                );
            }
            Ok(false) => item.frame.failed(),
            Err(error) => {
                warn!(%error, "客户端截图缓冲不可写");
                item.frame.failed();
            }
        }
    }
    true
}

/// 把回读到的 ARGB 像素按客户端缓冲的 stride / 偏移写入
fn copy_pixels(
    dst: *mut u8,
    dst_len: usize,
    buffer: &smithay::wayland::shm::BufferData,
    region: Rectangle<i32, Physical>,
    pixels: &[u8],
    reverse_rows: bool,
) -> bool {
    if buffer.format != Format::Xrgb8888 && buffer.format != Format::Argb8888 {
        return false;
    }
    if buffer.width < region.size.w || buffer.height < region.size.h {
        return false;
    }

    let row_bytes = region.size.w as usize * 4;
    let src_stride = row_bytes;
    if pixels.len() < row_bytes * region.size.h as usize {
        return false;
    }

    let offset = buffer.offset as usize;
    let count = (buffer.height as usize) * (buffer.stride as usize);
    if offset + count > dst_len || (buffer.stride as usize) < row_bytes {
        return false;
    }

    // SAFETY: `with_buffer_contents_mut` 保证指针与长度在回调期间有效，
    // 且这里只写入本帧区域对应的行。
    let out = unsafe { std::slice::from_raw_parts_mut(dst.add(offset), count) };
    for row in 0..region.size.h as usize {
        let source_row = if reverse_rows {
            region.size.h as usize - 1 - row
        } else {
            row
        };
        let src = &pixels[source_row * src_stride..source_row * src_stride + row_bytes];
        let dst_start = row * buffer.stride as usize;
        out[dst_start..dst_start + row_bytes].copy_from_slice(src);
    }
    true
}
