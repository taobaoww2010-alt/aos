//! 进程排行
//!
//! 从 `/proc/<pid>/stat` 读 utime + stime，按两次采样的系统总时间片求 CPU 占用；
//! 内存取 `/proc/<pid>/statm` 的常驻页数。只展示 CPU 占用最高的若干进程。

use std::collections::HashMap;
use std::fs;

/// 一行进程信息
pub struct ProcRow {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem_kb: u64,
}

/// 进程采样器
pub struct Sampler {
    prev: HashMap<u32, u64>,
    prev_total: u64,
    page_size: u64,
    cores: f32,
}

impl Sampler {
    pub fn new() -> Self {
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        let cores = std::thread::available_parallelism()
            .map(|value| value.get() as f32)
            .unwrap_or(1.0);
        Self {
            prev: HashMap::new(),
            prev_total: 0,
            page_size,
            cores,
        }
    }

    pub fn sample(&mut self) -> Vec<ProcRow> {
        let total = crate::sysinfo::read_cpu_times()
            .iter()
            .map(|times| times.total)
            .sum::<u64>();
        let delta_total = total.saturating_sub(self.prev_total).max(1);

        let mut rows = Vec::new();
        let mut current = HashMap::new();
        let Ok(entries) = fs::read_dir("/proc") else {
            return rows;
        };
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Some((name, ticks)) = read_stat(pid) else {
                continue;
            };
            current.insert(pid, ticks);
            let previous = self.prev.get(&pid).copied().unwrap_or(ticks);
            let delta = ticks.saturating_sub(previous) as f32;
            let cpu = (delta / delta_total as f32) * 100.0 * self.cores;
            let mem_kb = read_rss_kb(pid, self.page_size);
            rows.push(ProcRow {
                pid,
                name,
                cpu,
                mem_kb,
            });
        }
        self.prev = current;
        self.prev_total = total;

        rows.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.mem_kb.cmp(&a.mem_kb))
        });
        rows.truncate(12);
        rows
    }
}

/// `/proc/<pid>/stat` 里的进程名与 utime + stime
fn read_stat(pid: u32) -> Option<(String, u64)> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let start = text.find('(')?;
    let end = text.rfind(')')?;
    let name = text[start + 1..end].to_string();
    let rest: Vec<&str> = text[end + 1..].split_whitespace().collect();
    // rest[0] 是 state（第 3 字段），utime 是第 14 字段 → rest[11]
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    Some((name, utime + stime))
}

/// 常驻内存（kB）
fn read_rss_kb(pid: u32, page_size: u64) -> u64 {
    let Ok(text) = fs::read_to_string(format!("/proc/{pid}/statm")) else {
        return 0;
    };
    text.split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u64>().ok())
        .map(|pages| pages * page_size / 1024)
        .unwrap_or(0)
}
