//! AOS 系统控制中心
//!
//! 五个面板（音频 / 网络 / 蓝牙 / 显示 / 电源）只负责展示与收集输入，
//! 所有命令通过 IPC 交给合成器执行，状态也只来自合成器广播。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{BluetoothDevice, Event, IpcClient, Request, WifiNetwork};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// UI 回调发来的动作，主循环统一处理
enum Out {
    Request(Request),
    WifiPick { ssid: String, secure: bool },
    WifiCancel,
    Power(String),
    SshToggle,
    CloseQr,
    Close,
}

/// 顶部状态栏文案；跟随界面语言，暂时性提示记成语义而不是字符串
enum Status {
    Idle,
    Connecting,
    Cancelled,
    /// 危险动作的二次确认提示（动作名）
    Confirm(String),
    /// 合成器下发的原文，不翻译
    Notice(String),
}

impl Status {
    fn text(&self, lang: Lang) -> String {
        match self {
            Self::Idle => String::new(),
            Self::Connecting => {
                if lang.is_en() {
                    "Connecting…".into()
                } else {
                    "连接中…".into()
                }
            }
            Self::Cancelled => {
                if lang.is_en() {
                    "Cancelled".into()
                } else {
                    "已取消".into()
                }
            }
            Self::Confirm(action) => {
                if lang.is_en() {
                    format!("Click again to confirm: {action}")
                } else {
                    format!("再次点击确认：{action}")
                }
            }
            Self::Notice(message) => message.clone(),
        }
    }
}

struct ControlApp {
    ipc: Option<IpcClient>,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    /// 界面语言：每个事件入口与 `~/.config/aos/locale` 比对一次，支持热切换
    lang: Lang,

    audio_available: bool,
    volume: u32,
    muted: bool,
    mic_muted: bool,

    network_available: bool,
    wifi_enabled: bool,
    ethernet: bool,
    ssid: String,
    signal: u32,
    ip: String,
    dns: String,
    gateway: String,
    band: String,
    portal: bool,
    speed_text: String,
    qr_visible: bool,
    qr_image: slint::Image,
    qr_text: String,
    ts_installed: bool,
    ts_running: bool,
    ts_logged_in: bool,
    ts_ip: String,
    ts_host: String,
    ts_peers: i32,
    ts_exit_node: String,
    wifi_items: Vec<WifiNetwork>,

    bt_available: bool,
    bt_powered: bool,
    bt_adapter: String,
    bt_items: Vec<BluetoothDevice>,

    battery_present: bool,
    battery_percent: u32,
    battery_charging: bool,
    brightness_available: bool,
    brightness: u32,
    power_profile: String,

    ssh_enabled: bool,
    firewall_running: bool,
    sudo_active: bool,
    sudo_until: String,

    password_prompt: bool,
    pending_ssid: String,
    status: Status,

    /// 危险电源动作的二次确认：(动作, 截止时间)
    confirm: Option<(String, Instant)>,
    /// 列表是否有变化，避免每 500ms 重建模型
    lists_dirty: bool,
    closing: bool,
}

