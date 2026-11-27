//! AOS 顶栏
//!
//! layer `top`，独占 40px，显示工作区、焦点窗口标题与时钟。
//! 所有状态来自合成器 IPC，顶栏自身不持有权威状态。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::theme::BAR_HEIGHT;
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

const CLOCK_LABEL: &str = "%H:%M";

/// 最近一次网络状态，语言切换时用来重算顶栏文案
#[derive(Default)]
struct NetworkState {
    available: bool,
    wifi_enabled: bool,
    ethernet: bool,
    ssid: String,
    signal: i32,
}

struct BarApp {
    ipc: Option<IpcClient>,
    last_minute: u64,
    /// Slint 回调发来的请求，主循环统一转给合成器
    tx: Sender<Request>,
    rx: Receiver<Request>,
    wired: bool,
    lang: Lang,
    network: NetworkState,
    update_version: String,
    /// 副驾状态：idle / observe / busy / waiting / paused / manual / error
    copilot_mode: String,
}

impl BarApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: None,
            last_minute: u64::MAX,
            tx,
            rx,
            wired: false,
            lang: i18n::current(),
            network: NetworkState::default(),
            update_version: String::new(),
            copilot_mode: "idle".to_string(),
        }
    }

    /// 语言文件变化时立即切换 Slint 侧文案，并重算 Rust 侧生成的文字
    fn sync_lang(&mut self, ui: &Bar) {
        let current = i18n::current();
        if current == self.lang {
            return;
        }
        self.lang = current;
        ui.global::<Tr>().set_en(current.is_en());
        self.apply_network_label(ui);
        self.apply_update_label(ui);
        self.apply_copilot_label(ui);
    }

    /// 副驾状态点文案，随语言热切换
    fn copilot_label(&self) -> String {
        let en = self.lang.is_en();
        let label = match self.copilot_mode.as_str() {
            "observe" => {
                if en {
                    "OBSERVE"
                } else {
                    "观察"
                }
            }
            "busy" => {
                if en {
                    "RUNNING"
                } else {
                    "执行"
                }
            }
            "waiting" => {
                if en {
                    "WAITING"
                } else {
                    "待授权"
                }
            }
            "paused" => {
                if en {
                    "PAUSED"
                } else {
                    "暂停"
                }
            }
            "manual" => {
                if en {
                    "MANUAL"
                } else {
                    "你接管"
                }
            }
            "error" => {
                if en {
                    "ERROR"
                } else {
                    "错误"
                }
            }
            _ => {
                if en {
                    "IDLE"
                } else {
                    "空闲"
                }
            }
        };
        label.to_string()
    }

    fn apply_copilot_label(&self, ui: &Bar) {
        ui.set_copilot_label(self.copilot_label().as_str().into());
    }

    fn network_label(&self) -> String {
        let net = &self.network;
        let en = self.lang.is_en();
        if !net.available {
            "--".to_string()
        } else if !net.ssid.is_empty() {
            format!("WIFI {}", net.signal)
        } else if net.ethernet {
            if en {
                "ETH".to_string()
            } else {
                "有线".to_string()
            }
        } else if net.wifi_enabled {
            if en {
                "NET --".to_string()
            } else {
                "网络 --".to_string()
            }
        } else if en {
            "NET OFF".to_string()
        } else {
            "网络关".to_string()
        }
    }

    fn apply_network_label(&self, ui: &Bar) {
        ui.set_network_label(self.network_label().as_str().into());
    }

    fn apply_update_label(&self, ui: &Bar) {
        let en = self.lang.is_en();
        let label = if self.update_version.is_empty() {
            if en {
                "UPD".to_string()
            } else {
                "更新".to_string()
            }
        } else if en {
            format!("UPD {}", self.update_version)
        } else {
            format!("更新 {}", self.update_version)
        };
        ui.set_update_label(label.as_str().into());
    }

    /// 绑定 Slint 回调；回调只往 channel 里塞请求
    fn wire(&mut self, ui: &Bar) {
        if self.wired {
            return;
        }
        self.wired = true;
        let switch_tx = self.tx.clone();
        ui.on_switch_workspace(move |index| {
            tracing::debug!(index, "顶栏点击工作区");
            let _ = switch_tx.send(Request::SwitchWorkspace {
                index: index.max(0) as usize,
            });
        });
        let dnd_tx = self.tx.clone();
        ui.on_toggle_dnd(move || {
            tracing::debug!("顶栏点击 DND");
            let _ = dnd_tx.send(Request::ToggleDnd);
        });
        let control_tx = self.tx.clone();
        ui.on_open_control(move || {
            tracing::debug!("顶栏打开控制中心");
            let _ = control_tx.send(Request::ToggleControlCenter);
        });
        let agent_tx = self.tx.clone();
        ui.on_open_agent(move || {
            tracing::debug!("顶栏打开副驾侧坞");
            let _ = agent_tx.send(Request::ToggleAgentPanel);
        });
    }

    fn flush_actions(&mut self) {
        while let Ok(request) = self.rx.try_recv() {
            if let Some(client) = self.ipc.as_mut() {
                if let Err(error) = client.send(&request) {
                    tracing::warn!(%error, "发送顶栏请求失败");
                    self.ipc = None;
                    break;
                }
            }
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-shell-bar".into(),
                });
                tracing::info!("已连接合成器 IPC");
                self.ipc = Some(client);
            }
            Err(e) => tracing::debug!(error = %e, "等待合成器 IPC"),
        }
    }

    fn poll_ipc(&mut self, ui: &Bar) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::WorkspaceChanged { index, .. } => {
                    ui.set_workspace(index as i32);
                }
                Event::SurfaceFocused { id, title, app_id } => {
                    let label = if id == 0 {
                        String::new()
                    } else if title.is_empty() {
                        app_id
                    } else {
                        title
                    };
                    ui.set_window_title(label.as_str().into());
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                Event::DndChanged { enabled } => {
                    ui.set_dnd(enabled);
                }
                Event::AudioChanged {
                    available,
                    volume,
                    muted,
                    ..
                } => {
                    ui.set_audio_available(available);
                    ui.set_volume(volume as i32);
                    ui.set_muted(muted);
                }
                Event::NetworkChanged {
                    available,
                    wifi_enabled,
                    ethernet,
                    ssid,
                    signal,
                    ..
                } => {
                    self.network = NetworkState {
                        available,
                        wifi_enabled,
                        ethernet,
                        ssid,
                        signal: signal as i32,
                    };
                    ui.set_network_available(available);
                    self.apply_network_label(ui);
                }
                Event::BluetoothChanged {
                    available, powered, ..
                } => {
                    ui.set_bt_available(available);
                    ui.set_bt_powered(powered);
                }
                Event::BatteryChanged {
                    present,
                    percent,
                    charging,
                } => {
                    ui.set_battery_present(present);
                    ui.set_battery_percent(percent as i32);
                    ui.set_battery_charging(charging);
                }
                Event::CopilotState { mode, .. } => {
                    self.copilot_mode = mode;
                    ui.set_copilot_mode(self.copilot_mode.as_str().into());
                    self.apply_copilot_label(ui);
                }
                Event::UpdateStatus {
                    available, version, ..
                } => {
                    ui.set_update_available(available);
                    self.update_version = version;
                    self.apply_update_label(ui);
                }
                Event::TailscaleChanged { logged_in, .. } => {
                    ui.set_tailscale_active(logged_in);
                }
                _ => {}
            }
        }
    }

    fn update_clock(&mut self, ui: &Bar) {
        let now = chrono::Local::now();
        let minute = (now.timestamp() / 60) as u64;
        if minute == self.last_minute {
            return;
        }
        self.last_minute = minute;
        ui.set_clock(now.format(CLOCK_LABEL).to_string().as_str().into());
    }
}

impl ShellApp for BarApp {
    type Ui = Bar;

    fn build_ui() -> Bar {
        let ui = Bar::new().expect("创建顶栏 UI 失败");
        // UI 建好后立即按当前语言置位，首帧就是正确语言
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-bar"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        BAR_HEIGHT
    }

    fn size() -> (u32, u32) {
        (0, BAR_HEIGHT as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &Bar, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Tick => {
                self.sync_lang(ui);
                self.wire(ui);
                if self.ipc.is_none() {
                    self.ensure_ipc();
                    self.update_clock(ui);
                    return ShellAction::Continue;
                }
                self.poll_ipc(ui);
                self.flush_actions();
                self.update_clock(ui);
            }
            ShellEvent::Configure { width, .. } => {
                self.wire(ui);
                tracing::debug!(width, "顶栏尺寸更新");
            }
            ShellEvent::Ipc(event) => {
                // 目前事件通过 poll_ipc 拉取，这里只记录
                tracing::debug!(?event, "IPC 事件");
            }
            _ => {}
        }
        ShellAction::Continue
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("AOS 顶栏启动");
    aos_shell_kit::run(BarApp::new())
}
