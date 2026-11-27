//! 文件架：扫描 ~/AOS/Shelf，给出底部文件架需要的条目

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 文件架最多显示的条目（1024 宽下四条以内不挤）
pub const MAX_ITEMS: usize = 4;

pub struct Entry {
    pub name: String,
    pub size: String,
    pub path: String,
}

/// 文件架目录：`$HOME/AOS/Shelf`
pub fn dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join("AOS").join("Shelf")
}

pub fn ensure(dir: &Path) {
    if let Err(error) = fs::create_dir_all(dir) {
        tracing::debug!(%error, path = %dir.display(), "创建文件架目录失败");
    }
}

/// 返回最近修改的条目与超出上限的数量
pub fn scan(dir: &Path) -> (Vec<Entry>, usize) {
    let Ok(read) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut files: Vec<(SystemTime, Entry)> = read
        .flatten()
        .filter_map(|item| {
            let path = item.path();
            let meta = item.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                return None;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((
                modified,
                Entry {
                    name,
                    size: format_size(meta.len()),
                    path: path.to_string_lossy().to_string(),
                },
            ))
        })
        .collect();
    files.sort_by_key(|left| std::cmp::Reverse(left.0));
    let extra = files.len().saturating_sub(MAX_ITEMS);
    let items = files.into_iter().take(MAX_ITEMS).map(|(_, entry)| entry).collect();
    (items, extra)
}

fn format_size(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 1.0 {
        format!("{bytes} B")
    } else if kb < 1024.0 {
        format!("{kb:.0} KB")
    } else {
        let mb = kb / 1024.0;
        if mb < 1024.0 {
            format!("{mb:.1} MB")
        } else {
            format!("{:.1} GB", mb / 1024.0)
        }
    }
}
