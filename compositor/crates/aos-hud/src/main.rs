//! AOS HUD：左栏代理星座与底栏文件浏览器
//!
//! 用法：`aos-hud --region left|bottom`。左侧是代理星座 + 知识流原型（图表与
//! 动画，不使用列表），底栏是文件浏览器 + 预览；两者都是独立的 layer surface，
//! 通过 `exclusive_zone` 让合成器把中间区域留给主终端。

slint::include_modules!();

mod files;
mod network;
mod sysinfo;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::theme::{HUD_BOTTOM_HEIGHT, HUD_SIDE_WIDTH};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 监控数据刷新间隔
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Left,
    Bottom,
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
            Some(other) => tracing::warn!(%other, "未知 HUD 区域，按左栏处理"),
            None => {}
        }
        index += 1;
    }
    Region::Left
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
}

/// 侧栏：代理星座 + 知识流
struct LeftApp {
    sys: sysinfo::Sampler,
    net: network::Sampler,
    ipc: IpcLink,
    last_sample: Option<Instant>,
    last_clock: String,
}

impl LeftApp {
    fn new() -> Self {
        Self {
            sys: sysinfo::Sampler::new(),
            net: network::Sampler::new(),
            ipc: IpcLink::new("aos-hud-left"),
            last_sample: None,
            last_clock: String::new(),
        }
    }
}

impl ShellApp for LeftApp {
    type Ui = HudLeft;

    fn build_ui() -> HudLeft {
        HudLeft::new().expect("创建左栏 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-hud-left"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::LEFT | Anchor::BOTTOM
    }

    fn exclusive_zone() -> i32 {
        HUD_SIDE_WIDTH
    }

    fn size() -> (u32, u32) {
        (HUD_SIDE_WIDTH as u32, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::None
    }

    fn on_event(&mut self, ui: &HudLeft, event: ShellEvent) -> ShellAction {
        if let ShellEvent::Tick = event {
            self.ipc.ensure();
            for event in self.ipc.events() {
                if let Event::ThemeChanged { dark } = event {
                    ui.global::<Theme>().set_dark(dark);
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
            }
        }
        ShellAction::Continue
    }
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
}

impl BottomApp {
    fn new() -> Self {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let entries = files::list(&dir).unwrap_or_default();
        let hint = empty_hint(entries.len());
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
        self.preview = Self::load_preview(&entry.path);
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
                    hint: empty_hint(count),
                };
            }
            Err(error) => {
                self.preview = PreviewState::Unsupported {
                    message: format!("CANNOT OPEN DIRECTORY\n{error}"),
                    detail: path.display().to_string(),
                };
            }
        }
    }

    fn turn_page(&mut self, delta: i32) {
        let pages = self.pages() as i32;
        self.page = (self.page as i32 + delta).clamp(0, pages - 1) as usize;
    }

    fn load_preview(path: &Path) -> PreviewState {
        match files::preview(path) {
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

    fn refresh(&self, ui: &HudBottom) {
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
                        "UP".into()
                    } else {
                        "DIR".into()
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
        ui.set_dir_detail(
            format!("{} ITEMS - CLICK TO OPEN", self.entries.len())
                .as_str()
                .into(),
        );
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

impl ShellApp for BottomApp {
    type Ui = HudBottom;

    fn build_ui() -> HudBottom {
        HudBottom::new().expect("创建底栏 UI 失败")
    }

    fn namespace() -> &'static str {
        "aos-hud-bottom"
    }

    fn layer() -> Layer {
        Layer::Top
    }

    fn anchor() -> Anchor {
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        HUD_BOTTOM_HEIGHT
    }

    fn size() -> (u32, u32) {
        (0, HUD_BOTTOM_HEIGHT as u32)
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
            for event in self.events() {
                if let Event::ThemeChanged { dark } = event {
                    ui.global::<Theme>().set_dark(dark);
                }
            }

            while let Ok(out) = self.rx.try_recv() {
                match out {
                    BottomOut::Activate(index) => self.activate(index),
                    BottomOut::Page(delta) => self.turn_page(delta),
                    BottomOut::OpenMedia => self.open_media(),
                }
                self.refresh(ui);
            }
        }
        ShellAction::Continue
    }
}

/// 目录名，根目录回退为 `/`
fn dir_name(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string())
}

/// 进入目录后右侧的提示
fn empty_hint(count: usize) -> String {
    format!("{count} ITEMS - SELECT A FILE TO PREVIEW")
}
