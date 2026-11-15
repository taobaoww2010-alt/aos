//! 网络采样
//!
//! 网卡速率来自 `/proc/net/dev` 的字节计数差值，地址用 `getifaddrs` 读取；
//! 活动连接解析 `/proc/net/tcp` 与 `/proc/net/tcp6`，只保留 ESTABLISHED。

use std::collections::HashMap;
use std::ffi::CStr;
use std::fs;
use std::time::Instant;

/// 一块网卡
pub struct NetRow {
    pub name: String,
    pub addr: String,
    pub rx: f64,
    pub tx: f64,
}

/// 一条活动连接
pub struct ConnRow {
    pub local: String,
    pub remote: String,
    pub state: String,
}

/// 一次网络采样
pub struct NetSample {
    pub interfaces: Vec<NetRow>,
    pub rx_total: f64,
    pub tx_total: f64,
    pub connections: Vec<ConnRow>,
    pub active: usize,
    pub rx_history: Vec<f32>,
    pub tx_history: Vec<f32>,
}

struct Counters {
    rx: u64,
    tx: u64,
}

/// 网络采样器
pub struct Sampler {
    prev: HashMap<String, Counters>,
    prev_at: Option<Instant>,
    rx_history: Vec<f64>,
    tx_history: Vec<f64>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            prev_at: None,
            rx_history: Vec::new(),
            tx_history: Vec::new(),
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
        let addresses = read_addresses();

        let mut interfaces = Vec::new();
        let mut rx_total = 0.0;
        let mut tx_total = 0.0;
        for (name, current) in &counters {
            if name == "lo" {
                continue;
            }
            let (rx, tx) = match self.prev.get(name) {
                Some(prev) => (
                    current.rx.saturating_sub(prev.rx) as f64 / elapsed,
                    current.tx.saturating_sub(prev.tx) as f64 / elapsed,
                ),
                None => (0.0, 0.0),
            };
            rx_total += rx;
            tx_total += tx;
            let addr = addresses.get(name).cloned().unwrap_or_else(|| "--".into());
            interfaces.push(NetRow {
                name: name.clone(),
                addr,
                rx,
                tx,
            });
        }
        // 物理网卡优先，虚拟网桥 / 容器网卡排在后面，只展示前两块
        interfaces.sort_by(|a, b| {
            let rank = |name: &str| -> u8 {
                const VIRTUAL: [&str; 7] =
                    ["docker", "veth", "br-", "cn-", "virbr", "podman", "tap"];
                if VIRTUAL.iter().any(|prefix| name.starts_with(prefix)) {
                    1
                } else {
                    0
                }
            };
            rank(&a.name)
                .cmp(&rank(&b.name))
                .then_with(|| {
                    (b.rx + b.tx)
                        .partial_cmp(&(a.rx + a.tx))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.name.cmp(&b.name))
        });
        interfaces.truncate(2);

        self.prev = counters;
        self.prev_at = Some(now);
        self.push_history(rx_total, tx_total);

        let mut connections = parse_connections("/proc/net/tcp", false);
        connections.extend(parse_connections("/proc/net/tcp6", true));
        let active = connections.len();
        connections.truncate(8);

        NetSample {
            interfaces,
            rx_total,
            tx_total,
            connections,
            active,
            rx_history: normalized(&self.rx_history),
            tx_history: normalized(&self.tx_history),
        }
    }

    fn push_history(&mut self, rx: f64, tx: f64) {
        self.rx_history.push(rx);
        self.tx_history.push(tx);
        if self.rx_history.len() > 24 {
            self.rx_history.remove(0);
        }
        if self.tx_history.len() > 24 {
            self.tx_history.remove(0);
        }
    }
}

