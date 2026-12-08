//! AOS 知识库星图
//!
//! 桌面最底层的 Background layer：把 agentd 的知识库画成动态星图。
//! 顶栏、左轨、副驾坞与窗口都浮在星图之上；窗口按半透明合成，
//! 星图始终以缓慢的节奏流动。所有布局都是比例坐标，随屏幕自适应。

slint::include_modules!();

mod field;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};

/// 知识库轮询间隔
const RELOAD: Duration = Duration::from_secs(2);

struct StarMapApp {
    lang: Lang,
    signature: String,
    last_reload: Instant,
}

impl StarMapApp {
    fn new() -> Self {
        Self {
            lang: i18n::current(),
            signature: String::new(),
            last_reload: Instant::now() - RELOAD,
        }
    }

    /// 读取一次星图数据；内容确实变化时才推给 Slint，避免无谓重绘
    fn refresh(&mut self, ui: &StarMap, force: bool) {
        if !force && self.last_reload.elapsed() < RELOAD {
            return;
        }
        self.last_reload = Instant::now();
        let lang = i18n::current();
        let view = field::load(&state_dir(), lang);
        if !force && view.signature == self.signature && lang == self.lang {
            return;
        }
        self.lang = lang;
        self.signature = view.signature;
        ui.global::<Tr>().set_en(lang.is_en());
        ui.set_nodes(ModelRc::new(VecModel::from(view.nodes)));
        ui.set_clusters(ModelRc::new(VecModel::from(view.clusters)));
        ui.set_dust(ModelRc::new(VecModel::from(view.dust)));
        ui.set_disciplines(ModelRc::new(VecModel::from(view.disciplines)));
        ui.set_node_count(view.node_count);
        ui.set_agent_count(view.agent_count);
        ui.set_discipline_count(view.discipline_count);
        ui.set_subdomain_count(view.subdomain_count);
        ui.set_sync_time(view.sync_time.as_str().into());
        ui.set_field_label(view.field_label.as_str().into());
    }
}

impl ShellApp for StarMapApp {
    type Ui = StarMap;

    fn build_ui() -> StarMap {
        let ui = StarMap::new().expect("创建星图 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-starmap"
    }

    fn layer() -> Layer {
        Layer::Background
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        // 背景层不占布局空间
        -1
    }

    fn size() -> (u32, u32) {
        // 由合成器补全为输出尺寸
        (0, 0)
    }

    fn accept_pointer() -> bool {
        // 星图纯展示，点击穿透到窗口与各 HUD 层
        false
    }

    fn render_scale() -> Option<i32> {
        // 动态背景按 1 倍渲染，由合成器放大：像素量降到 1/4
        Some(1)
    }

    fn frame_interval() -> Option<Duration> {
        // 星图时间轴约 15fps：慢速漂移足够，软件渲染也吃得消
        Some(Duration::from_millis(66))
    }

    fn on_event(&mut self, ui: &StarMap, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Configure { .. } => self.refresh(ui, true),
            ShellEvent::Tick => self.refresh(ui, false),
            ShellEvent::Frame => {
                // 时间轴由宿主循环推进；取模避免长时间运行后精度衰减
                let next = (ui.get_t() + 0.066) % 10_000.0;
                ui.set_t(next);
            }
            ShellEvent::Quit => return ShellAction::Exit,
            _ => {}
        }
        ShellAction::Continue
    }
}

/// AOS 状态目录（`$XDG_STATE_HOME/aos`，默认 `~/.local/state/aos`）
fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        return PathBuf::from(dir).join("aos");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/state/aos")
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("AOS 知识库星图启动");
    aos_shell_kit::run(StarMapApp::new())
}
