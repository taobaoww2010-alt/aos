//! AOS 截图 / 录屏
//!
//! 两种入口：
//! - 默认：全屏遮罩菜单，`1` 区域、`2` 窗口、`3` 全屏、`4` 录屏，Esc 取消
//! - `--full`：直接全屏截图（快捷键 Super+Ctrl+Alt+C）
//!
//! 截图在菜单进程退出后才执行（后台脚本先等 250ms），避免把面板本身拍进去。
//! 文件落在 `~/Pictures/Screenshots`，同时写入剪贴板并发一条通知。

slint::include_modules!();

use std::path::PathBuf;
use std::process::{Command, Stdio};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 菜单项数量
const ITEM_COUNT: usize = 4;
/// 菜单退出到真正截图的间隔，保证遮罩已经消失
const HIDE_DELAY: &str = "sleep 0.25; ";

/// 截图目录与文件名前缀的公共脚本片段
fn capture_prefix() -> &'static str {
    r#"dir="$HOME/Pictures/Screenshots"; mkdir -p "$dir"; file="$dir/Screenshot-$(date +%Y%m%d-%H%M%S).png"; "#
}

/// 保存成功后写剪贴板并发通知
fn after_capture(lang: Lang) -> &'static str {
    if lang.is_en() {
        r#" && wl-copy --type image/png < "$file" && notify-send "Screenshot saved" "$file""#
    } else {
        r#" && wl-copy --type image/png < "$file" && notify-send "截图已保存" "$file""#
    }
}

/// 运行一个后台 shell 片段；父进程（菜单）立即退出，片段被 init 接管
fn spawn_script(script: String) {
    if let Err(error) = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .stdin(Stdio::null())
        .spawn()
    {
        tracing::warn!(%error, "拉起截图脚本失败");
    }
}

fn capture_full(lang: Lang) {
    spawn_script(format!(
        "{HIDE_DELAY}{prefix}grim \"$file\"{after}",
        prefix = capture_prefix(),
        after = after_capture(lang)
    ));
}

fn capture_region(lang: Lang) {
    spawn_script(format!(
        "{HIDE_DELAY}{prefix}g=$(slurp) || exit 0; [ -n \"$g\" ] || exit 0; grim -g \"$g\" \"$file\"{after}",
        prefix = capture_prefix(),
        after = after_capture(lang)
    ));
}

fn capture_window(lang: Lang, x: i32, y: i32, width: i32, height: i32) {
    spawn_script(format!(
        "{HIDE_DELAY}{prefix}grim -g \"{x},{y} {width}x{height}\" \"$file\"{after}",
        prefix = capture_prefix(),
        after = after_capture(lang)
    ));
}

fn recording_state() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime.join("aos/recording.pid")
}

/// 正在录屏时返回 wf-recorder 的 pid
fn recording_pid() -> Option<i32> {
    let text = std::fs::read_to_string(recording_state()).ok()?;
    let pid: i32 = text.trim().parse().ok()?;
    PathBuf::from(format!("/proc/{pid}"))
        .exists()
        .then_some(pid)
}

fn start_recording() {
    // 外层 sh 用 exec 替换成 wf-recorder，记录下来的 pid 就是录屏进程本身
    let script = format!(
        "{HIDE_DELAY}dir=\"$HOME/Pictures/Screenshots\"; mkdir -p \"$dir\"; file=\"$dir/Recording-$(date +%Y%m%d-%H%M%S).mp4\"; exec wf-recorder -f \"$file\""
    );
    match Command::new("sh")
        .arg("-c")
        .arg(&script)
        .stdin(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            let path = recording_state();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(error) = std::fs::write(&path, child.id().to_string()) {
                tracing::warn!(%error, "写入录屏 pid 失败");
            }
            tracing::info!(pid = child.id(), "开始录屏");
        }
        Err(error) => tracing::warn!(%error, "拉起 wf-recorder 失败"),
    }
}

fn stop_recording() {
    let Some(pid) = recording_pid() else {
        let _ = std::fs::remove_file(recording_state());
        return;
    };
    // SIGINT 让 wf-recorder 正常收尾写文件
    let _ = Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status();
    let _ = std::fs::remove_file(recording_state());
    tracing::info!(pid, "停止录屏");
}

/// 按语言取文案
fn pick(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    if lang.is_en() {
        en
    } else {
        zh
    }
}

struct CaptureApp {
    selected: usize,
    ipc: Option<IpcClient>,
    /// 已发出窗口查询，等合成器回复几何
    pending_window: bool,
    status: String,
    /// 界面语言（Tick 中与 `i18n::current()` 比较以便热切换）
    lang: Lang,
}

impl CaptureApp {
    fn new() -> Self {
        Self {
            selected: 0,
            ipc: None,
            pending_window: false,
            status: String::new(),
            lang: i18n::current(),
        }
    }

