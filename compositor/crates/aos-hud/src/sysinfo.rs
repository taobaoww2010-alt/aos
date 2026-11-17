//! 系统采样（左栏代理场）
//!
//! 只保留左栏真正使用的最小数据集：CPU 占用、内存与根分区占用、
//! 主机名和运行时长。数据来自 `/proc`、`/sys` 与 `statvfs`。

use std::fs;

/// 单个 CPU 核的累计时间片
#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

/// 一次系统采样结果；比例字段均为 0..1
pub struct SystemSample {
    pub hostname: String,
    pub uptime: String,
    pub cpu_usage: f32,
    pub mem_usage: f32,
    pub disk_usage: f32,
}

/// CPU 采样器：保存上一次的累计值，用于求差值
pub struct Sampler {
    prev: Vec<CpuTimes>,
}

impl Sampler {
    pub fn new() -> Self {
        Self { prev: Vec::new() }
    }

    pub fn sample(&mut self) -> SystemSample {
        let times = read_cpu_times();
        let cpu_usage = cpu_usage(&self.prev, &times);
        self.prev = times;

        SystemSample {
            hostname: read_trim("/proc/sys/kernel/hostname"),
            uptime: uptime(),
            cpu_usage,
            mem_usage: mem_usage(),
            disk_usage: disk_usage(),
        }
    }
}

/// 聚合所有核心的 busy / total 差值
fn cpu_usage(prev: &[CpuTimes], now: &[CpuTimes]) -> f32 {
    let mut busy = 0.0_f32;
    let mut total = 0.0_f32;
    for (index, current) in now.iter().enumerate() {
        let Some(before) = prev.get(index) else {
            continue;
        };
        if current.total > before.total {
            let delta = (current.total - before.total) as f32;
            let idle = current.idle.saturating_sub(before.idle) as f32;
            busy += delta - idle;
            total += delta;
        }
    }
    if total > 0.0 {
        (busy / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 读取 `/proc/stat` 里每个 `cpuN` 的累计时间片
fn read_cpu_times() -> Vec<CpuTimes> {
    let Ok(text) = fs::read_to_string("/proc/stat") else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| line.starts_with("cpu"))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?;
            if name == "cpu" {
                return None;
            }
            let values: Vec<u64> = parts.filter_map(|value| value.parse().ok()).collect();
            if values.len() < 4 {
                return None;
            }
            // user nice system idle iowait irq softirq steal
            let idle = values[3] + values.get(4).copied().unwrap_or(0);
            let total: u64 = values.iter().take(8).sum();
            Some(CpuTimes { idle, total })
        })
        .collect()
}

/// `/proc/meminfo` 的已用比例
fn mem_usage() -> f32 {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return 0.0;
    };
    let mut total = 0_u64;
    let mut available = 0_u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let value = parts
            .next()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "MemTotal:" => total = value,
            "MemAvailable:" => available = value,
            _ => {}
        }
    }
    if total == 0 {
        0.0
    } else {
        ((total.saturating_sub(available)) as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// 根分区已用比例
fn disk_usage() -> f32 {
    // SAFETY: statvfs 只写入调用方提供的结构体，路径是静态 NUL 结尾字符串
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c"/".as_ptr(), &mut stat) != 0 {
            return 0.0;
        }
        let total = stat.f_blocks as f64 * stat.f_frsize as f64;
        let free = stat.f_bavail as f64 * stat.f_frsize as f64;
        if total <= 0.0 {
            0.0
        } else {
            ((total - free) / total).clamp(0.0, 1.0) as f32
        }
    }
}

fn read_trim(path: &str) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

/// 运行时长，格式 `2d 03:14`
fn uptime() -> String {
    let text = read_trim("/proc/uptime");
    let seconds = text
        .split_whitespace()
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours:02}:{minutes:02}")
    } else {
        format!("{hours:02}:{minutes:02}")
    }
}
