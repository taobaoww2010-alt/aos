//! AOS HUD：左侧观测栏、按需唤起的文件抽屉、全宽底栏
//!
//! 用法：`aos-hud --region left|bottom|status`。左栏与底栏是常驻 layer surface；
//! 文件抽屉由合成器在 Super+Shift+F 时拉起，浮在舞台之上。宽度全部按
//! 屏幕比例计算（21vw / 34vh），不写死像素。

slint::include_modules!();

mod agents;
mod files;
mod gpu;
mod network;
mod player;
mod shelf;
mod sysinfo;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::theme::{
    capsule_height, copilot_width, files_height, float_gap, observer_width, shelf_bottom,
    shelf_height, BAR_HEIGHT, HUD_STATUS_HEIGHT, OBSERVER_STRIP_WIDTH, STAGE_TABS_HEIGHT,
};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 监控数据刷新间隔
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
/// 智能体现场快照刷新间隔
const FIELD_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Left,
    Bottom,
    Status,
    Tabs,
    Shelf,
    /// AI 呈现位：右半屏展示文件 / 媒体
    Present,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let region = parse_region();
    tracing::info!(?region, "AOS HUD 启动");
    match region {
        Region::Left => aos_shell_kit::run(LeftApp::new()),
        Region::Bottom => aos_shell_kit::run(BottomApp::new()),
        Region::Status => aos_shell_kit::run(StatusApp::new()),
        Region::Tabs => aos_shell_kit::run(TabsApp::new()),
        Region::Shelf => aos_shell_kit::run(ShelfApp::new()),
        Region::Present => aos_shell_kit::run(PresentApp::new()),
    }
}

fn parse_region() -> Region {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let value = if arg == "--region" {
            index += 1;
            args.get(index).map(String::as_str)
        } else {
            arg.strip_prefix("--region=")
        };
        match value {
            Some("left") => return Region::Left,
            Some("bottom") => return Region::Bottom,
            Some("status") => return Region::Status,
            Some("tabs") => return Region::Tabs,
            Some("shelf") => return Region::Shelf,
            Some("present") => return Region::Present,
            Some(other) => tracing::warn!(%other, "未知 HUD 区域，按左栏处理"),
            None => {}
        }
        index += 1;
    }
    Region::Left
}

/// 读取 `--name value` 或 `--name=value` 形式的启动参数
fn arg_value(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = format!("--{name}");
    let prefix = format!("--{name}=");
    let mut index = 0;
    while index < args.len() {
        if args[index] == flag {
            return args.get(index + 1).cloned();
        }
        if let Some(value) = args[index].strip_prefix(&prefix) {
            return Some(value.to_string());
        }
        index += 1;
    }
    None
}

/// 简单的 IPC 连接：订阅一次，之后每轮拉取事件
struct IpcLink {
    name: &'static str,
    client: Option<IpcClient>,
}

impl IpcLink {
    fn new(name: &'static str) -> Self {
        Self { name, client: None }
    }

    fn ensure(&mut self) {
        if self.client.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: self.name.into(),
                });
                self.client = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn events(&mut self) -> Vec<Event> {
        self.client
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default()
    }

    fn send(&mut self, request: &Request) {
        self.ensure();
        if let Some(client) = self.client.as_mut() {
            if let Err(error) = client.send(request) {
                tracing::debug!(%error, "发送 HUD 请求失败");
            }
        }
    }
}

/// 侧栏：观测卡片组
struct LeftApp {
    sys: sysinfo::Sampler,
    net: network::Sampler,
    gpu: gpu::Sampler,
    /// GPU / CPU 占用历史（卡片迷你曲线）
    gpu_history: Vec<f32>,
    ipc: IpcLink,
    last_sample: Option<Instant>,
    last_clock: String,
    field_at: Option<Instant>,
    /// 现场快照的 updated_at，变化时才重绘卡片
    field_sig: String,
    /// 智能体开始工作的时刻，用于「工作中 00:42」
    active_since: Option<Instant>,
    /// 用量快照的刷新时间与签名
    usage_at: Option<Instant>,
    usage_sig: String,
    /// 悬浮态：鼠标进入左缘窄条后展开卡片
    expanded: bool,
    hover_tx: Sender<bool>,
    hover_rx: Receiver<bool>,
    /// 窄轨工具键与工作区 pips 发来的请求
    req_tx: Sender<Request>,
    req_rx: Receiver<Request>,
    wired: bool,
    lang: Lang,
}

/// 观测栏悬浮卡片的高度：顶栏与底栏之间铺满
fn observer_height() -> i32 {
    let (_, height) = aos_shell_kit::screen_size();
    (height - BAR_HEIGHT - HUD_STATUS_HEIGHT).max(320)
}

/// 舞台内容的左边距：左窄轨右侧
fn stage_left() -> i32 {
    OBSERVER_STRIP_WIDTH
}

impl LeftApp {
    fn new() -> Self {
        let (hover_tx, hover_rx) = mpsc::channel();
        let (req_tx, req_rx) = mpsc::channel();
        Self {
            sys: sysinfo::Sampler::new(),
            net: network::Sampler::new(),
            gpu: gpu::Sampler::new(),
            gpu_history: vec![0.0; 12],
            ipc: IpcLink::new("aos-hud-left"),
            last_sample: None,
            last_clock: String::new(),
            field_at: None,
            field_sig: String::new(),
            active_since: None,
            usage_at: None,
            usage_sig: String::new(),
            expanded: false,
            hover_tx,
            hover_rx,
            req_tx,
            req_rx,
            wired: false,
            lang: i18n::current(),
        }
    }

