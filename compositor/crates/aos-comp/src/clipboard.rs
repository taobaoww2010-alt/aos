//! 剪贴板历史
//!
//! 合成器在客户端设置 `wl_data_device` 剪贴板选择时，从数据源读一份文本拷贝，
//! 保留最近若干条到 `$XDG_STATE_HOME/aos/clipboard.json`（默认 `~/.local/state`）。
//!
//! 读取发生在独立线程：数据源由客户端进程持有，写入节奏不受合成器控制。

use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rustix::event::{poll, PollFd, PollFlags};
use rustix::pipe::pipe;
use rustix::time::Timespec;
use serde::{Deserialize, Serialize};
use smithay::input::Seat;
use smithay::wayland::selection::data_device::request_data_device_client_selection;
use tracing::{info, warn};

use crate::state::AosState;

/// 历史保留条数
const LIMIT: usize = 50;
/// 单条文本上限，超出部分丢弃
const MAX_BYTES: usize = 64 * 1024;
/// 等待客户端写入的超时（毫秒）
const TIMEOUT_MS: i32 = 1000;

/// 按优先级尝试的文本 MIME
const TEXT_MIMES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub text: String,
    /// Unix 毫秒时间戳
    pub created_at: u64,
}

/// 剪贴板历史
pub struct ClipboardHistory {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
}

impl ClipboardHistory {
    /// 读取已有历史；文件缺失或损坏时从空列表开始
    pub fn load() -> Self {
        let path = state_file();
        let entries = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Vec<Entry>>(&text).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    /// 记录一条文本；与最近一条相同则不重复写入
    pub fn record(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if self.entries.last().is_some_and(|entry| entry.text == text) {
            return;
        }
        // 同一内容再次复制时提升到最新位置
        self.entries.retain(|entry| entry.text != text);

        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or_default();
        self.entries.push(Entry {
            text: text.to_string(),
            created_at,
        });
        if self.entries.len() > LIMIT {
            let excess = self.entries.len() - LIMIT;
            self.entries.drain(..excess);
        }
        info!(count = self.entries.len(), "剪贴板历史已更新");
        self.flush();
    }

    /// 新的在前，供面板展示
    pub fn items(&self) -> Vec<aos_ipc::ClipboardItem> {
        self.entries
            .iter()
            .rev()
            .map(|entry| aos_ipc::ClipboardItem {
                text: entry.text.clone(),
                created_at: entry.created_at,
            })
            .collect()
    }

    /// 取第 index 条（新的在前）
    pub fn get(&self, index: usize) -> Option<String> {
        self.entries
            .iter()
            .rev()
            .nth(index)
            .map(|entry| entry.text.clone())
    }

    /// 删除第 index 条（新的在前）
    pub fn remove(&mut self, index: usize) -> Option<String> {
        let position = self.entries.len().checked_sub(index + 1)?;
        let entry = self.entries.remove(position);
        self.flush();
        info!(count = self.entries.len(), "剪贴板历史已删除一条");
        Some(entry.text)
    }

    fn flush(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(dir) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(dir) {
                warn!(%error, "创建剪贴板历史目录失败");
                return;
            }
        }
        match serde_json::to_string_pretty(&self.entries) {
            Ok(text) => {
                if let Err(error) = std::fs::write(path, text) {
                    warn!(%error, "写入剪贴板历史失败");
                }
            }
            Err(error) => warn!(%error, "序列化剪贴板历史失败"),
        }
    }
}

/// 读取上一轮 dispatch 中登记的剪贴板选择
pub fn flush_pending(state: &mut AosState) {
    let Some((seat, mime_types)) = state.pending_clipboard.take() else {
        return;
    };
    tracing::debug!(?mime_types, "读取待处理的剪贴板选择");
    capture(state.clipboard.clone(), &seat, mime_types);
}

/// 从当前剪贴板数据源抓取文本
///
/// 由合成器主动向客户端请求数据：先按优先级挑一个文本 MIME，
/// 再开管道让 `wl_data_device` 把内容写进来。
pub fn capture(
    history: Arc<Mutex<ClipboardHistory>>,
    seat: &Seat<AosState>,
    mime_types: Vec<String>,
) {
    let Some(mime) = TEXT_MIMES
        .iter()
        .find(|mime| mime_types.iter().any(|known| known == *mime))
    else {
        // 图片等非文本内容不进入历史
        tracing::debug!(?mime_types, "剪贴板没有可用的文本 MIME");
        return;
    };
    let mime = (*mime).to_string();

    let Ok((read_fd, write_fd)) = pipe() else {
        warn!("创建剪贴板管道失败");
        return;
    };
    if let Err(error) = request_data_device_client_selection(seat, mime.clone(), write_fd) {
        warn!(%error, "请求剪贴板内容失败");
        return;
    }

    std::thread::spawn(move || {
        let mut data = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut file = std::fs::File::from(read_fd);
        loop {
            let mut fds = [PollFd::new(&file, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: TIMEOUT_MS as i64 / 1000,
                tv_nsec: 0,
            };
            match poll(&mut fds, Some(&timeout)) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) => {
                    warn!(%error, "等待剪贴板数据超时");
                    break;
                }
            }
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    data.extend_from_slice(&chunk[..n]);
                    if data.len() >= MAX_BYTES {
                        data.truncate(MAX_BYTES);
                        break;
                    }
                }
                Err(error) => {
                    warn!(%error, "读取剪贴板数据失败");
                    break;
                }
            }
        }

        let text = String::from_utf8_lossy(&data);
        let text = text.trim_end_matches('\0');
        if text.trim().is_empty() {
            return;
        }
        if let Ok(mut history) = history.lock() {
            info!(mime, len = text.len(), "捕获剪贴板内容");
            history.record(text);
        }
    });
}

fn state_file() -> Option<PathBuf> {
    Some(crate::state::state_dir().join("clipboard.json"))
}
