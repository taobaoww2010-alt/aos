//! 系统控制后端
//!
//! 音频 / 网络 / 蓝牙 / 电池 / 亮度全部通过外部 CLI 读写。为避免 `nmcli`、
//! `bluetoothctl` 阻塞渲染，所有命令都在独立线程执行，主循环只做非阻塞收包与广播。
//! 每个子系统带 `available` 标志：虚拟机或缺少硬件的机器上 UI 显示 `N/A`。

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{BluetoothDevice, Event, Request, WifiNetwork};
use serde::Deserialize;

use crate::launch;
use crate::state::AosState;

/// 后台轮询间隔
const REFRESH_INTERVAL: Duration = Duration::from_secs(3);
/// 普通命令超时
const CMD_TIMEOUT: Duration = Duration::from_secs(2);
/// 蓝牙扫描超时
const SCAN_TIMEOUT: Duration = Duration::from_secs(8);
/// 安全状态轮询间隔（SSH / 防火墙 / 免密 sudo）
const SECURITY_INTERVAL: Duration = Duration::from_secs(15);
/// 更新状态轮询间隔（读 `aos-update` 的检查缓存，不访问网络）
const UPDATE_INTERVAL: Duration = Duration::from_secs(600);
/// Tailscale 状态轮询周期
const TAILSCALE_INTERVAL: Duration = Duration::from_secs(15);
/// 安全 / 更新查询允许稍长的执行时间（要起外部进程）
const QUERY_TIMEOUT: Duration = Duration::from_secs(6);
/// 一份系统状态快照
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemSnapshot {
    pub audio_available: bool,
    pub volume: u32,
    pub muted: bool,
    pub mic_muted: bool,
    pub network_available: bool,
    pub wifi_enabled: bool,
    pub ethernet: bool,
    pub ssid: String,
    pub signal: u32,
    pub ip: String,
    /// 默认 DNS，多个用逗号连接
    pub dns: String,
    /// 默认网关
    pub gateway: String,
    /// 活动 Wi-Fi 的频段与信道，如 `5 GHz · ch 44`
    pub band: String,
    /// NetworkManager 判定为门户 / 受限网络
    pub portal: bool,
    pub bluetooth_available: bool,
    pub bluetooth_powered: bool,
    pub bluetooth_adapter: String,
    pub battery_present: bool,
    pub battery_percent: u32,
    pub battery_charging: bool,
    pub brightness_available: bool,
    pub brightness: u32,
    pub power_profile: String,
}

/// 更新状态，来自 `aos-update status --json`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateInfo {
    pub available: bool,
    pub version: String,
    pub channel: String,
}

/// 安全状态，来自 `aos-security status --json`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SecuritySnapshot {
    pub ssh_enabled: bool,
    pub firewall_running: bool,
    pub sudo_active: bool,
    pub sudo_until: String,
}

/// Tailscale 状态，来自 `aos-tailscale status --json`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TailscaleSnapshot {
    pub installed: bool,
    pub running: bool,
    pub logged_in: bool,
    pub ip: String,
    pub hostname: String,
    pub peers: u32,
    pub exit_node: String,
}

/// 这些结构只解析我们自己 CLI 的输出，未知字段忽略
#[derive(Debug, Deserialize)]
struct UpdateJson {
    available: bool,
    #[serde(default)]
    version: String,
    #[serde(default)]
    channel: String,
}