impl ControlApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: None,
            tx,
            rx,
            wired: false,
            lang: i18n::current(),
            audio_available: false,
            volume: 0,
            muted: false,
            mic_muted: false,
            network_available: false,
            wifi_enabled: false,
            ethernet: false,
            ssid: String::new(),
            signal: 0,
            ip: String::new(),
            dns: String::new(),
            gateway: String::new(),
            band: String::new(),
            portal: false,
            speed_text: String::new(),
            qr_visible: false,
            qr_image: slint::Image::default(),
            qr_text: String::new(),
            ts_installed: false,
            ts_running: false,
            ts_logged_in: false,
            ts_ip: String::new(),
            ts_host: String::new(),
            ts_peers: 0,
            ts_exit_node: String::new(),
            wifi_items: Vec::new(),
            bt_available: false,
            bt_powered: false,
            bt_adapter: String::new(),
            bt_items: Vec::new(),
            battery_present: false,
            battery_percent: 0,
            battery_charging: false,
            brightness_available: false,
            brightness: 0,
            power_profile: String::new(),
            ssh_enabled: false,
            firewall_running: false,
            sudo_active: false,
            sudo_until: String::new(),
            password_prompt: false,
            pending_ssid: String::new(),
            status: Status::Idle,
            confirm: None,
            lists_dirty: true,
            closing: false,
        }
    }

    fn wire(&mut self, ui: &Control) {
        if self.wired {
            return;
        }
        self.wired = true;

        let channel = self.tx.clone();
        ui.on_volume_set(move |percent| {
            let _ = channel.send(Out::Request(Request::SetVolume {
                percent: percent.clamp(0, 100) as u32,
            }));
        });

        let channel = self.tx.clone();
        ui.on_toggle_mute(move || {
            let _ = channel.send(Out::Request(Request::ToggleMute));
        });

        let channel = self.tx.clone();
        ui.on_toggle_mic(move || {
            let _ = channel.send(Out::Request(Request::ToggleMicMute));
        });

        let channel = self.tx.clone();
        ui.on_brightness_set(move |percent| {
            let _ = channel.send(Out::Request(Request::SetBrightness {
                percent: percent.clamp(0, 100) as u32,
            }));
        });

        let channel = self.tx.clone();
        ui.on_wifi_toggle(move |enabled| {
            let _ = channel.send(Out::Request(Request::WifiSetEnabled { enabled }));
        });

        let channel = self.tx.clone();
        ui.on_wifi_scan(move || {
            let _ = channel.send(Out::Request(Request::WifiScan));
        });

        let channel = self.tx.clone();
        ui.on_wifi_pick(move |ssid, secure| {
            let _ = channel.send(Out::WifiPick {
                ssid: ssid.to_string(),
                secure,
            });
        });

        let channel = self.tx.clone();
        ui.on_wifi_connect(move |ssid, password| {
            let _ = channel.send(Out::Request(Request::WifiConnect {
                ssid: ssid.to_string(),
                password: password.to_string(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_wifi_cancel(move || {
            let _ = channel.send(Out::WifiCancel);
        });

        let channel = self.tx.clone();
        ui.on_wifi_disconnect(move || {
            let _ = channel.send(Out::Request(Request::WifiDisconnect));
        });

        let channel = self.tx.clone();
        ui.on_speed_test(move || {
            let _ = channel.send(Out::Request(Request::SpeedTest));
        });

        let channel = self.tx.clone();
        ui.on_wifi_share(move || {
            let _ = channel.send(Out::Request(Request::WifiShare));
        });

        let channel = self.tx.clone();
        ui.on_open_portal(move || {
            let _ = channel.send(Out::Request(Request::OpenPortal));
        });

        let channel = self.tx.clone();
        ui.on_close_qr(move || {
            let _ = channel.send(Out::CloseQr);
        });

        let channel = self.tx.clone();
        ui.on_tailscale_connect(move || {
            let _ = channel.send(Out::Request(Request::Launch {
                command: ["foot", "aos-tailscale", "up"].map(String::from).to_vec(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_tailscale_disconnect(move || {
            let _ = channel.send(Out::Request(Request::Launch {
                command: ["foot", "sudo", "aos-tailscale", "down"]
                    .map(String::from)
                    .to_vec(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_tailscale_exit_node(move || {
            let _ = channel.send(Out::Request(Request::Launch {
                command: ["foot", "sudo", "aos-tailscale", "exit-node"]
                    .map(String::from)
                    .to_vec(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_tailscale_receive(move || {
            let _ = channel.send(Out::Request(Request::Launch {
                command: ["foot", "aos-tailscale", "taildrop"]
                    .map(String::from)
                    .to_vec(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_bt_toggle(move |enabled| {
            let _ = channel.send(Out::Request(Request::BluetoothSetEnabled { enabled }));
        });

        let channel = self.tx.clone();
        ui.on_bt_scan(move || {
            let _ = channel.send(Out::Request(Request::BluetoothScan));
        });

        let channel = self.tx.clone();
        ui.on_bt_pick(move |address| {
            let _ = channel.send(Out::Request(Request::BluetoothToggleDevice {
                address: address.to_string(),
            }));
        });

        let channel = self.tx.clone();
        ui.on_power_action(move |action| {
            let _ = channel.send(Out::Power(action.to_string()));
        });

        let channel = self.tx.clone();
        ui.on_ssh_toggle(move || {
            let _ = channel.send(Out::SshToggle);
        });

        let channel = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = channel.send(Out::Close);
        });
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-control".into(),
                });
                let _ = client.send(&Request::QuerySystem);
                let _ = client.send(&Request::QuerySecurity);
                self.ipc = Some(client);
                tracing::info!("已连接合成器 IPC");
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn send(&mut self, request: Request) {
        let Some(client) = self.ipc.as_mut() else {
            tracing::warn!("IPC 未连接，请求被丢弃");
            return;
        };
        if let Err(error) = client.send(&request) {
            tracing::warn!(%error, "发送控制请求失败");
            self.ipc = None;
        }
    }

    fn poll_ipc(&mut self, ui: &Control) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::AudioChanged {
                    available,
                    volume,
                    muted,
                    mic_muted,
                } => {
                    self.audio_available = available;
                    self.volume = volume;
                    self.muted = muted;
                    self.mic_muted = mic_muted;
                }
                Event::NetworkChanged {
                    available,
                    wifi_enabled,
                    ethernet,
                    ssid,
                    signal,
                    ip,
                } => {
                    self.network_available = available;
                    self.wifi_enabled = wifi_enabled;
                    self.ethernet = ethernet;
                    self.ssid = ssid;
                    self.signal = signal;
                    self.ip = ip;
                }
                Event::BluetoothChanged {
                    available,
                    powered,
                    adapter,
                } => {
                    self.bt_available = available;
                    self.bt_powered = powered;
                    self.bt_adapter = adapter;
                }
                Event::BatteryChanged {
                    present,
                    percent,
                    charging,
                } => {
                    self.battery_present = present;
                    self.battery_percent = percent;
                    self.battery_charging = charging;
                }
                Event::BrightnessChanged { available, percent } => {
                    self.brightness_available = available;
                    self.brightness = percent;
                }
                Event::WifiList { items } => {
                    self.wifi_items = items;
                    self.lists_dirty = true;
                }
                Event::BluetoothDevices { items } => {
                    self.bt_items = items;
                    self.lists_dirty = true;
                }
                Event::SystemNotice { message } => {
                    self.status = Status::Notice(message);
                }
                Event::SecurityChanged {
                    ssh_enabled,
                    firewall,
                    sudo_active,
                    sudo_until,
                } => {
                    self.ssh_enabled = ssh_enabled;
                    self.firewall_running = firewall;
                    self.sudo_active = sudo_active;
                    self.sudo_until = sudo_until;
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                Event::NetworkDetail {
                    dns,
                    gateway,
                    band,
                    portal,
                } => {
                    self.dns = dns;
                    self.gateway = gateway;
                    self.band = band;
                    self.portal = portal;
                }
                Event::SpeedResult {
                    down_kbps,
                    latency_ms,
                } => {
                    self.speed_text =
                        format!("{:.1} Mbps · {} ms", down_kbps as f64 / 1000.0, latency_ms);
                }
                Event::WifiQr { text, path } => {
                    self.qr_text = text;
                    match load_png(&path) {
                        Some(image) => {
                            self.qr_image = image;
                            self.qr_visible = true;
                        }
                        None => self.status = Status::Notice("二维码解码失败".into()),
                    }
                }
                Event::TailscaleChanged {
                    installed,
                    running,
                    logged_in,
                    ip,
                    hostname,
                    peers,
                    exit_node,
                } => {
                    self.ts_installed = installed;
                    self.ts_running = running;
                    self.ts_logged_in = logged_in;
                    self.ts_ip = ip;
                    self.ts_host = hostname;
                    self.ts_peers = peers as i32;
                    self.ts_exit_node = exit_node;
                }
                _ => {}
            }
        }
    }

    fn handle_actions(&mut self, ui: &Control) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::Request(request) => self.send(request),
                Out::WifiPick { ssid, secure } => {
                    if secure {
                        self.pending_ssid = ssid;
                        self.password_prompt = true;
                        ui.set_password("".into());
                    } else {
                        self.status = Status::Connecting;
                        self.send(Request::WifiConnect {
                            ssid,
                            password: String::new(),
                        });
                    }
                }
                Out::WifiCancel => {
                    self.password_prompt = false;
                    ui.set_password("".into());
                }
                Out::Power(action) => self.power(&action),
                Out::SshToggle => self.send(Request::SetSsh {
                    enabled: !self.ssh_enabled,
                }),
                Out::CloseQr => self.qr_visible = false,
                Out::Close => self.closing = true,
            }
        }

        if let Some((_, deadline)) = &self.confirm {
            if Instant::now() >= *deadline {
                self.confirm = None;
                self.status = Status::Cancelled;
            }
        }
    }

    fn power(&mut self, action: &str) {
        if let Some(profile) = action.strip_prefix("profile:") {
            self.send(Request::SetPowerProfile {
                profile: profile.to_string(),
            });
            return;
        }

        if action == "lock" {
            self.send(Request::PowerAction {
                action: "lock".into(),
            });
            self.closing = true;
            return;
        }

        let now = Instant::now();
        if let Some((pending, deadline)) = &self.confirm {
            if pending == action && now < *deadline {
                self.confirm = None;
                self.send(Request::PowerAction {
                    action: action.to_string(),
                });
                self.closing = true;
                return;
            }
        }
        self.confirm = Some((action.to_string(), now + Duration::from_secs(3)));
        self.status = Status::Confirm(action.to_string());
    }

    fn render(&mut self, ui: &Control) {
        ui.set_audio_available(self.audio_available);
        ui.set_volume(self.volume as i32);
        ui.set_muted(self.muted);
        ui.set_mic_muted(self.mic_muted);

        ui.set_network_available(self.network_available);
        ui.set_wifi_enabled(self.wifi_enabled);
        ui.set_ethernet(self.ethernet);
        ui.set_ssid(self.ssid.as_str().into());
        ui.set_signal(self.signal as i32);
        ui.set_ip(self.ip.as_str().into());
        ui.set_dns(self.dns.as_str().into());
        ui.set_gateway(self.gateway.as_str().into());
        ui.set_band(self.band.as_str().into());
        ui.set_portal(self.portal);
        ui.set_speed_text(self.speed_text.as_str().into());
        ui.set_qr_visible(self.qr_visible);
        ui.set_qr_image(self.qr_image.clone());
        ui.set_qr_text(self.qr_text.as_str().into());
        ui.set_ts_installed(self.ts_installed);
        ui.set_ts_running(self.ts_running);
        ui.set_ts_logged_in(self.ts_logged_in);
        ui.set_ts_ip(self.ts_ip.as_str().into());
        ui.set_ts_host(self.ts_host.as_str().into());
        ui.set_ts_peers(self.ts_peers);
        ui.set_ts_exit_node(self.ts_exit_node.as_str().into());

        ui.set_bt_available(self.bt_available);
        ui.set_bt_powered(self.bt_powered);
        ui.set_bt_adapter(self.bt_adapter.as_str().into());

        ui.set_battery_present(self.battery_present);
        ui.set_battery_percent(self.battery_percent as i32);
        ui.set_battery_charging(self.battery_charging);
        ui.set_brightness_available(self.brightness_available);
        ui.set_brightness(self.brightness as i32);
        ui.set_power_profile(self.power_profile.as_str().into());

        ui.set_ssh_enabled(self.ssh_enabled);
        ui.set_firewall_running(self.firewall_running);
        ui.set_sudo_active(self.sudo_active);
        ui.set_sudo_until(self.sudo_until.as_str().into());

        ui.set_password_prompt(self.password_prompt);
        ui.set_pending_ssid(self.pending_ssid.as_str().into());
        ui.set_status(self.status.text(self.lang).into());

        if self.lists_dirty {
            self.lists_dirty = false;
            let lang = self.lang;
            let wifi_rows: Vec<WifiRow> = self
                .wifi_items
                .iter()
                .map(|network| WifiRow {
                    ssid: network.ssid.as_str().into(),
                    meta: format!(
                        "{}{}{}",
                        network.signal,
                        if network.active {
                            if lang.is_en() {
                                "% ACTIVE"
                            } else {
                                "% 使用中"
                            }
                        } else {
                            "%"
                        },
                        if network.secure { " [*]" } else { "" }
                    )
                    .into(),
                    active: network.active,
                    secure: network.secure,
                })
                .collect();
            ui.set_wifi_items(ModelRc::new(VecModel::from(wifi_rows)));

            let bt_rows: Vec<BtRow> = self
                .bt_items
                .iter()
                .map(|device| BtRow {
                    address: device.address.as_str().into(),
                    label: device.name.as_str().into(),
                    meta: format!(
                        "{} {}",
                        device.address,
                        if device.connected {
                            if lang.is_en() {
                                "CONNECTED"
                            } else {
                                "已连接"
                            }
                        } else if device.paired {
                            if lang.is_en() {
                                "PAIRED"
                            } else {
                                "已配对"
                            }
                        } else if lang.is_en() {
                            "UNPAIRED"
                        } else {
                            "未配对"
                        }
                    )
                    .into(),
                    connected: device.connected,
                })
                .collect();
            ui.set_bt_items(ModelRc::new(VecModel::from(bt_rows)));
        }
    }

    /// 语言热切换：`~/.config/aos/locale` 变化后立即刷新界面
    fn sync_lang(&mut self, ui: &Control) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
        // 列表里的状态词（使用中 / 已连接 / 已配对）随语言重建
        self.lists_dirty = true;
        self.render(ui);
    }

    fn pump(&mut self, ui: &Control) -> ShellAction {
        self.ensure_ipc();
        self.poll_ipc(ui);
        self.handle_actions(ui);
        self.render(ui);
        if self.closing {
            ShellAction::Exit
        } else {
            ShellAction::Continue
        }
    }

    fn on_key(&mut self, ui: &Control, keysym: Keysym, text: Option<String>) -> ShellAction {
        if keysym == Keysym::Escape {
            if self.qr_visible {
                self.qr_visible = false;
                return ShellAction::Continue;
            }
            if self.password_prompt {
                self.password_prompt = false;
                ui.set_password("".into());
                self.status = Status::Idle;
                return ShellAction::Continue;
            }
            return ShellAction::Exit;
        }

        // 密码弹层打开时键盘归它所有：Shell 只把按键交给 on_key，
        // Slint 的 TextInput 收不到事件，必须在这里手动回写 password 属性，
        // 否则输入框敲什么都进不去。
        if self.password_prompt {
            match keysym {
                Keysym::Return | Keysym::KP_Enter => {
                    let password = ui.get_password().to_string();
                    if !password.is_empty() {
                        self.password_prompt = false;
                        ui.invoke_wifi_connect(self.pending_ssid.clone().into(), password.into());
                    }
                }
                Keysym::BackSpace => {
                    let mut password = ui.get_password().to_string();
                    if password.pop().is_some() {
                        ui.set_password(password.into());
                    }
                }
                _ => {
                    if let Some(text) = text {
                        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                        if !text.is_empty() {
                            let mut password = ui.get_password().to_string();
                            password.push_str(&text);
                            ui.set_password(password.into());
                        }
                    }
                }
            }
            return ShellAction::Continue;
        }

        ShellAction::Continue
    }
}

/// 解码二维码 PNG 并转成 Slint 图像
fn load_png(path: &str) -> Option<Image> {
    let rgba = image::open(path).ok()?.to_rgba8();
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Some(Image::from_rgba8(buffer))
}

impl ShellApp for ControlApp {
    type Ui = Control;

    fn build_ui() -> Control {
        let ui = Control::new().expect("创建控制中心 UI 失败");
        // UI 创建后立即套用界面语言
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-control"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        (0, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::Exclusive
    }

    fn on_event(&mut self, ui: &Control, event: ShellEvent) -> ShellAction {
        // 事件入口统一比对语言文件，支持运行中热切换
        self.sync_lang(ui);
        match event {
            ShellEvent::Key { keysym, text, .. } => {
                self.wire(ui);
                let action = self.on_key(ui, keysym, text);
                if action == ShellAction::Exit {
                    return action;
                }
                self.pump(ui)
            }
            ShellEvent::Tick => {
                self.wire(ui);
                self.pump(ui)
            }
            ShellEvent::Configure { .. } => {
                self.wire(ui);
                self.render(ui);
                ShellAction::Continue
            }
            _ => ShellAction::Continue,
        }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("AOS 控制中心启动");
    let mut app = ControlApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