    /// 重读现场快照；语言变化时 `field_sig` 会被清空以强制重绘文案
    fn refresh_field(&mut self, ui: &HudLeft) {
        self.field_at = Some(Instant::now());
        let Some(view) = agents::load(&state_dir(), self.lang) else {
            return;
        };
        if view.signature() == self.field_sig {
            return;
        }
        self.field_sig = view.signature().to_string();
        let en = self.lang.is_en();

        ui.set_agents(ModelRc::new(VecModel::from(view.agents)));
        ui.set_ingest(view.ingest.as_str().into());
        ui.set_flow(view.flow);
        ui.set_feed_title(view.feed_title.as_str().into());
        ui.set_feed_meta(view.feed_meta.as_str().into());

        // 智能体卡片
        let waiting = view.waiting > 0;
        if view.active > 0 {
            if self.active_since.is_none() {
                self.active_since = Some(Instant::now());
            }
        } else {
            self.active_since = None;
        }
        ui.set_agent_waiting(waiting);
        ui.set_agent_state(
            if waiting {
                if en {
                    "Waiting"
                } else {
                    "等待确认"
                }
            } else if view.active > 0 {
                if en {
                    "Working"
                } else {
                    "工作中"
                }
            } else if en {
                "Idle"
            } else {
                "空闲"
            }
            .into(),
        );
        ui.set_agent_task(view.task.as_str().into());
        ui.set_agent_progress(view.progress);
        ui.set_agent_queue(
            if en {
                format!("{} tasks", view.waiting)
            } else {
                format!("{} 个任务", view.waiting)
            }
            .into(),
        );
        ui.set_agent_permission(
            if waiting {
                if en {
                    "Needs approval"
                } else {
                    "等待确认"
                }
            } else if en {
                "Granted"
            } else {
                "正常"
            }
            .into(),
        );

        // 知识库卡片
        ui.set_knowledge(format_count(view.knowledge).into());
        ui.set_knowledge_today(
            if en {
                format!("+{} today", view.today)
            } else {
                format!("今日 +{}", view.today)
            }
            .into(),
        );
        ui.set_knowledge_meta(
            if en {
                format!("{} sources", view.sources)
            } else {
                format!("来源 {}", view.sources)
            }
            .into(),
        );
    }

    /// 读 agentd 的用量快照：TOKEN 卡片
    fn refresh_usage(&mut self, ui: &HudLeft) {
        if let Some(at) = self.usage_at {
            if at.elapsed() < Duration::from_secs(5) {
                return;
            }
        }
        self.usage_at = Some(Instant::now());
        let Some(text) = std::fs::read_to_string(state_dir().join("agents").join("usage.json"))
            .ok()
        else {
            return;
        };
        let Ok(report) = serde_json::from_str::<serde_json::Value>(&text) else {
            return;
        };
        let selected = report
            .get("selected")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("none");
        let empty = Vec::new();
        let agents = report
            .get("agents")
            .and_then(serde_json::Value::as_array)
            .unwrap_or(&empty);
        let chosen = agents
            .iter()
            .find(|agent| selected != "none" && agent["id"] == selected)
            .or_else(|| agents.iter().find(|agent| agent["installed"] == true))
            .or_else(|| agents.first());

        let tokens = chosen
            .and_then(|agent| agent["tokens"].as_u64())
            .unwrap_or(0);
        let sessions = chosen
            .and_then(|agent| agent["sessions"].as_u64())
            .unwrap_or(0);
        let cost = chosen
            .and_then(|agent| agent["cost_usd"].as_f64())
            .unwrap_or(0.0);
        let signature = format!("{tokens}|{sessions}|{cost:.2}");
        if signature == self.usage_sig {
            return;
        }
        self.usage_sig = signature;

        ui.set_token_input(format!("↑ {}", format_tokens(tokens)).into());
        ui.set_token_output(format!("{sessions}").into());
        ui.set_token_cost(format!("¥{cost:.2}").into());
        ui.set_token_ratio((cost / 5.0).clamp(0.0, 1.0) as f32);
    }

    /// 语言文件变化时切换 Slint 侧文案，并重算知识流里的 Rust 侧文字
    fn sync_lang(&mut self, ui: &HudLeft) {
        let current = i18n::current();
        if current == self.lang {
            return;
        }
        self.lang = current;
        ui.global::<Tr>().set_en(current.is_en());
        self.field_sig.clear();
        self.refresh_field(ui);
    }
}

impl ShellApp for LeftApp {
    type Ui = HudLeft;

    fn build_ui() -> HudLeft {
        let ui = HudLeft::new().expect("创建左栏 UI 失败");
        // UI 建好后立即按当前语言置位，首帧就是正确语言
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-left"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::LEFT
    }

    fn exclusive_zone() -> i32 {
        // 收起态窄条占位：窗口左缘让出一条，终端文字不会被压住
        OBSERVER_STRIP_WIDTH
    }

    fn margin() -> (i32, i32, i32, i32) {
        (BAR_HEIGHT, 0, HUD_STATUS_HEIGHT, 0)
    }

