//! Headless agent 后端：不依赖显示栈、不依赖 LLM 的状态内核。
//!
//! 语义来自 `baseline/aos_baseline.c`（IPC + WillPatch + 账本 + 白名单 +
//! 重启恢复），落回 Rust 基线。此路径**不**创建 `Display`/`ListeningSocket`，
//! **不**写终端配色、壁纸、空闲通知——这些都是显示/会话副作用
//! （证据：`main.rs:53-86` 的显示路径）。
//!
//! 主循环用 calloop 的周期定时器排空 IPC，模式与
//! `backend/drm.rs:616-633` 一致，但状态类型换成轻量的 [`HeadlessState`]。

use std::time::Duration;

use aos_ipc::{IpcServer, WillStore};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::EventLoop;
use tracing::info;

/// IPC 轮询节拍。headless 没有渲染帧，用固定节拍驱动请求处理。
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Headless 状态内核：只有 IPC 服务与意志账本，不含任何 Smithay 显示类型。
pub struct HeadlessState {
    /// Unix socket 服务端
    pub ipc: IpcServer,
    /// 意志状态与 append-only 账本
    pub will: WillStore,
}

impl HeadlessState {
    /// 绑定 IPC 并从 `/var/lib/aos` 恢复意志状态
    pub fn new(socket_path: impl AsRef<std::path::Path>) -> anyhow::Result<Self> {
        let ipc = IpcServer::bind(socket_path)?;
        let will = WillStore::open_default()?;
        Ok(Self { ipc, will })
    }
}

/// 启动 headless 主循环。调用方不应再创建 Wayland `Display`。
pub fn run(mut state: HeadlessState) -> anyhow::Result<()> {
    let mut event_loop: EventLoop<'static, HeadlessState> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    handle
        .insert_source(
            Timer::from_duration(POLL_INTERVAL),
            |_: std::time::Instant, _: &mut (), state: &mut HeadlessState| {
                crate::ipc_bridge::poll_headless(state);
                TimeoutAction::ToDuration(POLL_INTERVAL)
            },
        )
        .map_err(|_| anyhow::anyhow!("注册 headless IPC 定时器失败"))?;

    info!(
        socket = %state.ipc.path().display(),
        generation = state.will.generation(),
        "headless agent 内核进入主循环（无显示栈、无 LLM）"
    );
    loop {
        event_loop.dispatch(None, &mut state)?;
    }
}