    /// 语言热切换：`Super+I` 改写 locale 后下一轮生效
    fn sync_lang(&mut self, ui: &Capture) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-capture".into(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::warn!(%error, "连接合成器 IPC 失败"),
        }
    }

    fn poll_ipc(&mut self, ui: &Capture) {
        let Some(client) = self.ipc.as_mut() else {
            return;
        };
        for event in client.poll() {
            match event {
                Event::ThemeChanged { theme } => aos_shell_kit::apply_theme!(ui, &theme),
                Event::FocusedWindowGeometry {
                    x,
                    y,
                    width,
                    height,
                } => {
                    if !self.pending_window {
                        continue;
                    }
                    self.pending_window = false;
                    if width <= 0 || height <= 0 {
                        self.status = pick(
                            self.lang,
                            "没有可截图的焦点窗口",
                            "No focused window to capture",
                        )
                        .into();
                        continue;
                    }
                    tracing::info!(x, y, width, height, "截图焦点窗口");
                    capture_window(self.lang, x, y, width, height);
                    std::process::exit(0);
                }
                _ => {}
            }
        }
    }

    fn items(&self) -> Vec<CaptureItem> {
        let recording = recording_pid().is_some();
        let lang = self.lang;
        vec![
            item(
                "1",
                pick(lang, "区域截图", "Region"),
                pick(
                    lang,
                    "SLURP 选择范围 · GRIM 保存",
                    "SLURP select area · GRIM save",
                ),
            ),
            item(
                "2",
                pick(lang, "窗口截图", "Window"),
                pick(lang, "截取当前焦点窗口", "Capture focused window"),
            ),
            item(
                "3",
                pick(lang, "全屏截图", "Full screen"),
                pick(lang, "保存并复制到剪贴板", "Save and copy to clipboard"),
            ),
            if recording {
                item(
                    "4",
                    pick(lang, "停止录屏", "Stop recording"),
                    pick(
                        lang,
                        "结束 WF-RECORDER 并写入 MP4",
                        "Stop WF-RECORDER and write MP4",
                    ),
                )
            } else {
                item(
                    "4",
                    pick(lang, "开始录屏", "Start recording"),
                    pick(
                        lang,
                        "WF-RECORDER 录制当前输出",
                        "Record current output with WF-RECORDER",
                    ),
                )
            },
        ]
    }

    fn render(&self, ui: &Capture) {
        ui.set_items(ModelRc::new(VecModel::from(self.items())));
        ui.set_selected(self.selected as i32);
        ui.set_status(self.status.as_str().into());
    }

    fn activate(&mut self) {
        match self.selected {
            0 => {
                capture_region(self.lang);
                std::process::exit(0);
            }
            1 => {
                self.ensure_ipc();
                self.pending_window = true;
                self.status = pick(self.lang, "读取窗口位置…", "Reading window geometry…").into();
                match self.ipc.as_mut() {
                    Some(client) => {
                        if let Err(error) = client.send(&Request::QueryFocusedWindow) {
                            tracing::warn!(%error, "查询焦点窗口失败");
                            self.pending_window = false;
                            self.status =
                                pick(self.lang, "无法连接合成器", "Cannot connect to compositor")
                                    .into();
                        }
                    }
                    None => {
                        self.pending_window = false;
                        self.status =
                            pick(self.lang, "无法连接合成器", "Cannot connect to compositor")
                                .into();
                    }
                }
            }
            2 => {
                capture_full(self.lang);
                std::process::exit(0);
            }
            3 => {
                if recording_pid().is_some() {
                    stop_recording();
                } else {
                    start_recording();
                }
                std::process::exit(0);
            }
            _ => {}
        }
    }

    fn on_key(
        &mut self,
        ui: &Capture,
        keysym: Keysym,
        text: Option<String>,
        modifiers: Modifiers,
    ) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Up => {
                self.selected = (self.selected + ITEM_COUNT - 1) % ITEM_COUNT;
            }
            Keysym::Down => {
                self.selected = (self.selected + 1) % ITEM_COUNT;
            }
            Keysym::Return | Keysym::KP_Enter => self.activate(),
            _ => {
                if modifiers.ctrl || modifiers.logo || modifiers.alt {
                    return ShellAction::Continue;
                }
                match text.as_deref() {
                    Some("1") => {
                        self.selected = 0;
                        self.activate();
                    }
                    Some("2") => {
                        self.selected = 1;
                        self.activate();
                    }
                    Some("3") => {
                        self.selected = 2;
                        self.activate();
                    }
                    Some("4") => {
                        self.selected = 3;
                        self.activate();
                    }
                    _ => {}
                }
            }
        }
        self.render(ui);
        ShellAction::Continue
    }
}

fn item(key: &str, label: &str, detail: &str) -> CaptureItem {
    CaptureItem {
        key: key.into(),
        label: label.into(),
        detail: detail.into(),
    }
}

impl ShellApp for CaptureApp {
    type Ui = Capture;

    fn build_ui() -> Capture {
        let ui = Capture::new().expect("创建截图 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-capture"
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

    fn on_event(&mut self, ui: &Capture, event: ShellEvent) -> ShellAction {
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => self.on_key(ui, keysym, text, modifiers),
            ShellEvent::Tick => {
                self.sync_lang(ui);
                self.ensure_ipc();
                self.poll_ipc(ui);
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Configure { .. } => {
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

    if std::env::args().any(|arg| arg == "--full") {
        capture_full(i18n::current());
        return Ok(());
    }

    let mut app = CaptureApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
