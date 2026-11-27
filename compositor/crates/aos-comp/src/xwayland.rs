//! XWayland 集成
//!
//! 启动 `Xwayland -rootless -wm`，用 Smithay 的 `X11Wm` 接管 X11 窗口，
//! 把 X11 窗口并入现有工作区（平铺 / 浮动 / 全屏），并与 Wayland 剪贴板互通。
//! XWayland 的事件源挂在空闲计时器所在的 calloop 循环上，由后端每帧排空。

use std::io::Read;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use rustix::event::{poll as rustix_poll, PollFd, PollFlags};
use rustix::pipe::pipe;
use rustix::time::Timespec;
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::utils::{Logical, Point, Rectangle};
use smithay::wayland::selection::data_device::{
    request_data_device_client_selection, set_data_device_selection,
};
use smithay::wayland::selection::SelectionTarget;
use smithay::wayland::xwayland_shell::XWaylandShellState;
use smithay::xwayland::xwm::{Reorder, ResizeEdge, WmWindowProperty, X11Surface, X11Wm, XwmId};
use smithay::xwayland::{XWayland, XWaylandEvent, XwmHandler};
use tracing::{debug, info, warn};

use crate::state::AosState;
use crate::{input, ipc_bridge, launch};

/// 拉起 XWayland 并登记事件源
pub fn start(state: &mut AosState, dh: &DisplayHandle, handle: &LoopHandle<'static, AosState>) {
    if state.xwm.is_some() {
        return;
    }
    state.xwm_loop = Some(handle.clone());

    let (xwayland, client) = match XWayland::spawn(
        dh,
        None,
        std::env::vars_os().filter(|(key, _)| key == "XDG_RUNTIME_DIR"),
        true,
        Stdio::null(),
        Stdio::inherit(),
        |_user_data| {},
    ) {
        Ok(pair) => pair,
        Err(error) => {
            warn!(%error, "启动 XWayland 失败（镜像缺少 Xwayland？）");
            return;
        }
    };
    let client_id = client.id();
    state.xwayland_client = Some(client);
    if let Err(error) = handle.insert_source(xwayland, move |event, _, state| match event {
        XWaylandEvent::Ready {
            x11_socket,
            display_number,
        } => {
            let Some(loop_handle) = state.xwm_loop.clone() else {
                warn!("缺少 calloop 句柄，无法启动 X11 WM");
                return;
            };
            let Some(client) = state.xwayland_client.clone() else {
                warn!("缺少 XWayland 客户端");
                return;
            };
            match X11Wm::start_wm(loop_handle, x11_socket, client) {
                Ok(wm) => {
                    state.xwm = Some(wm);
                    launch::set_x11_display(display_number);
                    info!(display = display_number, "XWayland 就绪");
                }
                Err(error) => warn!(%error, "启动 X11 WM 失败"),
            }
        }
        XWaylandEvent::Error => warn!("XWayland 启动失败"),
    }) {
        warn!(%error, "登记 XWayland 事件源失败");
    } else {
        info!(client = ?client_id, "XWayland 进程已拉起");
    }
}

/// 每帧排空 X11 → Wayland 的剪贴板回传，并重试尚未关联的窗口
pub fn poll(state: &mut AosState) {
    if !state.x11_pending_windows.is_empty() {
        let pending = std::mem::take(&mut state.x11_pending_windows);
        for window in pending {
            match window.wl_surface() {
                Some(wl_surface) => register_x11_window(state, window, wl_surface),
                None => state.x11_pending_windows.push(window),
            }
        }
    }

    let Some(receiver) = state.x11_clipboard.take() else {
        return;
    };
    let mut remaining = None;
    for text in receiver.try_iter() {
        remaining = Some(text);
    }
    match remaining {
        Some(text) if !text.trim().is_empty() => {
            let mimes = vec![
                "text/plain;charset=utf-8".to_string(),
                "text/plain".to_string(),
                "UTF8_STRING".to_string(),
            ];
            set_data_device_selection(
                &state.display_handle,
                &state.seat,
                mimes,
                std::sync::Arc::new(text.clone()),
            );
            if let Ok(mut history) = state.clipboard.lock() {
                history.record(&text);
            }
            debug!(len = text.len(), "X11 剪贴板已同步到 Wayland");
        }
        _ => {
            state.x11_clipboard = Some(receiver);
        }
    }
}

fn pick_text_mime(mimes: &[String]) -> Option<String> {
    ["UTF8_STRING", "text/plain;charset=utf-8", "text/plain"]
        .iter()
        .find(|wanted| mimes.iter().any(|mime| mime == *wanted))
        .map(|mime| (*mime).to_string())
}

/// 读取 X11 选择内容（另起线程，避免阻塞事件循环）
fn spawn_selection_reader(read_fd: OwnedFd) -> Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut file = std::fs::File::from(read_fd);
        let started = Instant::now();
        loop {
            if started.elapsed() > Duration::from_millis(1500) {
                break;
            }
            let mut fds = [PollFd::new(&file, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            };
            match rustix_poll(&mut fds, Some(&timeout)) {
                Ok(0) => continue,
                Ok(_) => {}
                Err(_) => break,
            }
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    data.extend_from_slice(&chunk[..n]);
                    if data.len() >= 64 * 1024 {
                        data.truncate(64 * 1024);
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let text = String::from_utf8_lossy(&data)
            .trim_end_matches('\0')
            .to_string();
        let _ = tx.send(text);
    });
    rx
}