#[derive(Debug, Deserialize)]
struct SecurityJson {
    ssh_enabled: bool,
    firewall_running: bool,
    sudo_active: bool,
    #[serde(default)]
    sudo_until: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TailscaleJson {
    #[serde(default)]
    installed: bool,
    #[serde(default)]
    running: bool,
    #[serde(default)]
    logged_in: bool,
    #[serde(default)]
    ip: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    peers: u32,
    #[serde(default)]
    exit_node: String,
}

/// 主循环发给后台线程的指令
enum SystemCommand {
    SetVolume(u32),
    ToggleMute,
    ToggleMicMute,
    SetBrightness(u32),
    WifiSetEnabled(bool),
    WifiScan,
    WifiConnect { ssid: String, password: String },
    WifiDisconnect,
    BluetoothSetEnabled(bool),
    BluetoothScan,
    BluetoothToggleDevice(String),
    SetPowerProfile(String),
    Power(String),
    SetSsh(bool),
    SpeedTest,
    WifiShare,
}

/// 后台线程回传的更新
enum Update {
    Snapshot(SystemSnapshot),
    WifiList(Vec<WifiNetwork>),
    BluetoothDevices(Vec<BluetoothDevice>),
    Notice(String),
    UpdateInfo(UpdateInfo),
    Security(SecuritySnapshot),
    Tailscale(TailscaleSnapshot),
    Speed { down_kbps: u32, latency_ms: u32 },
    Qr { text: String, path: String },
}

/// 与后台线程的桥
pub struct SystemBridge {
    tx: Sender<SystemCommand>,
    rx: Receiver<Update>,
    /// 最近一次广播出去的状态
    pub snapshot: SystemSnapshot,
    /// 最近一次更新检查结果
    pub update: UpdateInfo,
    /// 最近一次安全状态
    pub security: SecuritySnapshot,
    pub tailscale: TailscaleSnapshot,
}

impl SystemBridge {
    /// 启动后台线程；线程随进程结束退出
    pub fn start() -> Self {
        let (tx, command_rx) = mpsc::channel();
        let (update_tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("aos-system".into())
            .spawn(move || worker(command_rx, update_tx));
        if let Err(error) = spawned {
            tracing::warn!(%error, "系统状态线程启动失败");
        }
        Self {
            tx,
            rx,
            snapshot: SystemSnapshot::default(),
            update: UpdateInfo::default(),
            security: SecuritySnapshot::default(),
            tailscale: TailscaleSnapshot::default(),
        }
    }
}

fn worker(rx: Receiver<SystemCommand>, tx: Sender<Update>) {
    let mut last = SystemSnapshot::default();
    let mut next_security = Instant::now();
    let mut next_update = Instant::now();
    let mut next_tailscale = Instant::now();
    loop {
        let command = match rx.recv_timeout(REFRESH_INTERVAL) {
            Ok(command) => Some(command),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };

        if let Some(command) = command {
            execute(command, &tx);
        }

        let snapshot = read_snapshot();
        if snapshot != last {
            let _ = tx.send(Update::Snapshot(snapshot.clone()));
            last = snapshot;
        }

        let now = Instant::now();
        if now >= next_security {
            next_security = now + SECURITY_INTERVAL;
            if let Some(security) = read_security() {
                let _ = tx.send(Update::Security(security));
            }
        }
        if now >= next_update {
            next_update = now + UPDATE_INTERVAL;
            if let Some(info) = read_update() {
                let _ = tx.send(Update::UpdateInfo(info));
            }
        }
        if now >= next_tailscale {
            next_tailscale = now + TAILSCALE_INTERVAL;
            if let Some(snapshot) = read_tailscale() {
                let _ = tx.send(Update::Tailscale(snapshot));
            }
        }
    }
}

/// 执行一条用户操作，失败时回传提示
fn execute(command: SystemCommand, tx: &Sender<Update>) {
    match command {
        SystemCommand::SetVolume(percent) => {
            set_volume("@DEFAULT_AUDIO_SINK@", percent, tx, "音量");
        }
        SystemCommand::ToggleMute => {
            let muted = read_snapshot().muted;
            if run_ok("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]) {
                notice(
                    tx,
                    if muted {
                        "已取消静音"
                    } else {
                        "已静音"
                    },
                );
            } else {
                notice(tx, "静音切换失败");
            }
        }
        SystemCommand::ToggleMicMute => {
            let mic_muted = read_snapshot().mic_muted;
            if run_ok("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]) {
                notice(
                    tx,
                    if mic_muted {
                        "麦克风已开启"
                    } else {
                        "麦克风已静音"
                    },
                );
            } else {
                notice(tx, "麦克风切换失败");
            }
        }
        SystemCommand::SetBrightness(percent) => {
            if run_ok("brightnessctl", &["set", &format!("{percent}%")]) {
                notice(tx, &format!("亮度 {percent}%"));
            } else {
                notice(tx, "亮度设置失败");
            }
        }
        SystemCommand::WifiSetEnabled(enabled) => {
            let state = if enabled { "on" } else { "off" };
            if run_ok("nmcli", &["radio", "wifi", state]) {
                notice(
                    tx,
                    if enabled {
                        "Wi-Fi 已开启"
                    } else {
                        "Wi-Fi 已关闭"
                    },
                );
            } else {
                notice(tx, "Wi-Fi 开关失败");
            }
        }
        SystemCommand::WifiScan => {
            let _ = tx.send(Update::WifiList(read_wifi_list()));
        }
        SystemCommand::WifiConnect { ssid, password } => {
            let mut args = vec!["--wait", "20", "device", "wifi", "connect", ssid.as_str()];
            if !password.is_empty() {
                args.push("password");
                args.push(password.as_str());
            }
            match run_timeout("nmcli", &args, Duration::from_secs(25)) {
                Some((true, _, _)) => notice(tx, &format!("已连接 Wi-Fi：{ssid}")),
                Some((false, _, stderr)) => {
                    notice(tx, &format!("连接失败：{}", first_line(&stderr)));
                }
                None => notice(tx, "连接超时"),
            }
        }
        SystemCommand::WifiDisconnect => {
            if let Some(device) = wifi_device() {
                if run_ok("nmcli", &["device", "disconnect", &device]) {
                    notice(tx, "已断开 Wi-Fi");
                } else {
                    notice(tx, "断开失败");
                }
            } else {
                notice(tx, "没有可断开的 Wi-Fi 设备");
            }
        }
        SystemCommand::BluetoothSetEnabled(enabled) => {
            let state = if enabled { "on" } else { "off" };
            if run_ok("bluetoothctl", &["power", state]) {
                notice(
                    tx,
                    if enabled {
                        "蓝牙已开启"
                    } else {
                        "蓝牙已关闭"
                    },
                );
            } else {
                notice(tx, "蓝牙开关失败");
            }
        }
        SystemCommand::BluetoothScan => {
            // 扫描会阻塞到超时；结果之后单独查询
            let _ = run_timeout(
                "bluetoothctl",
                &["--timeout", "6", "scan", "on"],
                SCAN_TIMEOUT,
            );
            let _ = tx.send(Update::BluetoothDevices(read_bluetooth_devices()));
        }
        SystemCommand::BluetoothToggleDevice(address) => {
            let devices = read_bluetooth_devices();
            let device = devices.iter().find(|item| item.address == address);
            let succeeded = match device {
                Some(device) if device.connected => {
                    run_ok("bluetoothctl", &["disconnect", &address])
                }
                Some(device) if device.paired => run_ok("bluetoothctl", &["connect", &address]),
                Some(_) => {
                    let paired = run_ok("bluetoothctl", &["pair", &address]);
                    let trusted = run_ok("bluetoothctl", &["trust", &address]);
                    let connected = run_ok("bluetoothctl", &["connect", &address]);
                    (paired || trusted) && connected
                }
                None => false,
            };
            if succeeded {
                notice(tx, "蓝牙操作完成");
            } else {
                notice(tx, "蓝牙操作失败");
            }
            let _ = tx.send(Update::BluetoothDevices(read_bluetooth_devices()));
        }
        SystemCommand::SetPowerProfile(profile) => {
            if run_ok("powerprofilesctl", &["set", &profile]) {
                notice(tx, &format!("电源模式：{profile}"));
            } else {
                notice(tx, "电源模式切换失败");
            }
        }
        SystemCommand::Power(action) => match action.as_str() {
            "logout" => {
                let user = std::env::var("USER").unwrap_or_else(|_| "aos".into());
                let _ = run_timeout(
                    "loginctl",
                    &["terminate-user", &user],
                    Duration::from_secs(3),
                );
            }
            "suspend" | "reboot" | "poweroff" => {
                let _ = run_timeout("systemctl", &[action.as_str()], Duration::from_secs(3));
            }
            other => notice(tx, &format!("未知电源动作：{other}")),
        },
        SystemCommand::SetSsh(enabled) => {
            let action = if enabled { "on" } else { "off" };
            match run_timeout("aos-security", &["ssh", action], Duration::from_secs(20)) {
                Some((true, _, _)) => notice(
                    tx,
                    if enabled {
                        "SSH 已开启（仅公钥 + 限速）"
                    } else {
                        "SSH 已关闭"
                    },
                ),
                Some((false, _, stderr)) => {
                    notice(tx, &format!("SSH 操作失败：{}", first_line(&stderr)))
                }
                None => notice(tx, "SSH 操作超时或 aos-security 未安装"),
            }
            if let Some(security) = read_security() {
                let _ = tx.send(Update::Security(security));
            }
        }
        SystemCommand::SpeedTest => {
            let url = speedtest_url();
            match run_timeout(
                "curl",
                &[
                    "-sS",
                    "-o",
                    "/dev/null",
                    "-w",
                    "%{speed_download} %{time_starttransfer}",
                    "--max-time",
                    "20",
                    &url,
                ],
                Duration::from_secs(25),
            ) {
                Some((true, stdout, _)) => {
                    let mut parts = stdout.split_whitespace();
                    let bytes_per_second = parts.next().and_then(|v| v.parse::<f64>().ok());
                    let first_byte = parts.next().and_then(|v| v.parse::<f64>().ok());
                    match (bytes_per_second, first_byte) {
                        (Some(speed), Some(latency)) => {
                            let _ = tx.send(Update::Speed {
                                down_kbps: (speed * 8.0 / 1000.0) as u32,
                                latency_ms: (latency * 1000.0) as u32,
                            });
                        }
                        _ => notice(tx, "测速结果解析失败"),
                    }
                }
                Some((false, _, stderr)) => {
                    notice(tx, &format!("测速失败：{}", first_line(&stderr)))
                }
                None => notice(tx, "测速超时"),
            }
        }
        SystemCommand::WifiShare => share_wifi(tx),
    }
}

/// 生成分享二维码：优先当前 Wi-Fi，其次最近使用的已保存 Wi-Fi
fn share_wifi(tx: &Sender<Update>) {
    let (ssid, psk) = match active_wifi() {
        Some(ssid) => (
            ssid,
            active_connection_name()
                .and_then(wifi_psk)
                .unwrap_or_default(),
        ),
        None => match saved_wifi() {
            Some(pair) => pair,
            None => {
                notice(tx, "当前没有 Wi-Fi 连接，无法分享");
                return;
            }
        },
    };

    let text = if psk.is_empty() {
        format!("WIFI:T:nopass;S:{};;", escape_wifi(&ssid))
    } else {
        format!(
            "WIFI:T:WPA;S:{};P:{};;",
            escape_wifi(&ssid),
            escape_wifi(&psk)
        )
    };

    let path = qr_path();
    if !run_ok(
        "qrencode",
        &["-o", &path, "-t", "png", "-s", "6", "-m", "2", &text],
    ) {
        notice(tx, "生成二维码失败（qrencode 不可用）");
        return;
    }
    let _ = tx.send(Update::Qr { text, path });
}

/// 当前活动的 Wi-Fi SSID
fn active_wifi() -> Option<String> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "ACTIVE,SSID", "device", "wifi", "list"],
    )?;
    text.lines().find_map(|line| {
        let fields = split_escaped(line);
        if fields.len() >= 2 && fields[0] == "yes" {
            Some(fields[1].clone())
        } else {
            None
        }
    })
}

