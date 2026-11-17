//! AOS 顶栏
//!
//! layer `top`，独占 40px，显示工作区、焦点窗口标题与时钟。
//! 所有状态来自合成器 IPC，顶栏自身不持有权威状态。

slint::include_modules!();

use std::sync::mpsc::{self, Receiver, Sender};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::theme::BAR_HEIGHT;
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

const CLOCK_LABEL: &str = "%H:%M";

struct BarApp {
    ipc: Option<IpcClient>,
    last_minute: u64,
    /// Slint 回调发来的请求，主循环统一转给合成器
    tx: Sender<Request>,
    rx: Receiver<Request>,
    wired: bool,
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
        }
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
                Event::ThemeChanged { dark } => {
                    ui.global::<Theme>().set_dark(dark);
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
                    let label = if !available {
                        "--".to_string()
                    } else if !ssid.is_empty() {
                        format!("WIFI {signal}")
                    } else if ethernet {
                        "ETH".to_string()
                    } else if wifi_enabled {
                        "NET --".to_string()
                    } else {
                        "NET OFF".to_string()
                    };
                    ui.set_network_available(available);
                    ui.set_network_label(label.as_str().into());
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
                Event::AgentStatus { state, .. } => {
                    let running = !matches!(state.as_str(), "" | "idle" | "done" | "stopped");
                    ui.set_agent_running(running);
                }
                Event::UpdateStatus {
                    available, version, ..
                } => {
                    ui.set_update_available(available);
                    let label = if version.is_empty() {
                        "UPD".to_string()
                    } else {
                        format!("UPD {version}")
                    };
                    ui.set_update_label(label.as_str().into());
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
        Bar::new().expect("创建顶栏 UI 失败")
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
