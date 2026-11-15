//! 磁盘用量
//!
//! 从 `/proc/mounts` 取真实块设备挂载点，再用 `statvfs` 计算已用比例。

use std::collections::HashSet;
use std::ffi::CString;
use std::fs;

/// 一行磁盘信息
pub struct DiskRow {
    pub mount: String,
    pub detail: String,
    pub used: f32,
}

/// 支持的本地文件系统
const FILESYSTEMS: [&str; 8] = [
    "ext4", "xfs", "btrfs", "vfat", "exfat", "ntfs3", "f2fs", "zfs",
];

pub fn sample() -> Vec<DiskRow> {
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let (device, mount, fstype) = (fields[0], fields[1], fields[2]);
        if !device.starts_with("/dev/") || !FILESYSTEMS.contains(&fstype) {
            continue;
        }
        if !seen.insert(device.to_string()) {
            continue;
        }
        let Some((total, free, _avail)) = statvfs(mount) else {
            continue;
        };
        if total == 0 {
            continue;
        }
        let used = total.saturating_sub(free);
        rows.push(DiskRow {
            mount: mount.to_string(),
            detail: format!("{} / {}", format_bytes(used), format_bytes(total)),
            used: (used as f64 / total as f64) as f32,
        });
    }
    rows.sort_by(|a, b| {
        let rank = |mount: &str| match mount {
            "/" => 0,
            "/home" => 1,
            "/boot" => 2,
            _ => 3,
        };
        rank(&a.mount)
            .cmp(&rank(&b.mount))
            .then_with(|| a.mount.cmp(&b.mount))
    });
    rows.truncate(5);
    rows
}

fn statvfs(path: &str) -> Option<(u64, u64, u64)> {
    let path = CString::new(path).ok()?;
    let mut buffer: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: 传入合法的 C 字符串与可写的 statvfs 结构
    if unsafe { libc::statvfs(path.as_ptr(), &mut buffer) } != 0 {
        return None;
    }
    let block = buffer.f_frsize.max(1);
    let total = buffer.f_blocks as u64 * block;
    let free = buffer.f_bfree as u64 * block;
    let available = buffer.f_bavail as u64 * block;
    Some((total, free, available))
}

fn format_bytes(bytes: u64) -> String {
    let gb = bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    if gb >= 1.0 {
        format!("{gb:.1}G")
    } else {
        format!("{:.0}M", bytes as f64 / 1024.0 / 1024.0)
    }
}