/// 历史速率归一化到 0..1，并补齐到 24 格
fn normalized(values: &[f64]) -> Vec<f32> {
    let max = values.iter().copied().fold(0.0_f64, f64::max).max(1.0);
    let mut result = vec![0.0; 24 - values.len().min(24)];
    result.extend(values.iter().map(|value| (value / max) as f32));
    result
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

/// 每块网卡的首选 IPv4 / IPv6 地址
fn read_addresses() -> HashMap<String, String> {
    let mut result: HashMap<String, String> = HashMap::new();
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs 成功时返回由 freeifaddrs 释放的链表，下面只读访问
    unsafe {
        if libc::getifaddrs(&mut addrs) != 0 {
            return result;
        }
        let mut current = addrs;
        while !current.is_null() {
            let item = &*current;
            if !item.ifa_addr.is_null() && !item.ifa_name.is_null() {
                let family = (*item.ifa_addr).sa_family as i32;
                let name = CStr::from_ptr(item.ifa_name).to_string_lossy().to_string();
                if family == libc::AF_INET {
                    if let Some(addr) = format_addr(item.ifa_addr, libc::AF_INET) {
                        result.entry(name).or_insert(addr);
                    }
                } else if family == libc::AF_INET6 {
                    if let Some(addr) = format_addr(item.ifa_addr, libc::AF_INET6) {
                        // 链路本地地址对面板没有意义
                        if !addr.starts_with("fe80") {
                            result.entry(name).or_insert(addr);
                        }
                    }
                }
            }
            current = item.ifa_next;
        }
        libc::freeifaddrs(addrs);
    }
    result
}

/// 把 sockaddr 转成文本
unsafe fn format_addr(addr: *const libc::sockaddr, family: i32) -> Option<String> {
    match family {
        libc::AF_INET => {
            let sin = &*(addr as *const libc::sockaddr_in);
            // s_addr 是网络字节序（大端），需要转换为主机字节序后再取字节数组
            let bytes = sin.sin_addr.s_addr.to_be_bytes();
            Some(std::net::Ipv4Addr::from(bytes).to_string())
        }
        libc::AF_INET6 => {
            let sin6 = &*(addr as *const libc::sockaddr_in6);
            Some(std::net::Ipv6Addr::from(sin6.sin6_addr.s6_addr).to_string())
        }
        _ => None,
    }
}

/// 解析 tcp / tcp6 的连接表
fn parse_connections(path: &str, ipv6: bool) -> Vec<ConnRow> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 4 {
                return None;
            }
            if state_name(fields[3]) != "ESTAB" {
                return None;
            }
            let local = decode_endpoint(fields[1], ipv6)?;
            let remote = decode_endpoint(fields[2], ipv6)?;
            if remote.starts_with("0.0.0.0") || remote.starts_with("[::]") {
                return None;
            }
            Some(ConnRow {
                local,
                remote,
                state: "ESTAB".into(),
            })
        })
        .collect()
}

/// `/proc/net/tcp` 的 `地址:端口` 由十六进制组成，地址按 32 位小端分组
fn decode_endpoint(text: &str, ipv6: bool) -> Option<String> {
    let (addr, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    if ipv6 {
        if addr.len() != 32 {
            return None;
        }
        let mut bytes = [0_u8; 16];
        for group in 0..4 {
            let value = u32::from_str_radix(&addr[group * 8..group * 8 + 8], 16).ok()?;
            bytes[group * 4..group * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let address = std::net::Ipv6Addr::from(bytes);
        Some(format!("[{address}]:{port}"))
    } else {
        let value = u32::from_str_radix(addr, 16).ok()?;
        let bytes = value.to_le_bytes();
        Some(format!(
            "{}.{}.{}.{}:{port}",
            bytes[0], bytes[1], bytes[2], bytes[3]
        ))
    }
}

/// TCP 状态码 → 短名称
fn state_name(code: &str) -> &'static str {
    match code {
        "01" => "ESTAB",
        "02" => "SYN-SENT",
        "03" => "SYN-RECV",
        "04" => "FIN-WAIT",
        "05" => "FIN-WAIT2",
        "06" => "TIME-WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE-WAIT",
        "09" => "LAST-ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        _ => "UNKNOWN",
    }
}

/// 字节速率格式化
pub fn format_rate(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bytes / 1024.0 / 1024.0)
    } else if bytes >= 1024.0 {
        format!("{:.1} KB/s", bytes / 1024.0)
    } else {
        format!("{:.0} B/s", bytes)
    }
}