    fn size() -> (u32, u32) {
        (observer_width() as u32, observer_height() as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    /// 收起时只有左缘窄条接收指针，其余透明区域点击穿透
    fn input_region(&self) -> Option<(i32, i32, i32, i32)> {
        if self.expanded {
            None
        } else {
            Some((0, 0, OBSERVER_STRIP_WIDTH, observer_height()))
        }
    }

    fn on_event(&mut self, ui: &HudLeft, event: ShellEvent) -> ShellAction {
        if !self.wired {
            self.wired = true;
            let tx = self.hover_tx.clone();
            ui.on_hover_changed(move |value| {
                let _ = tx.send(value);
            });
            let req = self.req_tx.clone();
            ui.on_pick_files(move || {
                let _ = req.send(Request::ToggleFilesDrawer);
            });
            let req = self.req_tx.clone();
            ui.on_pick_agent(move || {
                let _ = req.send(Request::ToggleAgentPanel);
            });
            let req = self.req_tx.clone();
            ui.on_pick_control(move || {
                let _ = req.send(Request::ToggleControlCenter);
            });
            let req = self.req_tx.clone();
            ui.on_switch_workspace(move |index| {
                let _ = req.send(Request::SwitchWorkspace {
                    index: index.max(0) as usize,
                });
            });
        }
        while let Ok(request) = self.req_rx.try_recv() {
            self.ipc.send(&request);
        }
        // 悬停状态由 UI 定时器上报，这里只需要处理最后一次变化
        let mut hovered = None;
        while let Ok(value) = self.hover_rx.try_recv() {
            hovered = Some(value);
        }
        if let Some(value) = hovered {
            if value != self.expanded {
                self.expanded = value;
                ui.set_expanded(value);
            }
        }

        if let ShellEvent::Tick = event {
            self.sync_lang(ui);
            self.ipc.ensure();
            for event in self.ipc.events() {
                match event {
                    Event::ThemeChanged { theme } => {
                        aos_shell_kit::apply_theme!(ui, &theme);
                    }
                    Event::WorkspaceChanged { index, count } => {
                        ui.set_workspace_index(index as i32);
                        ui.set_workspace_count(count as i32);
                    }
                    _ => {}
                }
            }

            let now = chrono::Local::now();
            let clock = now.format("%H:%M:%S").to_string();
            if clock != self.last_clock {
                self.last_clock = clock.clone();
                ui.set_clock(clock.as_str().into());
            }

            let due = self
                .last_sample
                .map(|at| at.elapsed() >= SAMPLE_INTERVAL)
                .unwrap_or(true);
            if due {
                self.last_sample = Some(Instant::now());
                let sample = self.sys.sample();
                let net = self.net.sample();

                ui.set_host(sample.hostname.as_str().into());
                ui.set_uptime(sample.uptime.as_str().into());
                ui.set_cpu(sample.cpu_usage);
                ui.set_mem(sample.mem_usage);
                ui.set_disk(sample.disk_usage);
                // 收发合计 2 MB/s 视为满量程
                let pressure = ((net.rx_total + net.tx_total) / (2.0 * 1024.0 * 1024.0)) as f32;
                ui.set_net(pressure.clamp(0.0, 1.0));

                // 本地算力卡片：GPU 不可用时回落到 CPU
                let gpu = self.gpu.sample(sample.cpu_usage);
                self.gpu_history.remove(0);
                self.gpu_history.push(gpu.percent.clamp(0.0, 1.0));
                ui.set_gpu_spark(ModelRc::new(VecModel::from(self.gpu_history.clone())));
                ui.set_gpu_title(
                    if gpu.available {
                        if self.lang.is_en() {
                            "Local GPU"
                        } else {
                            "本地 GPU"
                        }
                    } else if self.lang.is_en() {
                        "Local compute"
                    } else {
                        "本地算力"
                    }
                    .into(),
                );
                ui.set_gpu_ratio(gpu.percent.clamp(0.0, 1.0));
                ui.set_gpu_value(
                    format!("{}%", (gpu.percent.clamp(0.0, 1.0) * 100.0).round() as i32).into(),
                );
                let mut note = Vec::new();
                if let Some(temp) = gpu.temp_c {
                    note.push(format!("{temp}°C"));
                }
                if let Some(power) = gpu.power_w {
                    note.push(format!("{power}W"));
                }
                ui.set_gpu_note(
                    if note.is_empty() {
                        if self.lang.is_en() {
                            "CPU load".to_string()
                        } else {
                            "CPU 占用".to_string()
                        }
                    } else {
                        note.join(" · ")
                    }
                    .into(),
                );
                match (gpu.mem_used, gpu.mem_total) {
                    (Some(used), Some(total)) if total > 0 => {
                        ui.set_gpu_memory(
                            format!("{:.1} / {:.1} GB", gb(used), gb(total)).into(),
                        );
                        ui.set_gpu_memory_ratio((used as f32 / total as f32).clamp(0.0, 1.0));
                    }
                    _ => {
                        ui.set_gpu_memory(
                            if self.lang.is_en() {
                                format!("{:.0}% RAM", sample.mem_usage * 100.0)
                            } else {
                                format!("内存 {:.0}%", sample.mem_usage * 100.0)
                            }
                            .into(),
                        );
                        ui.set_gpu_memory_ratio(sample.mem_usage.clamp(0.0, 1.0));
                    }
                }

                // 上下文流量：速率（KB/s）与累计收发
                ui.set_flow_out(format!("{:.0}", net.tx_total / 1024.0).into());
                ui.set_flow_in(format!("{:.0}", net.rx_total / 1024.0).into());
                ui.set_traffic(
                    format!(
                        "{} / {}",
                        format_bytes(net.tx_bytes),
                        format_bytes(net.rx_bytes)
                    )
                    .into(),
                );
                ui.set_retries("0".into());

                self.refresh_usage(ui);

                // 工作中计时：从首个运行中智能体出现开始
                let elapsed = self
                    .active_since
                    .map(|at| at.elapsed().as_secs())
                    .map(|seconds| format!("{:02}:{:02}", seconds / 60, seconds % 60))
                    .unwrap_or_else(|| "--:--".to_string());
                ui.set_agent_time(elapsed.as_str().into());
            }

            let field_due = self
                .field_at
                .map(|at| at.elapsed() >= FIELD_INTERVAL)
                .unwrap_or(true);
            if field_due {
                self.refresh_field(ui);
            }
        }
        ShellAction::Continue
    }
}

fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("aos");
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join(".local").join("state").join("aos")
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

/// 累计字节：不足 1 MB 用 KB，不足 1 GB 用 MB
fn format_bytes(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        format!("{kb:.0} KB")
    } else if kb < 1024.0 * 1024.0 {
        format!("{:.1} MB", kb / 1024.0)
    } else {
        format!("{:.2} GB", kb / 1024.0 / 1024.0)
    }
}

/// token 缩写：12400 → 12.4k
fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}m", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// 千分位：1284 → 1,284
fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 底栏：文件浏览器 + 预览
type SharedIpc = Rc<RefCell<Option<IpcClient>>>;

/// UI 回调交给主循环处理的动作
enum BottomOut {
    /// 点击了当前页的第 index 行
    Activate(usize),
    /// 翻页：-1 上一页，1 下一页
    Page(i32),
    /// 在外部播放器中打开当前媒体
    OpenMedia,
    /// 关闭抽屉：让合成器结束本进程
    Close,
}

