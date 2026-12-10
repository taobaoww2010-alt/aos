//! AOS 进程间协议
//!
//! 合成器（aos-comp）是唯一的状态权威，Shell 各进程通过本协议读取状态、发起请求。
//! 传输层是 Unix socket 上的 NDJSON：一行一个 JSON 对象，靠 `type` 字段区分类型。
//! 默认 socket 路径为 `$XDG_RUNTIME_DIR/aos/ipc.sock`，无 XDG_RUNTIME_DIR 时回退 `/tmp/aos-ipc.sock`（详见 `default_socket_path`）。
//!
//! 本 crate 不依赖 Smithay 与 Slint，Agent 侧也能直接复用。

use std::path::{Path, PathBuf};

mod client;
pub mod mind;
mod proto;
mod server;
pub mod slot;
pub mod theme;
pub mod will;

pub use client::IpcClient;
pub use proto::{
    AgentTraceItem, BluetoothDevice, ClipboardItem, Event, Request, SurfaceInfo, WifiNetwork,
};
pub use server::IpcServer;
pub use slot::{
    append_cmdline, boot_cmdline, read_slot_state, slot_ledger, SlotError, SlotId, SlotPhase,
    SlotRecord, SlotState, SlotStore, SlotTransition,
};
pub use will::{read_ledger, WillError, WillMutation, WillPath, WillState, WillStore};

/// 默认 socket 路径。
///
/// 优先 `$XDG_RUNTIME_DIR/aos/ipc.sock`；没有 XDG_RUNTIME_DIR 时回退到 `/tmp/aos-ipc.sock`，
/// 保证在容器或调试环境里也能跑起来。
pub fn default_socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("aos/ipc.sock"),
        // 正常桌面会话一定有 XDG_RUNTIME_DIR；这里只是调试兜底
        _ => PathBuf::from("/tmp/aos-ipc.sock"),
    }
}

/// 构造某个目录下的 socket 路径（测试与多实例场景使用）
pub fn socket_path_in(dir: impl AsRef<Path>) -> PathBuf {
    dir.as_ref().join("ipc.sock")
}