/// 已保存 Wi-Fi 的口令；开放网络为空
fn wifi_psk(name: String) -> Option<String> {
    run_stdout(
        "nmcli",
        &[
            "-s",
            "-g",
            "802-11-wireless-security.psk",
            "connection",
            "show",
            &name,
        ],
    )
    .map(|text| text.trim().to_string())
}

/// 最近使用过的已保存 Wi-Fi：(SSID, 口令)
fn saved_wifi() -> Option<(String, String)> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "NAME,TYPE,TIMESTAMP", "connection", "show"],
    )?;
    let mut best: Option<(i64, String)> = None;
    for line in text.lines() {
        let fields = split_escaped(line);
        if fields.len() < 3 || fields[1] != "802-11-wireless" {
            continue;
        }
        let timestamp = fields[2].parse::<i64>().unwrap_or(0);
        if best.as_ref().is_none_or(|(best, _)| timestamp > *best) {
            best = Some((timestamp, fields[0].clone()));
        }
    }
    let (_, name) = best?;
    let ssid = run_stdout(
        "nmcli",
        &[
            "-s",
            "-g",
            "802-11-wireless.ssid",
            "connection",
            "show",
            &name,
        ],
    )
    .map(|text| text.trim().to_string())
    .filter(|text| !text.is_empty())
    .unwrap_or_else(|| name.clone());
    let psk = wifi_psk(name).unwrap_or_default();
    Some((ssid, psk))
}