/// 把 X11 窗口加入工作区
fn add_x11_window(state: &mut AosState, window: X11Surface) {
    let Some(wl_surface) = window.wl_surface() else {
        // Xwayland 要等 WM 接受 map 之后才创建/提交 wl_surface，
        // 所以这里必须先 set_mapped，否则永远等不到关联。
        let _ = window.set_mapped(true);
        if !state
            .x11_pending_windows
            .iter()
            .any(|pending| pending.window_id() == window.window_id())
        {
            info!(
                id = window.window_id(),
                "X11 窗口已接受 map，等待 wl_surface 关联"
            );
            state.x11_pending_windows.push(window);
        }
        return;
    };
    register_x11_window(state, window, wl_surface);
}

fn register_x11_window(
    state: &mut AosState,
    window: X11Surface,
    wl_surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
) {
    state
        .x11_pending_windows
        .retain(|pending| pending.window_id() != window.window_id());
    if state
        .workspace
        .all()
        .any(|managed| managed.wl_surface() == &wl_surface)
    {
        return;
    }
    let output = state
        .output_at(state.pointer_location)
        .map(|entry| entry.name.clone())
        .or_else(|| state.primary_name())
        .unwrap_or_default();
    let _ = window.set_mapped(true);
    let id = state.workspace.add_x11(window, wl_surface, output);
    info!(id, "登记 X11 窗口");
    if let Some(window) = state.workspace.get(id).cloned() {
        input::focus_window(state, &window);
    }
    input::relayout(state);
    ipc_bridge::broadcast_surface_list(state);
}

fn remove_x11_window(state: &mut AosState, window: &X11Surface) {
    let Some(wl_surface) = window.wl_surface() else {
        return;
    };
    if state.workspace.remove(&wl_surface).is_some() {
        info!("移除 X11 窗口");
        input::relayout(state);
        input::focus_visible_window(state);
        ipc_bridge::broadcast_surface_list(state);
    }
}

fn track_override(state: &mut AosState, window: &X11Surface) {
    if !state
        .x11_override_windows
        .iter()
        .any(|tracked| tracked.window_id() == window.window_id())
    {
        state.x11_override_windows.push(window.clone());
        debug!("登记 X11 override-redirect 窗口");
    }
}

fn untrack_override(state: &mut AosState, window: &X11Surface) {
    state
        .x11_override_windows
        .retain(|tracked| tracked.window_id() != window.window_id());
}

impl XwmHandler for AosState {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().expect("X11 WM 尚未启动")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        track_override(self, &window);
    }

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        add_x11_window(self, window);
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        track_override(self, &window);
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_pending_windows
            .retain(|pending| pending.window_id() != window.window_id());
        untrack_override(self, &window);
        remove_x11_window(self, &window);
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11_pending_windows
            .retain(|pending| pending.window_id() != window.window_id());
        untrack_override(self, &window);
        remove_x11_window(self, &window);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        // 平铺位置由工作区决定；这里只接受客户端请求的尺寸
        let geometry = window.geometry();
        let rect = Rectangle::new(
            Point::from((x.unwrap_or(geometry.loc.x), y.unwrap_or(geometry.loc.y))),
            smithay::utils::Size::from((
                w.map(|value| value.max(1) as i32)
                    .unwrap_or(geometry.size.w),
                h.map(|value| value.max(1) as i32)
                    .unwrap_or(geometry.size.h),
            )),
        );
        if let Err(error) = window.configure(rect) {
            debug!(%error, "X11 configure 失败");
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        _window: X11Surface,
        _geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        _window: X11Surface,
        _button: u32,
        _resize_edge: ResizeEdge,
    ) {
    }

    fn move_request(&mut self, _xwm: XwmId, _window: X11Surface, _button: u32) {}

    fn property_notify(&mut self, _xwm: XwmId, _window: X11Surface, property: WmWindowProperty) {
        if matches!(property, WmWindowProperty::Title | WmWindowProperty::Class) {
            ipc_bridge::broadcast_surface_list(self);
        }
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, selection: SelectionTarget) -> bool {
        selection == SelectionTarget::Clipboard
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        _selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if let Err(error) = request_data_device_client_selection(&self.seat, mime_type, fd) {
            debug!(%error, "X11 读取 Wayland 剪贴板失败");
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        if selection != SelectionTarget::Clipboard {
            return;
        }
        let Some(mime) = pick_text_mime(&mime_types) else {
            return;
        };
        let Some(loop_handle) = self.xwm_loop.clone() else {
            return;
        };
        let Ok((read_fd, write_fd)) = pipe() else {
            warn!("创建 X11 剪贴板管道失败");
            return;
        };
        let Some(xwm) = self.xwm.as_mut() else {
            return;
        };
        if let Err(error) = xwm.send_selection(selection, mime, write_fd, loop_handle) {
            warn!(%error, "拉取 X11 剪贴板失败");
            return;
        }
        self.x11_clipboard = Some(spawn_selection_reader(read_fd));
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        if selection == SelectionTarget::Clipboard {
            self.x11_clipboard = None;
        }
    }
}

impl smithay::wayland::xwayland_shell::XWaylandShellHandler for AosState {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    fn surface_associated(
        &mut self,
        _xwm: XwmId,
        wl_surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        window: X11Surface,
    ) {
        info!(id = window.window_id(), "X11 窗口已关联 wl_surface");
        if !window.is_mapped() {
            return;
        }
        register_x11_window(self, window, wl_surface);
    }
}
