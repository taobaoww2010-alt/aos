// 磁盘枚举：直接读 /sys/block，不依赖 lsblk / udev 工具

use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Disk {
    /// /dev/ 下的路径
    pub path: String,
    pub size_gib: f64,
    pub model: String,
    pub removable: bool,
    /// 已有分区数量（>0 表示磁盘上已经装了系统，可以并存安装）
    pub partitions: usize,
    /// 当前 live 介质本身，安装时禁止选中
    pub live: bool,
}

static SKIP_PREFIX: [&str; 7] = ["loop", "ram", "zram", "sr", "fd", "dm-", "md"];

pub fn list() -> Vec<Disk> {
    let live = live_disk_name();
    let mut out = Vec::new();

    let entries = match fs::read_dir("/sys/block") {
        Ok(e) => e,
        Err(_) => return out,
    };

    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !SKIP_PREFIX.iter().any(|p| n.starts_with(p)))
        .filter(|n| !n.starts_with("nbd"))
        .collect();
    names.sort();

    for name in names {
        let size_file = format!("/sys/block/{name}/size");
        let sectors: u64 = match fs::read_to_string(&size_file) {
            Ok(s) => s.trim().parse().unwrap_or(0),
            Err(_) => continue,
        };
        if sectors == 0 {
            continue;
        }
        let size_gib = sectors as f64 * 512.0 / 1024.0 / 1024.0 / 1024.0;
        // 小于 2 GiB 的装置（读卡器里的卡、固件虚拟盘）不展示
        if size_gib < 2.0 {
            continue;
        }

        let model = read_trim(&format!("/sys/block/{name}/device/model"))
            .or_else(|| read_trim(&format!("/sys/block/{name}/device/name")))
            .unwrap_or_else(|| "Disk".to_string());
        let removable = read_trim(&format!("/sys/block/{name}/removable"))
            .map(|v| v == "1")
            .unwrap_or(false);
        let partitions = fs::read_dir(format!("/sys/block/{name}"))
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().join("partition").exists())
                    .count()
            })
            .unwrap_or(0);

        out.push(Disk {
            path: format!("/dev/{name}"),
            live: live.as_deref() == Some(name.as_str()),
            size_gib,
            model,
            removable,
            partitions,
        });
    }
    out
}

/// 通过 live 介质的卷标反查启动盘，避免用户把安装器自己所在的 U 盘擦掉
pub fn live_disk_name() -> Option<String> {
    for label in ["AOSLIVE", "AOSINSTALL", "AOSISO"] {
        let link = format!("/dev/disk/by-label/{label}");
        if let Ok(target) = fs::read_link(&link) {
            let name = target.file_name()?.to_string_lossy().to_string();
            return Some(parent_block(&name));
        }
    }
    None
}

/// sda2 -> sda；nvme0n1p2 -> nvme0n1；mmcblk0p1 -> mmcblk0
pub fn parent_block(name: &str) -> String {
    let trimmed = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.len() < name.len() {
        let stripped = trimmed.trim_end_matches('p');
        if stripped.len() + 1 == trimmed.len() && stripped.ends_with(|c: char| c.is_ascii_digit()) {
            return stripped.to_string();
        }
        return trimmed.to_string();
    }
    name.to_string()
}

fn read_trim(path: &str) -> Option<String> {
    if !Path::new(path).exists() {
        return None;
    }
    let s = fs::read_to_string(path).ok()?;
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 目标磁盘上是否已经有挂载点（live 环境下一般是空盘，防御性检查）
pub fn mounted_partitions(disk: &str) -> Vec<String> {
    let base = Path::new(disk)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let dev = line.split_whitespace().next().unwrap_or("");
        if let Some(part) = dev.strip_prefix("/dev/") {
            if parent_block(part) == base {
                out.push(dev.to_string());
            }
        }
    }
    out
}
