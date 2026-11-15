//! 系统采样
//!
//! 数据全部来自 `/proc` 与 `/sys`，不依赖外部命令：
//! CPU 占用按两次采样之间的 jiffies 差值计算，内存 / 交换取 `/proc/meminfo`，
//! 主机名、内核、系统名、运行时长、负载、电池分别读对应的 proc/sys 文件。

use std::fs;

/// 单个 CPU 核（或聚合行）的累计时间片
#[derive(Clone, Copy)]
pub struct CpuTimes {
    pub idle: u64,
    pub total: u64,
}

/// 一次系统采样结果
pub struct SystemSample {
    pub hostname: String,
    pub os_name: String,
    pub kernel: String,
    pub uptime: String,
    pub load: String,
    pub battery: String,
    pub cpu_model: String,
    pub cpu_freq_mhz: u32,
    pub core_count: usize,
    pub cpu_usage: f32,
    pub cores: Vec<f32>,
    pub mem_used_kb: u64,
    pub mem_total_kb: u64,
    pub swap_used_kb: u64,
    pub swap_total_kb: u64,
}

/// 读取 `/proc/stat` 里每个 `cpuN` 的累计时间片
pub fn read_cpu_times() -> Vec<CpuTimes> {
    let Ok(text) = fs::read_to_string("/proc/stat") else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| line.starts_with("cpu"))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?;
            // 跳过聚合行 `cpu`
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
        let cores: Vec<f32> = times
            .iter()
            .enumerate()
            .map(|(index, now)| match self.prev.get(index) {
                Some(prev) if now.total > prev.total => {
                    let delta = (now.total - prev.total) as f32;
                    let idle = now.idle.saturating_sub(prev.idle) as f32;
                    100.0 * (1.0 - idle / delta).clamp(0.0, 1.0)
                }
                _ => 0.0,
            })
            .collect();
        let cpu_usage = if cores.is_empty() {
            0.0
        } else {
            cores.iter().sum::<f32>() / cores.len() as f32
        };
        self.prev = times;

        let (mem_total_kb, mem_available_kb, swap_total_kb, swap_free_kb) = memory();
        let mem_used_kb = mem_total_kb.saturating_sub(mem_available_kb);

        SystemSample {
            hostname: read_trim("/proc/sys/kernel/hostname"),
            os_name: os_name(),
            kernel: read_trim("/proc/sys/kernel/osrelease"),
            uptime: uptime(),
            load: load(),
            battery: battery(),
            cpu_model: cpu_model(),
            cpu_freq_mhz: cpu_freq(),
            core_count: cores.len(),
            cpu_usage,
            cores,
            mem_used_kb,
            mem_total_kb,
            swap_used_kb: swap_total_kb.saturating_sub(swap_free_kb),
            swap_total_kb,
        }
    }
}

fn read_trim(path: &str) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

/// `/etc/os-release` 的 `PRETTY_NAME`，去掉引号
fn os_name() -> String {
    let Ok(text) = fs::read_to_string("/etc/os-release") else {
        return String::new();
    };
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("PRETTY_NAME=") {
            return value.trim_matches('"').to_string();
        }
    }
    String::new()
}

/// `/proc/meminfo` 的四个关键值（kB）
fn memory() -> (u64, u64, u64, u64) {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return (0, 0, 0, 0);
    };
    let mut total = 0;
    let mut available = 0;
    let mut swap_total = 0;
    let mut swap_free = 0;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let value = parts
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "MemTotal:" => total = value,
            "MemAvailable:" => available = value,
            "SwapTotal:" => swap_total = value,
            "SwapFree:" => swap_free = value,
            _ => {}
        }
    }
    (total, available, swap_total, swap_free)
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

/// 1/5/15 分钟负载
fn load() -> String {
    let text = read_trim("/proc/loadavg");
    let values: Vec<&str> = text.split_whitespace().take(3).collect();
    if values.len() == 3 {
        values.join(" ")
    } else {
        "--".to_string()
    }
}

/// 电池电量；无机型返回 `--`
fn battery() -> String {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return "--".to_string();
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("BAT") {
            continue;
        }
        let capacity = read_trim(&format!("{}/capacity", entry.path().display()));
        let status = read_trim(&format!("{}/status", entry.path().display()));
        if !capacity.is_empty() {
            return format!("{capacity}% {status}");
        }
    }
    "--".to_string()
}

/// CPU 型号
fn cpu_model() -> String {
    let Ok(text) = fs::read_to_string("/proc/cpuinfo") else {
        return String::new();
    };
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("model name") {
            return value
                .split_once(':')
                .map(|(_, value)| value.trim().to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// 当前频率（MHz），优先 scaling_cur_freq，退回 cpuinfo 的 cpu MHz
fn cpu_freq() -> u32 {
    if let Ok(text) = fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq") {
        if let Ok(khz) = text.trim().parse::<u32>() {
            return khz / 1000;
        }
    }
    let Ok(text) = fs::read_to_string("/proc/cpuinfo") else {
        return 0;
    };
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("cpu MHz") {
            if let Some((_, value)) = value.split_once(':') {
                return value.trim().parse::<f32>().unwrap_or(0.0) as u32;
            }
        }
    }
    0
}

/// 把 kB 格式化成便于阅读的容量
pub fn format_kb(kb: u64) -> String {
    let mb = kb as f64 / 1024.0;
    if mb >= 1024.0 {
        format!("{:.1}G", mb / 1024.0)
    } else {
        format!("{:.0}M", mb)
    }
}