/// 右侧预览的内容
enum PreviewState {
    Empty {
        hint: String,
    },
    Text {
        text: String,
        detail: String,
    },
    Image {
        image: Image,
        detail: String,
    },
    Media {
        path: PathBuf,
        player: Option<&'static str>,
        detail: String,
    },
    Unsupported {
        message: String,
        detail: String,
    },
}

struct BottomApp {
    ipc: SharedIpc,
    initialized: bool,
    tx: Sender<BottomOut>,
    rx: Receiver<BottomOut>,
    dir: PathBuf,
    entries: Vec<files::Entry>,
    page: usize,
    /// 选中项在 entries 中的下标
    selected: Option<usize>,
    preview_name: String,
    preview: PreviewState,
    lang: Lang,
}

impl BottomApp {
    fn new() -> Self {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let entries = files::list(&dir).unwrap_or_default();
        let lang = i18n::current();
        let hint = empty_hint(entries.len(), lang);
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: Rc::new(RefCell::new(None)),
            initialized: false,
            tx,
            rx,
            preview_name: dir_name(&dir),
            dir,
            entries,
            page: 0,
            selected: None,
            preview: PreviewState::Empty { hint },
            lang,
        }
    }

    fn ensure(&self) {
        if self.ipc.borrow().is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-hud-bottom".into(),
                });
                *self.ipc.borrow_mut() = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn events(&self) -> Vec<Event> {
        self.ipc
            .borrow_mut()
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default()
    }

    fn wire(&self, ui: &HudBottom) {
        let tx = self.tx.clone();
        ui.on_activate(move |index| {
            let _ = tx.send(BottomOut::Activate(index.max(0) as usize));
        });
        let tx = self.tx.clone();
        ui.on_page(move |delta| {
            let _ = tx.send(BottomOut::Page(delta));
        });
        let tx = self.tx.clone();
        ui.on_open_media(move || {
            let _ = tx.send(BottomOut::OpenMedia);
        });
        let tx = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = tx.send(BottomOut::Close);
        });
    }

    fn pages(&self) -> usize {
        self.entries.len().max(1).div_ceil(files::PAGE_SIZE)
    }

    /// 点击一行：目录进入，文件加载预览
    fn activate(&mut self, index: usize) {
        let position = self.page * files::PAGE_SIZE + index;
        let Some(entry) = self.entries.get(position).cloned() else {
            return;
        };
        if entry.is_dir {
            self.enter(entry.path);
            return;
        }
        self.selected = Some(position);
        self.preview_name = entry.name.clone();
        self.preview = Self::load_preview(&entry.path, self.lang);
    }

    fn enter(&mut self, path: PathBuf) {
        match files::list(&path) {
            Ok(entries) => {
                self.preview_name = dir_name(&path);
                self.dir = path;
                let count = entries.len();
                self.entries = entries;
                self.page = 0;
                self.selected = None;
                self.preview = PreviewState::Empty {
                    hint: empty_hint(count, self.lang),
                };
            }
            Err(error) => {
                self.preview = PreviewState::Unsupported {
                    message: if self.lang.is_en() {
                        format!("CANNOT OPEN DIRECTORY\n{error}")
                    } else {
                        format!("无法打开目录\n{error}")
                    },
                    detail: path.display().to_string(),
                };
            }
        }
    }

    fn turn_page(&mut self, delta: i32) {
        let pages = self.pages() as i32;
        self.page = (self.page as i32 + delta).clamp(0, pages - 1) as usize;
    }

    fn load_preview(path: &Path, lang: Lang) -> PreviewState {
        match files::preview(path, lang) {
            files::Preview::Text { text, detail } => PreviewState::Text { text, detail },
            files::Preview::Image { rgba, detail } => {
                let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                );
                PreviewState::Image {
                    image: Image::from_rgba8(buffer),
                    detail,
                }
            }
            files::Preview::Media { detail } => PreviewState::Media {
                path: path.to_path_buf(),
                player: files::media_player(),
                detail,
            },
            files::Preview::Unsupported { message, detail } => {
                PreviewState::Unsupported { message, detail }
            }
        }
    }

    fn open_media(&self) {
        let PreviewState::Media {
            path,
            player: Some(player),
            ..
        } = &self.preview
        else {
            return;
        };
        let command = files::media_command(path, player);
        let mut ipc = self.ipc.borrow_mut();
        match ipc.as_mut() {
            Some(client) => {
                if let Err(error) = client.send(&Request::Launch { command }) {
                    tracing::warn!(%error, "启动播放器失败");
                }
            }
            None => tracing::warn!("合成器 IPC 未连接，无法启动播放器"),
        }
    }

    /// 语言文件变化时切换 Slint 侧文案，并按新语言重新生成 Rust 侧文字
    fn sync_lang(&mut self, ui: &HudBottom) {
        let current = i18n::current();
        if current == self.lang {
            return;
        }
        self.lang = current;
        ui.global::<Tr>().set_en(current.is_en());

        let empty = matches!(self.preview, PreviewState::Empty { .. });
        let dir_error =
            matches!(self.preview, PreviewState::Unsupported { .. }) && self.selected.is_none();
        if empty {
            self.preview = PreviewState::Empty {
                hint: empty_hint(self.entries.len(), self.lang),
            };
        } else if dir_error {
            // 目录打不开时没有保存错误原文，重新列举一次即可按新语言重建提示
            self.enter(self.dir.clone());
        } else if let Some(entry) = self
            .selected
            .and_then(|position| self.entries.get(position))
            .cloned()
        {
            self.preview = Self::load_preview(&entry.path, self.lang);
        }
        self.refresh(ui);
    }

    fn refresh(&self, ui: &HudBottom) {
        let en = self.lang.is_en();
        let start = self.page * files::PAGE_SIZE;
        let rows: Vec<FileRow> = self
            .entries
            .iter()
            .enumerate()
            .skip(start)
            .take(files::PAGE_SIZE)
            .map(|(position, entry)| FileRow {
                name: entry.name.as_str().into(),
                detail: if entry.is_dir {
                    if entry.parent {
                        (if en { "UP" } else { "上级" }).into()
                    } else if en {
                        "DIR".into()
                    } else {
                        "目录".into()
                    }
                } else {
                    files::format_size(entry.size).as_str().into()
                },
                is_dir: entry.is_dir,
                selected: self.selected == Some(position),
            })
            .collect();
        ui.set_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_cwd(self.dir.display().to_string().as_str().into());
        ui.set_page_label(
            format!("{}/{}", self.page + 1, self.pages())
                .as_str()
                .into(),
        );
        ui.set_can_prev(self.page > 0);
        ui.set_can_next(self.page + 1 < self.pages());
        let dir_detail = if en {
            format!("{} ITEMS - CLICK TO OPEN", self.entries.len())
        } else {
            format!("{} 项 - 点击打开", self.entries.len())
        };
        ui.set_dir_detail(dir_detail.as_str().into());
        ui.set_preview_name(self.preview_name.as_str().into());

        match &self.preview {
            PreviewState::Empty { hint } => {
                ui.set_preview_mode("empty".into());
                ui.set_preview_text(hint.as_str().into());
                ui.set_preview_detail("".into());
                ui.set_media_playable(false);
            }
            PreviewState::Text { text, detail } => {
                ui.set_preview_mode("text".into());
                ui.set_preview_text(text.as_str().into());
                ui.set_preview_detail(detail.as_str().into());
                ui.set_media_playable(false);
            }
            PreviewState::Image { image, detail } => {
                ui.set_preview_mode("image".into());
                ui.set_preview_image(image.clone());
                ui.set_preview_detail(detail.as_str().into());
                ui.set_media_playable(false);
            }
            PreviewState::Media { player, detail, .. } => {
                ui.set_preview_mode("media".into());
                ui.set_preview_text("".into());
                ui.set_preview_detail(detail.as_str().into());
                ui.set_media_playable(player.is_some());
            }
            PreviewState::Unsupported { message, detail } => {
                ui.set_preview_mode("unsupported".into());
                ui.set_preview_text(message.as_str().into());
                ui.set_preview_detail(detail.as_str().into());
                ui.set_media_playable(false);
            }
        }
    }
}