/// 当前活动的 Wi-Fi 连接名
fn active_connection_name() -> Option<String> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "NAME,TYPE", "connection", "show", "--active"],
    )?;
    text.lines().find_map(|line| {
        let fields = split_escaped(line);
        if fields.len() >= 2 && fields[1] == "802-11-wireless" {
            Some(fields[0].clone())
        } else {
            None
        }
    })
}

/// WIFI 二维码规范：转义 `\ ; , : "`
fn escape_wifi(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn qr_path() -> String {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let dir = std::path::Path::new(&dir).join("aos");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("wifi-qr.png").to_string_lossy().into_owned()
}

/// 测速地址，可用 `AOS_SPEEDTEST_URL` 覆盖
fn speedtest_url() -> String {
    // 2 MB 足够估算下行；慢速链路上也不会在 20 秒内传不完
    std::env::var("AOS_SPEEDTEST_URL")
        .unwrap_or_else(|_| "https://speed.cloudflare.com/__down?bytes=2000000".to_string())
}

fn set_volume(target: &str, percent: u32, tx: &Sender<Update>, label: &str) {
    let value = format!("{}%", percent.min(100));
    if run_ok("wpctl", &["set-volume", target, &value]) {
        notice(tx, &format!("{label} {percent}%"));
    } else {
        notice(tx, &format!("{label}设置失败"));
    }
}

fn notice(tx: &Sender<Update>, message: &str) {
    let _ = tx.send(Update::Notice(message.to_string()));
}

/// 读取一次完整状态
fn read_snapshot() -> SystemSnapshot {
    let mut snapshot = SystemSnapshot::default();

    if let Some(text) = run_stdout("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        if let Some((volume, muted)) = parse_volume(&text) {
            snapshot.audio_available = true;
            snapshot.volume = volume;
            snapshot.muted = muted;
        }
    }
    snapshot.mic_muted = run_stdout("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
        .and_then(|text| parse_volume(&text).map(|(_, muted)| muted))
        .unwrap_or(false);

    if let Some(text) = run_stdout(
        "nmcli",
        &[
            "-t",
            "-f",
            "DEVICE,TYPE,STATE,CONNECTION",
            "device",
            "status",
        ],
    ) {
        snapshot.network_available = true;
        for line in text.lines() {
            let fields = split_escaped(line);
            if fields.len() < 4 {
                continue;
            }
            if fields[1] == "wifi" && fields[2] == "connected" {
                snapshot.ssid = fields[3].clone();
            }
            if fields[1] == "ethernet" && fields[2] == "connected" {
                snapshot.ethernet = true;
            }
        }
    }
    snapshot.wifi_enabled = run_stdout("nmcli", &["radio", "wifi"])
        .map(|text| text.trim() == "enabled")
        .unwrap_or(false);
    if !snapshot.ssid.is_empty() {
        snapshot.signal = wifi_signal().unwrap_or(0);
    }
    if let Some(text) = run_stdout("hostname", &["-I"]) {
        snapshot.ip = text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
    }
    read_network_detail(&mut snapshot);

    if let Some(text) = run_stdout("bluetoothctl", &["show"]) {
        if text.contains("Controller") {
            snapshot.bluetooth_available = true;
            snapshot.bluetooth_powered = text.lines().any(|line| line.trim() == "Powered: yes");
            snapshot.bluetooth_adapter = text
                .lines()
                .find_map(|line| line.trim().strip_prefix("Name: "))
                .unwrap_or_default()
                .to_string();
        }
    }

    if let Some(text) = run_stdout("upower", &["-e"]) {
        if let Some(path) = text
            .lines()
            .find(|line| line.to_lowercase().contains("battery"))
        {
            if let Some(info) = run_stdout("upower", &["-i", path]) {
                snapshot.battery_present = true;
                snapshot.battery_percent = info
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("percentage:"))
                    .and_then(|value| value.trim().trim_end_matches('%').parse().ok())
                    .unwrap_or(0);
                let state = info
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("state:"))
                    .map(|value| value.trim().to_string())
                    .unwrap_or_default();
                snapshot.battery_charging = matches!(state.as_str(), "charging" | "fully-charged");
            }
        }
    }

    if let Some(text) = run_stdout("brightnessctl", &["-m"]) {
        for line in text.lines() {
            let fields: Vec<&str> = line.split(',').collect();
            if fields.len() >= 4 && fields[1] == "backlight" {
                snapshot.brightness_available = true;
                snapshot.brightness = fields[3].trim_end_matches('%').parse().unwrap_or(0);
            }
        }
    }

    snapshot.power_profile = run_stdout("powerprofilesctl", &["get"])
        .map(|text| text.trim().to_string())
        .unwrap_or_default();

    snapshot
}

