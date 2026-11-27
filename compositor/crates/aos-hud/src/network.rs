//! 网络采样
//!
//! 只累计非 loopback 网卡的收发速率，供左栏的 I/O 仪表使用。
//! 字节计数来自 `/proc/net/dev` 的两次差值。

use std::collections::HashMap;
use std::fs;
use std::time::Instant;

/// 一次网络采样；单位 字节/秒
pub struct NetSample {
    pub rx_total: f64,
    pub tx_total: f64,
    /// 网卡累计收 / 发字节（不含 loopback）
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

struct Counters {
    rx: u64,
    tx: u64,
}

/// 网络采样器
pub struct Sampler {
    prev: HashMap<String, Counters>,
    prev_at: Option<Instant>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            prev_at: None,
        }
    }

    pub fn sample(&mut self) -> NetSample {
        let counters = read_dev_counters();
        let now = Instant::now();
        let elapsed = self
            .prev_at
            .map(|at| now.duration_since(at).as_secs_f64())
            .unwrap_or(1.0)
            .max(0.001);

        let mut rx_total = 0.0;
        let mut tx_total = 0.0;
        let mut rx_bytes = 0_u64;
        let mut tx_bytes = 0_u64;
        for (name, current) in &counters {
            if name == "lo" {
                continue;
            }
            rx_bytes += current.rx;
            tx_bytes += current.tx;
            if let Some(prev) = self.prev.get(name) {
                rx_total += current.rx.saturating_sub(prev.rx) as f64 / elapsed;
                tx_total += current.tx.saturating_sub(prev.tx) as f64 / elapsed;
            }
        }

        self.prev = counters;
        self.prev_at = Some(now);
        NetSample {
            rx_total,
            tx_total,
            rx_bytes,
            tx_bytes,
        }
    }
}

/// `/proc/net/dev` 的接收 / 发送字节数
fn read_dev_counters() -> HashMap<String, Counters> {
    let mut result = HashMap::new();
    let Ok(text) = fs::read_to_string("/proc/net/dev") else {
        return result;
    };
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let values: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|value| value.parse().ok())
            .collect();
        if values.len() < 9 {
            continue;
        }
        result.insert(
            name.trim().to_string(),
            Counters {
                rx: values[0],
                tx: values[8],
            },
        );
    }
    result
}