// ─────────────────────── AI 呈现位（右半屏） ───────────────────────

/// 呈现位回调交给主循环处理
enum PresentOut {
    Pick(usize),
    Close,
    Open,
    Play,
    Fullscreen,
}

/// 右半屏呈现位：AI 交付的文件或媒体
///
/// 不做路径导航，只展示“当前这一份 + 同目录候选”；宽度由合成器按屏宽一半下发。
struct PresentApp {
    ipc: SharedIpc,
    kind: String,
    task: String,
    path: PathBuf,
    dir: PathBuf,
    entries: Vec<files::Entry>,
    selected: usize,
    preview: PreviewState,
    lang: Lang,
    initialized: bool,
    /// 坞内播放器：有值表示正在播放（暂停时进程冻结）
    player: Option<player::Player>,
    tx: Sender<PresentOut>,
    rx: Receiver<PresentOut>,
}

impl PresentApp {
    fn new() -> Self {
        let kind = arg_value("kind").unwrap_or_else(|| "file".to_string());
        let task = arg_value("task").unwrap_or_default();
        let target = arg_value("path")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".to_string()))
            });
        let dir = if target.is_dir() {
            target.clone()
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        let entries = files::list(&dir).unwrap_or_default();
        // 交付的是目录时，先展示目录里第一个可预览的文件，路径条仍显示该目录
        let current = if target.is_dir() {
            entries
                .iter()
                .find(|entry| !entry.parent && !entry.is_dir)
                .map(|entry| entry.path.clone())
                .unwrap_or(target)
        } else {
            target
        };
        let selected = entries
            .iter()
            .position(|entry| entry.path == current)
            .unwrap_or(0);
        let lang = i18n::current();
        let preview = Self::load(&current, lang);
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: Rc::new(RefCell::new(None)),
            kind,
            task,
            path: current,
            dir,
            entries,
            selected,
            preview,
            lang,
            initialized: false,
            player: None,
            tx,
            rx,
        }
    }

    fn ensure(&self) {
        if self.ipc.borrow().is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-hud-present".into(),
                });
                *self.ipc.borrow_mut() = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn events(&self) -> Vec<Event> {
        self.ipc
            .borrow_mut()
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default()
    }

    fn wire(&self, ui: &HudPresent) {
        let tx = self.tx.clone();
        ui.on_pick(move |index| {
            let _ = tx.send(PresentOut::Pick(index.max(0) as usize));
        });
        let tx = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = tx.send(PresentOut::Close);
        });
        let tx = self.tx.clone();
        ui.on_open_external(move || {
            let _ = tx.send(PresentOut::Open);
        });
        let tx = self.tx.clone();
        ui.on_play(move || {
            let _ = tx.send(PresentOut::Play);
        });
        let tx = self.tx.clone();
        ui.on_fullscreen(move || {
            let _ = tx.send(PresentOut::Fullscreen);
        });
    }

    fn load(path: &Path, lang: Lang) -> PreviewState {
        match files::preview(path, lang) {
            files::Preview::Text { text, detail } => PreviewState::Text { text, detail },
            files::Preview::Image { rgba, detail } => {
                let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                );
                PreviewState::Image {
                    image: Image::from_rgba8(buffer),
                    detail,
                }
            }
            files::Preview::Media { detail } => PreviewState::Media {
                path: path.to_path_buf(),
                player: files::media_player(),
                detail,
            },
            files::Preview::Unsupported { message, detail } => {
                PreviewState::Unsupported { message, detail }
            }
        }
    }

    /// 坞内画面尺寸：按坞宽铺满，16:9 常规比例（偶数对齐）
    fn frame_size() -> (u32, u32) {
        let width = (aos_shell_kit::theme::present_width() - 32).max(240) as u32;
        ((width & !1), (width * 9 / 16) & !1)
    }

    /// 播放 / 暂停：第一次点开始解码，之后在坞内暂停或继续
    fn toggle_play(&mut self, ui: &HudPresent) {
        // 播完后再点：从头开始
        if self.player.as_ref().is_some_and(|player| player.ended()) {
            self.stop_playback(ui);
        }
        if let Some(player) = self.player.as_mut() {
            let paused = player.toggle_pause();
            ui.set_playing(!paused);
            return;
        }
        let PreviewState::Media { path, .. } = &self.preview else {
            return;
        };
        let (width, height) = Self::frame_size();
        self.player = player::Player::start(path, width, height);
        if self.player.is_none() {
            tracing::warn!(path = %path.display(), "坞内播放启动失败（gst-launch-1.0 缺失或无法拉起）");
        }
        ui.set_video(false);
        ui.set_playing(self.player.is_some());
    }

    /// 停止坞内播放（换文件或关闭时）
    fn stop_playback(&mut self, ui: &HudPresent) {
        if self.player.take().is_some() {
            ui.set_playing(false);
            ui.set_video(false);
            ui.set_frame(Image::default());
        }
    }

    /// 切到同目录的另一个文件：路径不变、只换内容
    fn pick(&mut self, index: usize, ui: &HudPresent) {
        let picked = self
            .entries
            .iter()
            .filter(|entry| !entry.parent)
            .nth(index)
            .cloned();
        let Some(entry) = picked else {
            return;
        };
        if entry.is_dir {
            return;
        }
        self.selected = self
            .entries
            .iter()
            .position(|candidate| candidate.path == entry.path)
            .unwrap_or(self.selected);
        self.stop_playback(ui);
        self.path = entry.path;
        self.preview = Self::load(&self.path, self.lang);
        self.refresh(ui);
    }

    fn send(&self, request: &Request) {
        let mut ipc = self.ipc.borrow_mut();
        match ipc.as_mut() {
            Some(client) => {
                if let Err(error) = client.send(request) {
                    tracing::warn!(%error, "呈现位 IPC 发送失败");
                }
            }
            None => tracing::warn!("合成器 IPC 未连接"),
        }
    }

    fn refresh(&self, ui: &HudPresent) {
        let en = self.lang.is_en();
        let label = if self.kind == "media" {
            if en { "MEDIA" } else { "媒体" }
        } else if en {
            "FILE"
        } else {
            "文件"
        };
        ui.set_kind_label(label.into());
        ui.set_task(self.task.as_str().into());

        // 路径条常驻显示当前目录（不是单个文件）
        let home = std::env::var("HOME").unwrap_or_default();
        let shown = self.dir.display().to_string();
        let shown = match shown.strip_prefix(&home) {
            Some(rest) if !rest.is_empty() => format!("~{rest}"),
            _ => shown,
        };
        ui.set_path_text(shown.as_str().into());

        let count = self.entries.iter().filter(|entry| !entry.parent).count();
        let position = self
            .entries
            .iter()
            .take(self.selected + 1)
            .filter(|entry| !entry.parent)
            .count()
            .max(1);
        ui.set_count_text(
            if en {
                format!("{count} IN FOLDER - #{position}")
            } else {
                format!("同目录 {count} 项 · 第 {position} 项")
            }
            .as_str()
            .into(),
        );

        let chips: Vec<slint::SharedString> = self
            .entries
            .iter()
            .filter(|entry| !entry.parent)
            .take(8)
            .map(|entry| entry.name.as_str().into())
            .collect();
        let selected_chip = self
            .entries
            .iter()
            .take(self.selected + 1)
            .filter(|entry| !entry.parent)
            .count()
            .saturating_sub(1);
        ui.set_chips(ModelRc::new(VecModel::from(chips)));
        ui.set_selected(selected_chip as i32);

        ui.set_doc_title(
            self.path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| shown.clone())
                .as_str()
                .into(),
        );

        match &self.preview {
            PreviewState::Text { text, detail } => {
                ui.set_preview_mode("text".into());
                ui.set_body(text.as_str().into());
                ui.set_meta(detail.as_str().into());
            }
            PreviewState::Image { image, detail } => {
                ui.set_preview_mode("image".into());
                ui.set_picture(image.clone());
                ui.set_meta(detail.as_str().into());
            }
            PreviewState::Media { detail, .. } => {
                ui.set_preview_mode("media".into());
                ui.set_meta(detail.as_str().into());
            }
            PreviewState::Unsupported { message, detail } => {
                ui.set_preview_mode("unsupported".into());
                ui.set_hint(message.as_str().into());
                ui.set_meta(detail.as_str().into());
            }
            PreviewState::Empty { hint } => {
                ui.set_preview_mode("empty".into());
                ui.set_hint(hint.as_str().into());
                ui.set_meta("".into());
            }
        }
    }
}