/// 读取安全状态；`aos-security` 不存在时返回 None（降级为不显示）
fn read_security() -> Option<SecuritySnapshot> {
    let parsed: SecurityJson = read_json("aos-security", &["status", "--json"])?;
    Some(SecuritySnapshot {
        ssh_enabled: parsed.ssh_enabled,
        firewall_running: parsed.firewall_running,
        sudo_active: parsed.sudo_active,
        sudo_until: parsed.sudo_until.unwrap_or_default(),
    })
}

/// 读取 Tailscale 状态；脚本不存在时返回 None（降级为不显示）
fn read_tailscale() -> Option<TailscaleSnapshot> {
    let parsed: TailscaleJson = read_json("aos-tailscale", &["status", "--json"])?;
    Some(TailscaleSnapshot {
        installed: parsed.installed,
        running: parsed.running,
        logged_in: parsed.logged_in,
        ip: parsed.ip,
        hostname: parsed.hostname,
        peers: parsed.peers,
        exit_node: parsed.exit_node,
    })
}

/// 读取更新检查缓存（`aos-update status` 不访问网络）
fn read_update() -> Option<UpdateInfo> {
    let parsed: UpdateJson = read_json("aos-update", &["status", "--json"])?;
    Some(UpdateInfo {
        available: parsed.available,
        version: parsed.version,
        channel: parsed.channel,
    })
}

/// 执行命令并把 stdout 解析成 JSON
fn read_json<T: serde::de::DeserializeOwned>(program: &str, args: &[&str]) -> Option<T> {
    match run_timeout(program, args, QUERY_TIMEOUT) {
        Some((true, stdout, _)) => serde_json::from_str(&stdout).ok(),
        _ => None,
    }
}

/// 解析 `wpctl get-volume` 输出
fn parse_volume(text: &str) -> Option<(u32, bool)> {
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("Volume:"))?;
    let value: f32 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some((
        ((value * 100.0).round() as u32).min(100),
        line.contains("[MUTED]"),
    ))
}

/// 按 nmcli terse 模式反转义：`\:` 与 `\\`
fn split_escaped(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    fields.push(current);
    fields
}

