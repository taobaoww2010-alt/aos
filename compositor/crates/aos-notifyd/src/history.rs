//! 通知历史
//!
//! 内存里保留最近 `LIMIT` 条，同时写入
//! `$XDG_STATE_HOME/aos/notifications.json`（默认 `~/.local/state`）。
//! 写入失败只告警，不影响弹窗。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 历史保留条数
const LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// Unix 毫秒时间戳
    pub created_at: u64,
}

pub struct History {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
}

impl History {
    /// 读取已有历史；文件不存在或格式错误时从空列表开始
    pub fn load() -> Self {
        let path = state_file();
        let entries = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Vec<Entry>>(&text).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    /// 追加一条记录并落盘
    pub fn record(&mut self, id: u32, app: &str, summary: &str, body: &str) {
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or_default();
        self.entries.push(Entry {
            id,
            app: app.to_string(),
            summary: summary.to_string(),
            body: body.to_string(),
            created_at,
        });
        if self.entries.len() > LIMIT {
            let excess = self.entries.len() - LIMIT;
            self.entries.drain(..excess);
        }
        self.flush();
    }

    fn flush(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(dir) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(dir) {
                tracing::warn!(%error, "创建通知历史目录失败");
                return;
            }
        }
        match serde_json::to_string_pretty(&self.entries) {
            Ok(text) => {
                if let Err(error) = std::fs::write(path, text) {
                    tracing::warn!(%error, "写入通知历史失败");
                }
            }
            Err(error) => tracing::warn!(%error, "序列化通知历史失败"),
        }
    }
}

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("aos/notifications.json"))
}