impl ShellApp for PresentApp {
    type Ui = HudPresent;

    fn build_ui() -> HudPresent {
        let ui = HudPresent::new().expect("创建呈现位 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-present"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM
    }

    /// 独占区 = 屏宽一半：合成器据此把舞台窗口让到左半（浏览器随之变半屏）
    fn exclusive_zone() -> i32 {
        aos_shell_kit::theme::present_width()
    }

    fn margin() -> (i32, i32, i32, i32) {
        (0, 0, 0, 0)
    }

    fn size() -> (u32, u32) {
        (aos_shell_kit::theme::present_width() as u32, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        // 呈现位只做展示：不抢浏览器的键盘焦点，点击仍然有效
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudPresent, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ensure();
            if !self.initialized {
                self.initialized = true;
                self.wire(ui);
                self.refresh(ui);
            }
            if i18n::current() != self.lang {
                self.lang = i18n::current();
                ui.global::<Tr>().set_en(self.lang.is_en());
                self.refresh(ui);
            }
            for event in self.events() {
                if let Event::ThemeChanged { theme } = event {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
            }
            // 坞内播放：每个 Tick 取最新一帧（解码线程通过通道交付）
            if let Some(player) = self.player.as_mut() {
                if let Some(pixels) = player.take_frame() {
                    let (width, height) = player.size();
                    let image = Image::from_rgba8(
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, width, height),
                    );
                    ui.set_frame(image);
                    ui.set_video(true);
                }
                if player.ended() {
                    ui.set_playing(false);
                }
            }
            while let Ok(out) = self.rx.try_recv() {
                match out {
                    PresentOut::Pick(index) => self.pick(index, ui),
                    PresentOut::Close => {
                        self.stop_playback(ui);
                        self.send(&Request::ClosePresent);
                    }
                    PresentOut::Open => {
                        let path = self.path.display().to_string();
                        self.send(&Request::Launch {
                            command: vec!["xdg-open".into(), path],
                        });
                    }
                    PresentOut::Play => self.toggle_play(ui),
                    // 全屏观看：先拉起系统播放器，再收起坞让出整块屏幕
                    PresentOut::Fullscreen => {
                        if let PreviewState::Media {
                            player: Some(player),
                            ..
                        } = &self.preview
                        {
                            let command = files::media_command(&self.path, player);
                            self.send(&Request::LaunchFullscreen { command });
                            self.stop_playback(ui);
                            self.send(&Request::ClosePresent);
                        }
                    }
                }
            }
        }
        ShellAction::Continue
    }
}

impl ShellApp for BottomApp {
    type Ui = HudBottom;