/// 当前 Wi-Fi 信号
fn wifi_signal() -> Option<u32> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "ACTIVE,SIGNAL", "device", "wifi", "list"],
    )?;
    text.lines().find_map(|line| {
        let fields = split_escaped(line);
        if fields.len() >= 2 && fields[0] == "yes" {
            fields[1].parse().ok()
        } else {
            None
        }
    })
}

/// 可连接的 Wi-Fi 列表
fn read_wifi_list() -> Vec<WifiNetwork> {
    let Some(text) = run_stdout(
        "nmcli",
        &[
            "-t",
            "-f",
            "SSID,SIGNAL,SECURITY,ACTIVE",
            "device",
            "wifi",
            "list",
        ],
    ) else {
        return Vec::new();
    };

    let mut items: Vec<WifiNetwork> = Vec::new();
    for line in text.lines() {
        let fields = split_escaped(line);
        if fields.len() < 4 {
            continue;
        }
        let ssid = fields[0].clone();
        if ssid.is_empty() {
            continue;
        }
        let secure = !fields[2].is_empty() && fields[2] != "--";
        let network = WifiNetwork {
            ssid: ssid.clone(),
            signal: fields[1].parse().unwrap_or(0),
            secure,
            active: fields[3] == "yes",
        };
        match items.iter_mut().find(|item| item.ssid == ssid) {
            Some(existing) => {
                if network.signal > existing.signal {
                    *existing = network;
                }
            }
            None => items.push(network),
        }
    }
    items.sort_by(|left, right| {
        right
            .active
            .cmp(&left.active)
            .then(right.signal.cmp(&left.signal))
    });
    items
}

/// 当前 Wi-Fi 设备名
fn wifi_device() -> Option<String> {
    let text = run_stdout("nmcli", &["-t", "-f", "DEVICE,TYPE", "device", "status"])?;
    text.lines().find_map(|line| {
        let fields = split_escaped(line);
        if fields.len() >= 2 && fields[1] == "wifi" {
            Some(fields[0].clone())
        } else {
            None
        }
    })
}

/// 已知 / 已配对 / 已连接的蓝牙设备
fn read_bluetooth_devices() -> Vec<BluetoothDevice> {
    let Some(text) = run_stdout("bluetoothctl", &["devices"]) else {
        return Vec::new();
    };
    let connected = run_stdout("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
    let paired = run_stdout("bluetoothctl", &["devices", "Paired"]).unwrap_or_default();

    let mut items = Vec::new();
    for line in text.lines() {
        let mut parts = line.trim().splitn(3, ' ');
        if parts.next() != Some("Device") {
            continue;
        }
        let Some(address) = parts.next() else {
            continue;
        };
        let name = parts.next().unwrap_or(address);
        items.push(BluetoothDevice {
            address: address.to_string(),
            name: name.to_string(),
            paired: paired.contains(address),
            connected: connected.contains(address),
        });
    }
    items
}

/// 读取 DNS / 网关 / 频段 / 门户状态
fn read_network_detail(snapshot: &mut SystemSnapshot) {
    if let Some(text) = run_stdout("nmcli", &["networking", "connectivity"]) {
        let state = text.trim();
        snapshot.portal = matches!(state, "portal" | "limited");
    }

    let Some(device) = active_network_device() else {
        return;
    };
    let Some(text) = run_stdout(
        "nmcli",
        &["-t", "-f", "IP4.DNS,IP4.GATEWAY", "device", "show", &device],
    ) else {
        return;
    };
    let mut dns = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.starts_with("IP4.DNS") {
            if !value.is_empty() {
                dns.push(value.to_string());
            }
        } else if key == "IP4.GATEWAY" {
            snapshot.gateway = value.to_string();
        }
    }
    snapshot.dns = dns.join(",");
    snapshot.band = wifi_band().unwrap_or_default();
}

/// 已连接的网络设备，Wi-Fi 优先
fn active_network_device() -> Option<String> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "DEVICE,TYPE,STATE", "device", "status"],
    )?;
    let mut ethernet = None;
    for line in text.lines() {
        let fields = split_escaped(line);
        if fields.len() < 3 || fields[2] != "connected" {
            continue;
        }
        match fields[1].as_str() {
            "wifi" => return Some(fields[0].clone()),
            "ethernet" => ethernet = Some(fields[0].clone()),
            _ => {}
        }
    }
    ethernet
}

/// 活动 Wi-Fi 的频段与信道
fn wifi_band() -> Option<String> {
    let text = run_stdout(
        "nmcli",
        &["-t", "-f", "IN-USE,FREQ,CHAN", "device", "wifi", "list"],
    )?;
    for line in text.lines() {
        let fields = split_escaped(line);
        if fields.len() < 3 || (fields[0] != "*" && fields[0] != "yes") {
            continue;
        }
        let Ok(freq) = fields[1].trim_end_matches(" MHz").parse::<u32>() else {
            continue;
        };
        let band = if freq < 3000 {
            "2.4 GHz"
        } else if freq < 5925 {
            "5 GHz"
        } else {
            "6 GHz"
        };
        let channel = fields[2].trim();
        return Some(if channel.is_empty() || channel == "--" {
            band.to_string()
        } else {
            format!("{band} · ch {channel}")
        });
    }
    None
}

