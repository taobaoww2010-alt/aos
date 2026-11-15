//! AOS 顶栏
//!
//! layer `top`，独占 40px，显示工作区、焦点窗口标题与时钟。
//! 所有状态来自合成器 IPC，顶栏自身不持有权威状态。

slint::include_modules!();

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::theme::BAR_HEIGHT;
use slint::ComponentHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

const CLOCK_LABEL: &str = "%H:%M";

struct BarApp {
    ipc: Option<IpcClient>,
    last_minute: u64,
}

impl BarApp {
    fn new() -> Self {
        Self {
            ipc: None,
            last_minute: u64::MAX,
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
                if self.ipc.is_none() {
                    self.ensure_ipc();
                    self.update_clock(ui);
                    return ShellAction::Continue;
                }
                self.poll_ipc(ui);
                self.update_clock(ui);
            }
            ShellEvent::Configure { width, .. } => {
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