    fn build_ui() -> HudBottom {
        let ui = HudBottom::new().expect("创建底栏 UI 失败");
        // UI 建好后立即按当前语言置位，首帧就是正确语言
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-bottom"
    }

    fn layer() -> Layer {
        // 文件抽屉浮在舞台之上，不参与平铺
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn margin() -> (i32, i32, i32, i32) {
        // 观测栏已改为悬浮窄条，抽屉铺满舞台宽度，只让出底部状态栏与输入胶囊
        let bottom = HUD_STATUS_HEIGHT + capsule_height() + float_gap() * 2;
        (0, 0, bottom, 0)
    }

    fn size() -> (u32, u32) {
        (0, files_height() as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudBottom, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ensure();
            if !self.initialized {
                self.initialized = true;
                self.wire(ui);
                self.refresh(ui);
            }
            self.sync_lang(ui);
            for event in self.events() {
                if let Event::ThemeChanged { theme } = event {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
            }

            while let Ok(out) = self.rx.try_recv() {
                match out {
                    BottomOut::Activate(index) => self.activate(index),
                    BottomOut::Page(delta) => self.turn_page(delta),
                    BottomOut::OpenMedia => self.open_media(),
                    BottomOut::Close => {
                        if let Some(client) = self.ipc.borrow_mut().as_mut() {
                            if let Err(error) = client.send(&Request::ToggleFilesDrawer) {
                                tracing::warn!(%error, "关闭文件抽屉失败");
                            }
                        }
                    }
                }
                self.refresh(ui);
            }
        }
        ShellAction::Continue
    }
}

/// 舞台顶部标签行
struct TabsApp {
    ipc: IpcLink,
    lang: Lang,
    tx: Sender<usize>,
    rx: Receiver<usize>,
    wired: bool,
}

impl TabsApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            ipc: IpcLink::new("aos-hud-tabs"),
            lang: i18n::current(),
            tx,
            rx,
            wired: false,
        }
    }

    fn sync(&mut self, ui: &HudTabs) {
        self.ipc.ensure();
        for event in self.ipc.events() {
            match event {
                Event::ThemeChanged { theme } => aos_shell_kit::apply_theme!(ui, &theme),
                Event::SurfaceFocused { app_id, title, .. } => {
                    ui.set_active(tab_for(&app_id, &title))
                }
                Event::SurfaceClosed { .. } => {}
                _ => {}
            }
        }
        let current = i18n::current();
        if current != self.lang {
            self.lang = current;
            ui.global::<Tr>().set_en(current.is_en());
        }
    }
}

/// 窗口类别 → 标签序号（文件抽屉不计入）
///
/// Chromium 可能走 XWayland，app_id 为空，因此标题也要兜底。
fn tab_for(app_id: &str, title: &str) -> i32 {
    let id = format!("{} {}", app_id.to_lowercase(), title.to_lowercase());
    if id.contains("chrom") || id.contains("firefox") {
        1
    } else if id.contains("mpv") || id.contains("vlc") {
        2
    } else {
        0
    }
}

impl ShellApp for TabsApp {
    type Ui = HudTabs;

    fn build_ui() -> HudTabs {
        let ui = HudTabs::new().expect("创建标签行 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui.set_inset_left(stage_left() as f32);
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-tabs"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        STAGE_TABS_HEIGHT
    }

    fn margin() -> (i32, i32, i32, i32) {
        (BAR_HEIGHT, 0, 0, 0)
    }

    fn size() -> (u32, u32) {
        (0, STAGE_TABS_HEIGHT as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudTabs, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            if !self.wired {
                self.wired = true;
                let tx = self.tx.clone();
                ui.on_pick(move |index| {
                    let _ = tx.send(index.max(0) as usize);
                });
            }
            while let Ok(index) = self.rx.try_recv() {
                // 先点亮标签，应用启动失败也不会毫无反馈
                if index <= 2 {
                    ui.set_active(index as i32);
                }
                match index {
                    0 => self.ipc.send(&Request::ActivateApp {
                        app: "terminal".into(),
                    }),
                    1 => self.ipc.send(&Request::ActivateApp {
                        app: "browser".into(),
                    }),
                    2 => self.ipc.send(&Request::ShowPresent {
                        kind: "file".into(),
                        path: std::env::var("HOME").unwrap_or_else(|_| "/".to_string()),
                    }),
                    _ => {}
                }
            }
            self.sync(ui);
        }
        ShellAction::Continue
    }
}

/// 舞台底部文件架
enum ShelfAction {
    Open(String),
    Add,
}

struct ShelfApp {
    ipc: IpcLink,
    lang: Lang,
    dir: PathBuf,
    last_scan: Option<Instant>,
    tx: Sender<ShelfAction>,
    rx: Receiver<ShelfAction>,
    wired: bool,
}

impl ShelfApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let dir = shelf::dir();
        shelf::ensure(&dir);
        Self {
            ipc: IpcLink::new("aos-hud-shelf"),
            lang: i18n::current(),
            dir,
            last_scan: None,
            tx,
            rx,
            wired: false,
        }
    }

    /// 每两秒重扫目录，变化时才重绘
    fn refresh(&mut self, ui: &HudShelf, force: bool) {
        let due = force
            || self
                .last_scan
                .map(|at| at.elapsed() >= Duration::from_secs(2))
                .unwrap_or(true);
        if !due {
            return;
        }
        self.last_scan = Some(Instant::now());
        let (entries, extra) = shelf::scan(&self.dir);
        let items: Vec<ShelfItem> = entries
            .into_iter()
            .map(|entry| ShelfItem {
                name: entry.name.into(),
                size: entry.size.into(),
                path: entry.path.into(),
            })
            .collect();
        ui.set_items(ModelRc::new(VecModel::from(items)));
        ui.set_extra(extra as i32);
    }

    fn sync(&mut self, ui: &HudShelf) {
        self.ipc.ensure();
        for event in self.ipc.events() {
            if let Event::ThemeChanged { theme } = event {
                aos_shell_kit::apply_theme!(ui, &theme);
            }
        }
        let current = i18n::current();
        if current != self.lang {
            self.lang = current;
            ui.global::<Tr>().set_en(current.is_en());
        }
    }
}