/// 执行命令并返回 stdout（仅成功时）
fn run_stdout(program: &str, args: &[&str]) -> Option<String> {
    match run_timeout(program, args, CMD_TIMEOUT) {
        Some((true, stdout, _)) => Some(stdout),
        _ => None,
    }
}

/// 执行命令，只关心是否成功
fn run_ok(program: &str, args: &[&str]) -> bool {
    matches!(run_timeout(program, args, CMD_TIMEOUT), Some((true, _, _)))
}

/// 带超时执行命令，返回 (是否成功, stdout, stderr)
fn run_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<(bool, String, String)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    Some((status.success(), stdout, stderr))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("未知错误").trim().to_string()
}

/// 主循环调用：非阻塞排空后台更新
pub fn poll(state: &mut AosState) {
    while let Ok(update) = state.system.rx.try_recv() {
        match update {
            Update::Snapshot(snapshot) => {
                let previous = std::mem::replace(&mut state.system.snapshot, snapshot);
                broadcast_diff(state, &previous);
            }
            Update::WifiList(items) => state.ipc.broadcast(&Event::WifiList { items }),
            Update::BluetoothDevices(items) => {
                state.ipc.broadcast(&Event::BluetoothDevices { items })
            }
            Update::Notice(message) => {
                tracing::info!(message, "系统操作结果");
                state.ipc.broadcast(&Event::SystemNotice { message });
            }
            Update::UpdateInfo(info) => {
                if state.system.update != info {
                    state.system.update = info;
                    broadcast_update(state);
                }
            }
            Update::Security(security) => {
                if state.system.security != security {
                    state.system.security = security;
                    broadcast_security(state);
                }
            }
            Update::Tailscale(tailscale) => {
                if state.system.tailscale != tailscale {
                    state.system.tailscale = tailscale.clone();
                    broadcast_tailscale(state, &tailscale);
                }
            }
            Update::Speed {
                down_kbps,
                latency_ms,
            } => {
                state.ipc.broadcast(&Event::SpeedResult {
                    down_kbps,
                    latency_ms,
                });
            }
            Update::Qr { text, path } => state.ipc.broadcast(&Event::WifiQr { text, path }),
        }
    }
}

/// 只广播变化的子系统
fn broadcast_diff(state: &mut AosState, previous: &SystemSnapshot) {
    let current = state.system.snapshot.clone();
    if current.audio_available != previous.audio_available
        || current.volume != previous.volume
        || current.muted != previous.muted
        || current.mic_muted != previous.mic_muted
    {
        broadcast_audio(state, &current);
    }
    if current.network_available != previous.network_available
        || current.wifi_enabled != previous.wifi_enabled
        || current.ethernet != previous.ethernet
        || current.ssid != previous.ssid
        || current.signal != previous.signal
        || current.ip != previous.ip
    {
        broadcast_network(state, &current);
    }
    if current.dns != previous.dns
        || current.gateway != previous.gateway
        || current.band != previous.band
        || current.portal != previous.portal
    {
        broadcast_network_detail(state, &current);
    }
    if current.bluetooth_available != previous.bluetooth_available
        || current.bluetooth_powered != previous.bluetooth_powered
        || current.bluetooth_adapter != previous.bluetooth_adapter
    {
        broadcast_bluetooth(state, &current);
    }
    if current.battery_present != previous.battery_present
        || current.battery_percent != previous.battery_percent
        || current.battery_charging != previous.battery_charging
    {
        broadcast_battery(state, &current);
    }
    if current.brightness_available != previous.brightness_available
        || current.brightness != previous.brightness
    {
        broadcast_brightness(state, &current);
    }
}

fn broadcast_audio(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::AudioChanged {
        available: snapshot.audio_available,
        volume: snapshot.volume,
        muted: snapshot.muted,
        mic_muted: snapshot.mic_muted,
    });
}

fn broadcast_network(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::NetworkChanged {
        available: snapshot.network_available,
        wifi_enabled: snapshot.wifi_enabled,
        ethernet: snapshot.ethernet,
        ssid: snapshot.ssid.clone(),
        signal: snapshot.signal,
        ip: snapshot.ip.clone(),
    });
}

fn broadcast_network_detail(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::NetworkDetail {
        dns: snapshot.dns.clone(),
        gateway: snapshot.gateway.clone(),
        band: snapshot.band.clone(),
        portal: snapshot.portal,
    });
}

fn broadcast_bluetooth(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::BluetoothChanged {
        available: snapshot.bluetooth_available,
        powered: snapshot.bluetooth_powered,
        adapter: snapshot.bluetooth_adapter.clone(),
    });
}