impl ShellApp for ShelfApp {
    type Ui = HudShelf;

    fn build_ui() -> HudShelf {
        let ui = HudShelf::new().expect("创建文件架 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        // 与胶囊同一行：只避让左侧悬浮观测条，不按展开面板宽度留白
        ui.set_inset_left(OBSERVER_STRIP_WIDTH as f32);
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-shelf"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        // 状态栏 + 呼吸间距 + 工具条：窗口可用区止于工具条顶部
        HUD_STATUS_HEIGHT + float_gap() + shelf_height()
    }

    fn margin() -> (i32, i32, i32, i32) {
        // 文件架只占舞台宽度：右边让出副驾坞
        (0, copilot_width() + float_gap(), shelf_bottom(), 0)
    }

    fn size() -> (u32, u32) {
        (0, shelf_height() as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudShelf, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            if !self.wired {
                self.wired = true;
                let open_tx = self.tx.clone();
                ui.on_open(move |path| {
                    let _ = open_tx.send(ShelfAction::Open(path.to_string()));
                });
                let add_tx = self.tx.clone();
                ui.on_add(move || {
                    let _ = add_tx.send(ShelfAction::Add);
                });
            }
            while let Ok(action) = self.rx.try_recv() {
                match action {
                    ShelfAction::Open(path) => {
                        self.ipc.send(&Request::Launch {
                            command: vec!["xdg-open".to_string(), path],
                        });
                    }
                    ShelfAction::Add => {
                        self.ipc.send(&Request::ToggleFilesDrawer);
                    }
                }
            }
            self.refresh(ui, false);
            self.sync(ui);
        }
        ShellAction::Continue
    }
}

/// 全宽底栏：版本 / 三栏模式 / 时间与链路状态
struct StatusApp {
    last_clock: String,
    last_date: String,
    last_link: String,
    lang: Lang,
}

impl StatusApp {
    fn new() -> Self {
        Self {
            last_clock: String::new(),
            last_date: String::new(),
            last_link: String::new(),
            lang: i18n::current(),
        }
    }

    fn refresh(&mut self, ui: &HudStatus) {
        self.lang = i18n::current();
        let now = chrono::Local::now();
        let clock = now.format("%H:%M:%S").to_string();
        if clock != self.last_clock {
            self.last_clock = clock.clone();
            ui.set_clock(clock.as_str().into());
        }
        let date = now.format("%m-%d").to_string();
        if date != self.last_date {
            self.last_date = date.clone();
            ui.set_date(date.as_str().into());
        }
        let link = link_label(self.lang);
        if link != self.last_link {
            self.last_link = link;
            ui.set_link(self.last_link.as_str().into());
        }
    }
}

/// 底栏版本号取镜像标记（升级/回滚后会变化），无标记时用编译期版本
fn os_version() -> String {
    std::fs::read_to_string("/usr/lib/aos-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("AOS_VERSION="))
                .map(|value| value.trim().to_string())
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

impl ShellApp for StatusApp {
    type Ui = HudStatus;

    fn build_ui() -> HudStatus {
        let ui = HudStatus::new().expect("创建底栏 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui.set_version(os_version().into());
        ui
    }

    fn namespace() -> &'static str {
        "aos-hud-status"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        HUD_STATUS_HEIGHT
    }

    fn size() -> (u32, u32) {
        (0, HUD_STATUS_HEIGHT as u32)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudStatus, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.refresh(ui);
        }
        ShellAction::Continue
    }
}

/// 当前链路：有线 / 无线 / 离线
fn link_label(lang: Lang) -> String {
    let mut wired = false;
    let mut wireless = false;
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name == "lo" {
                continue;
            }
            let state = std::fs::read_to_string(entry.path().join("operstate")).unwrap_or_default();
            if state.trim() != "up" {
                continue;
            }
            if entry.path().join("wireless").exists() {
                wireless = true;
            } else {
                wired = true;
            }
        }
    }
    let en = lang.is_en();
    if wireless && !wired {
        if en { "WIFI" } else { "无线" }.to_string()
    } else if wired {
        if en { "WIRED" } else { "有线" }.to_string()
    } else if en {
        "OFFLINE".to_string()
    } else {
        "离线".to_string()
    }
}

/// 目录名，根目录回退为 `/`
fn dir_name(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string())
}

/// 进入目录后右侧的提示
fn empty_hint(count: usize, lang: Lang) -> String {
    if lang.is_en() {
        format!("{count} ITEMS - SELECT A FILE TO PREVIEW")
    } else {
        format!("{count} 项 - 选择文件预览")
    }
}