fn broadcast_battery(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::BatteryChanged {
        present: snapshot.battery_present,
        percent: snapshot.battery_percent,
        charging: snapshot.battery_charging,
    });
}

fn broadcast_brightness(state: &mut AosState, snapshot: &SystemSnapshot) {
    state.ipc.broadcast(&Event::BrightnessChanged {
        available: snapshot.brightness_available,
        percent: snapshot.brightness,
    });
}

fn broadcast_update(state: &mut AosState) {
    let info = state.system.update.clone();
    state.ipc.broadcast(&Event::UpdateStatus {
        available: info.available,
        version: info.version,
        channel: info.channel,
    });
}

fn broadcast_security(state: &mut AosState) {
    let security = state.system.security.clone();
    state.ipc.broadcast(&Event::SecurityChanged {
        ssh_enabled: security.ssh_enabled,
        firewall: security.firewall_running,
        sudo_active: security.sudo_active,
        sudo_until: security.sudo_until,
    });
}

fn broadcast_tailscale(state: &mut AosState, tailscale: &TailscaleSnapshot) {
    state.ipc.broadcast(&Event::TailscaleChanged {
        installed: tailscale.installed,
        running: tailscale.running,
        logged_in: tailscale.logged_in,
        ip: tailscale.ip.clone(),
        hostname: tailscale.hostname.clone(),
        peers: tailscale.peers,
        exit_node: tailscale.exit_node.clone(),
    });
}

/// 给新订阅者补发完整系统状态
pub fn broadcast_all(state: &mut AosState) {
    let snapshot = state.system.snapshot.clone();
    broadcast_audio(state, &snapshot);
    broadcast_network(state, &snapshot);
    broadcast_network_detail(state, &snapshot);
    broadcast_bluetooth(state, &snapshot);
    let tailscale = state.system.tailscale.clone();
    broadcast_tailscale(state, &tailscale);
    broadcast_battery(state, &snapshot);
    broadcast_brightness(state, &snapshot);
    broadcast_update(state);
    broadcast_security(state);
}

/// 处理系统控制请求；命中返回 true
pub fn handle_request(state: &mut AosState, request: &Request) -> bool {
    let command = match request {
        Request::SetVolume { percent } => SystemCommand::SetVolume(*percent),
        Request::ToggleMute => SystemCommand::ToggleMute,
        Request::ToggleMicMute => SystemCommand::ToggleMicMute,
        Request::SetBrightness { percent } => SystemCommand::SetBrightness(*percent),
        Request::WifiSetEnabled { enabled } => SystemCommand::WifiSetEnabled(*enabled),
        Request::WifiScan => SystemCommand::WifiScan,
        Request::WifiConnect { ssid, password } => SystemCommand::WifiConnect {
            ssid: ssid.clone(),
            password: password.clone(),
        },
        Request::WifiDisconnect => SystemCommand::WifiDisconnect,
        Request::SpeedTest => SystemCommand::SpeedTest,
        Request::WifiShare => SystemCommand::WifiShare,
        Request::BluetoothSetEnabled { enabled } => SystemCommand::BluetoothSetEnabled(*enabled),
        Request::BluetoothScan => SystemCommand::BluetoothScan,
        Request::BluetoothToggleDevice { address } => {
            SystemCommand::BluetoothToggleDevice(address.clone())
        }
        Request::SetPowerProfile { profile } => SystemCommand::SetPowerProfile(profile.clone()),
        Request::PowerAction { action } => {
            if action == "lock" {
                launch::spawn_lock(state);
                return true;
            }
            SystemCommand::Power(action.clone())
        }
        Request::QuerySystem => {
            broadcast_all(state);
            return true;
        }
        Request::QuerySecurity => {
            broadcast_security(state);
            return true;
        }
        Request::SetSsh { enabled } => SystemCommand::SetSsh(*enabled),
        _ => return false,
    };

    if state.system.tx.send(command).is_err() {
        tracing::warn!("系统状态线程不可用");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nmcli_fields_are_unescaped() {
        assert_eq!(
            split_escaped(r"wlan0:wifi:connected:My\:SSID"),
            vec!["wlan0", "wifi", "connected", "My:SSID"]
        );
    }

    #[test]
    fn volume_parses_muted() {
        assert_eq!(parse_volume("Volume: 0.65\n"), Some((65, false)));
        assert_eq!(parse_volume("Volume: 0.30 [MUTED]\n"), Some((30, true)));
        assert_eq!(parse_volume("Translate ID error"), None);
    }

    #[test]
    fn wifi_qr_escapes_special_chars() {
        assert_eq!(escape_wifi("aos"), "aos");
        assert_eq!(escape_wifi("a;b,c:d\"e\\f"), r#"a\;b\,c\:d\"e\\f"#);
    }
}
