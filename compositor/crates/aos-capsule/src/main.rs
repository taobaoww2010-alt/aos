//! AOS 底部输入胶囊
//!
//! 观测台布局的主入口：底部居中的一条胶囊，回车把指令交给 Agent 副驾。
//! 只在点击时取得键盘焦点（layer OnDemand），其余时间不挡舞台上的窗口。
//!
//! 文本编辑由这里维护（光标位置、方向键、长文本跟随光标横向滚动），
//! 输入法通过 `zwp_text_input_v3` 的预编辑 / 上屏事件接入。

slint::include_modules!();

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use aos_shell_kit::theme::{
    capsule_height, capsule_input_width, float_gap, CAPSULE_ACTION, CAPSULE_GAP, CAPSULE_PAD,
    HUD_STATUS_HEIGHT,
};
use slint::ComponentHandle;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 输入框左侧留白：提示符 `›` 占 12px，文字从 28px 开始
const TEXT_INSET: f32 = 28.0;

/// 回执停留时间
const NOTE_TTL: Duration = Duration::from_secs(3);

struct CapsuleApp {
    ipc: Option<IpcClient>,
    /// 界面语言：每个事件入口比对一次 `~/.config/aos/locale`，支持热切换
    lang: Lang,
    /// 已确认的输入文本
    text: String,
    /// 光标位置（字符下标，不是字节）
    caret: usize,
    /// 输入法预编辑文本
    preedit: String,
    /// 当前模型（读自 Agent 配置文件），显示在胶囊右侧
    model: String,
    /// Agent 状态：OFFLINE / READY / BUSY / SENT / ERROR
    status: String,
    /// 一次性回执：文案、是否错误、出现时间
    note: Option<(String, bool, Instant)>,
    focused: bool,
    /// 发送按钮回调与主循环之间的通道
    tx: std::sync::mpsc::Sender<()>,
    rx: std::sync::mpsc::Receiver<()>,
    /// 文件架 / 语音 / 模型按钮的通道
    action_tx: std::sync::mpsc::Sender<CapsuleAction>,
    action_rx: std::sync::mpsc::Receiver<CapsuleAction>,
    /// 语音识别子进程与状态（0 空闲 / 1 正在听 / 2 正在识别）
    voice: Option<std::process::Child>,
    voice_at: Instant,
    voice_state: i32,
    wired: bool,
}

/// 胶囊上的附加按钮
#[derive(Clone, Copy)]
enum CapsuleAction {
    Add,
    Model,
    Talk,
}

/// 一行文本的可见窗口
struct View {
    /// 光标前的可见文本
    before: String,
    /// 光标后的可见文本
    after: String,
    /// 光标在输入区内的 x（含左侧留白）
    caret_x: f32,
    /// 预编辑文本的起始 x
    preedit_x: f32,
}

/// 等宽字体的近似宽度：ASCII 半角、CJK 全角
fn char_w(ch: char) -> f32 {
    if ch.is_ascii() {
        7.8
    } else {
        13.0
    }
}

fn text_w(text: &str) -> f32 {
    text.chars().map(char_w).sum()
}

/// 读取 Agent 配置里的当前模型（`provider/model`），失败时给空串
fn current_model() -> String {
    let path = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::PathBuf::from(dir).join("aos/opencode-engine.json"))
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config/aos/opencode-engine.json"))
        });
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        return String::new();
    };
    // 只取 "model": "provider/name" 的单行值，避免引入 JSON 依赖
    let Some(start) = text.find("\"model\"") else {
        return String::new();
    };
    let rest = &text[start + 7..];
    let Some(colon) = rest.find(':') else {
        return String::new();
    };
    let rest = &rest[colon + 1..];
    let Some(open) = rest.find('"') else {
        return String::new();
    };
    let rest = &rest[open + 1..];
    let Some(close) = rest.find('"') else {
        return String::new();
    };
    // 只显示模型名（去掉 provider 前缀），过长时截断，避免胶囊里被裁切
    let reference = &rest[..close];
    let name = reference.rsplit('/').next().unwrap_or(reference);
    if name.chars().count() > 18 {
        format!("{}…", name.chars().take(17).collect::<String>())
    } else {
        name.to_string()
    }
}

impl CapsuleApp {
    fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (action_tx, action_rx) = std::sync::mpsc::channel();
        Self {
            ipc: None,
            lang: i18n::current(),
            text: String::new(),
            caret: 0,
            preedit: String::new(),
            model: current_model(),
            status: "OFFLINE".to_string(),
            note: None,
            focused: false,
            tx,
            rx,
            action_tx,
            action_rx,
            voice: None,
            voice_at: Instant::now(),
            voice_state: 0,
            wired: false,
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-capsule".to_string(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    /// 文本区可用的像素宽度
    fn input_avail() -> f32 {
        (capsule_input_width() as f32 - TEXT_INSET - 4.0).max(48.0)
    }

    /// 按光标位置裁剪出可见文本；长文本向左滚动，保证光标始终可见
    fn view(&self) -> View {
        let chars: Vec<char> = self.text.chars().collect();
        let caret = self.caret.min(chars.len());
        let preedit_w = text_w(&self.preedit);
        let avail = Self::input_avail();

        let mut start = 0;
        let mut before_w: f32 = chars[..caret].iter().map(|ch| char_w(*ch)).sum();
        while start < caret && before_w + preedit_w + 12.0 > avail {
            before_w -= char_w(chars[start]);
            start += 1;
        }

        let mut end = caret;
        let mut rest = avail - before_w - preedit_w;
        while end < chars.len() {
            let width = char_w(chars[end]);
            if width > rest {
                break;
            }
            rest -= width;
            end += 1;
        }

        View {
            before: chars[start..caret].iter().collect(),
            after: chars[caret..end].iter().collect(),
            caret_x: TEXT_INSET + before_w + preedit_w,
            preedit_x: TEXT_INSET + before_w,
        }
    }

    /// 字符下标转字节偏移
    fn byte_at(&self, index: usize) -> usize {
        self.text
            .char_indices()
            .nth(index)
            .map(|(offset, _)| offset)
            .unwrap_or(self.text.len())
    }

    fn insert_text(&mut self, text: &str) {
        let at = self.byte_at(self.caret);
        self.text.insert_str(at, text);
        self.caret += text.chars().count();
    }

    fn backspace(&mut self) -> bool {
        if self.caret == 0 {
            return false;
        }
        let end = self.byte_at(self.caret);
        let start = self.byte_at(self.caret - 1);
        self.text.replace_range(start..end, "");
        self.caret -= 1;
        true
    }

    fn delete(&mut self) -> bool {
        let count = self.text.chars().count();
        if self.caret >= count {
            return false;
        }
        let start = self.byte_at(self.caret);
        let end = self.byte_at(self.caret + 1);
        self.text.replace_range(start..end, "");
        true
    }

    /// 从光标向左删除一个词（Ctrl+Backspace）
    fn delete_word(&mut self) -> bool {
        let chars: Vec<char> = self.text.chars().collect();
        let mut index = self.caret.min(chars.len());
        let end = index;
        while index > 0 && chars[index - 1].is_whitespace() {
            index -= 1;
        }
        while index > 0 && !chars[index - 1].is_whitespace() {
            index -= 1;
        }
        if index == end {
            return false;
        }
        let start = self.byte_at(index);
        let stop = self.byte_at(end);
        self.text.replace_range(start..stop, "");
        self.caret = index;
        true
    }

    fn move_caret(&mut self, delta: isize) {
        let count = self.text.chars().count();
        self.caret = (self.caret as isize + delta).clamp(0, count as isize) as usize;
    }

    fn hint(&self) -> &'static str {
        let en = self.lang.is_en();
        if en {
            "Type a task · Enter to send"
        } else {
            "输入指令 · 回车发给副驾"
        }
    }

    fn render(&self, ui: &Capsule) {
        let view = self.view();
        ui.set_before(view.before.as_str().into());
        ui.set_after(view.after.as_str().into());
        ui.set_preedit(self.preedit.as_str().into());
        ui.set_caret_x(view.caret_x);
        ui.set_preedit_x(view.preedit_x);
        ui.set_input_width(capsule_input_width() as f32);
        ui.set_hint(self.hint().into());
        let (note, error) = self
            .note
            .as_ref()
            .map(|(text, error, _)| (text.clone(), *error))
            .unwrap_or_default();
        ui.set_note(note.as_str().into());
        ui.set_note_error(error);
        ui.set_model(self.model.as_str().into());
        ui.set_focused(self.focused);
        ui.set_can_send(!self.text.trim().is_empty());
        ui.set_voice(self.voice_state);
        // 每次按键/上屏都立刻显示光标，不用等下一次闪烁周期
        ui.set_caret(true);
    }

    fn set_note(&mut self, text: String, error: bool) {
        self.note = Some((text, error, Instant::now()));
    }

    /// 开始一次语音输入：录音 6 秒，识别结果在 Tick 里回收
    fn start_listening(&mut self, ui: &Capsule) {
        if self.voice.is_some() {
            return;
        }
        match Command::new("/usr/libexec/aos/aos-voice")
            .arg("listen")
            .arg("6")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.voice = Some(child);
                self.voice_at = Instant::now();
                self.voice_state = 1;
            }
            Err(error) => {
                tracing::warn!(%error, "启动语音识别失败");
                self.voice_state = 0;
                self.set_note(
                    if self.lang.is_en() {
                        "Voice engine missing".to_string()
                    } else {
                        "语音引擎未安装".to_string()
                    },
                    true,
                );
            }
        }
        self.render(ui);
    }

    fn sync_lang(&mut self, ui: &Capsule) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
        self.render(ui);
    }

    fn submit(&mut self, ui: &Capsule) {
        // 输入法还在组合：回车交给输入法上屏，不提交半截拼音
        if !self.preedit.is_empty() {
            return;
        }
        let text = self.text.trim().to_string();
        if text.is_empty() {
            self.set_note(
                if self.lang.is_en() {
                    "Type a task first".to_string()
                } else {
                    "先输入要交给副驾的任务".to_string()
                },
                true,
            );
            self.render(ui);
            return;
        }
        self.ensure_ipc();
        let Some(client) = self.ipc.as_mut() else {
            self.status = "ERROR".to_string();
            self.set_note(
                if self.lang.is_en() {
                    "Compositor is offline".to_string()
                } else {
                    "合成器未连接，无法发送".to_string()
                },
                true,
            );
            self.render(ui);
            return;
        };
        match client
            .send(&Request::ShowAgentPanel)
            .and_then(|()| client.send(&Request::AgentPrompt { text }))
        {
            Ok(()) => {
                self.text.clear();
                self.caret = 0;
                self.preedit.clear();
                self.status = "SENT".to_string();
                self.set_note(
                    if self.lang.is_en() {
                        "Sent to Copilot · panel opened".to_string()
                    } else {
                        "已交给副驾 · 面板已打开".to_string()
                    },
                    false,
                );
            }
            Err(error) => {
                tracing::warn!(%error, "发送提示词失败");
                self.status = "ERROR".to_string();
                self.set_note(
                    if self.lang.is_en() {
                        "Failed to reach Copilot".to_string()
                    } else {
                        "发送失败，请稍后重试".to_string()
                    },
                    true,
                );
            }
        }
        self.render(ui);
    }

    fn on_key(
        &mut self,
        ui: &Capsule,
        keysym: Keysym,
        text: Option<String>,
        modifiers: Modifiers,
    ) -> ShellAction {
        // 输入法退出组合（例如 Ctrl+Space 切回英文）时 fcitx 未必补发空预编辑；
        // 还能收到普通按键说明组合已经结束，丢弃残留的预编辑文本。
        if !self.preedit.is_empty() {
            self.preedit.clear();
        }

        match keysym {
            // 胶囊常驻：Esc 只清空当前输入，不退出进程
            Keysym::Escape => {
                if !self.preedit.is_empty() {
                    self.preedit.clear();
                } else {
                    self.text.clear();
                    self.caret = 0;
                }
                self.render(ui);
            }
            Keysym::Return | Keysym::KP_Enter => self.submit(ui),
            Keysym::BackSpace => {
                let changed = if modifiers.ctrl {
                    self.delete_word()
                } else {
                    self.backspace()
                };
                if changed {
                    self.render(ui);
                }
            }
            Keysym::Delete => {
                if self.delete() {
                    self.render(ui);
                }
            }
            Keysym::Left => {
                if modifiers.ctrl {
                    let chars: Vec<char> = self.text.chars().collect();
                    let mut index = self.caret.min(chars.len());
                    while index > 0 && chars[index - 1].is_whitespace() {
                        index -= 1;
                    }
                    while index > 0 && !chars[index - 1].is_whitespace() {
                        index -= 1;
                    }
                    self.caret = index;
                } else {
                    self.move_caret(-1);
                }
                self.render(ui);
            }
            Keysym::Right => {
                if modifiers.ctrl {
                    let chars: Vec<char> = self.text.chars().collect();
                    let mut index = self.caret.min(chars.len());
                    while index < chars.len() && !chars[index].is_whitespace() {
                        index += 1;
                    }
                    while index < chars.len() && chars[index].is_whitespace() {
                        index += 1;
                    }
                    self.caret = index;
                } else {
                    self.move_caret(1);
                }
                self.render(ui);
            }
            Keysym::Home => {
                self.caret = 0;
                self.render(ui);
            }
            Keysym::End => {
                self.caret = self.text.chars().count();
                self.render(ui);
            }
            _ => {
                if modifiers.ctrl || modifiers.logo {
                    return ShellAction::Continue;
                }
                if let Some(text) = text {
                    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if !text.is_empty() {
                        self.insert_text(&text);
                        self.render(ui);
                    }
                }
            }
        }
        ShellAction::Continue
    }

    /// 拉取 IPC 事件，返回是否需要重绘
    fn poll_ipc(&mut self, ui: &Capsule) -> bool {
        let Some(client) = self.ipc.as_mut() else {
            return false;
        };
        let mut dirty = false;
        for event in client.poll() {
            match event {
                Event::AgentStatus { state, .. } => {
                    self.status = state;
                    dirty = true;
                }
                Event::ThemeChanged { theme } => {
                    aos_shell_kit::apply_theme!(ui, &theme);
                }
                _ => {}
            }
        }
        dirty
    }
}

impl ShellApp for CapsuleApp {
    type Ui = Capsule;

    fn build_ui() -> Capsule {
        let ui = Capsule::new().expect("创建输入胶囊 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui.set_input_width(capsule_input_width() as f32);
        ui
    }

    fn namespace() -> &'static str {
        "aos-capsule"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        // 铺满整屏：左右都锚定，宽度交给合成器拉伸
        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        (0, capsule_height() as u32)
    }

    fn margin() -> (i32, i32, i32, i32) {
        (0, 0, HUD_STATUS_HEIGHT + float_gap(), 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        // 点击胶囊才取得键盘，其余时间不拦截舞台上的按键
        KeyboardInteractivity::OnDemand
    }

    fn wants_text_input() -> bool {
        true
    }

    fn text_cursor(&self) -> Option<(i32, i32, i32, i32)> {
        let view = self.view();
        let x = CAPSULE_PAD + CAPSULE_ACTION + CAPSULE_GAP + view.caret_x as i32;
        let height = capsule_height();
        Some((x, (height - 18) / 2, 2, 18))
    }

    fn on_event(&mut self, ui: &Capsule, event: ShellEvent) -> ShellAction {
        self.sync_lang(ui);
        match event {
            ShellEvent::Key {
                keysym,
                text,
                modifiers,
            } => self.on_key(ui, keysym, text, modifiers),
            ShellEvent::Preedit(text) => {
                self.preedit = text;
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Commit(text) => {
                self.preedit.clear();
                if !text.is_empty() {
                    self.insert_text(&text);
                }
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::KeyboardFocus(focused) => {
                self.focused = focused;
                if !focused {
                    // 失焦时输入法组合作废，避免下次聚焦残留拼音
                    self.preedit.clear();
                }
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Tick => {
                self.ensure_ipc();
                if !self.wired {
                    self.wired = true;
                    let tx = self.tx.clone();
                    ui.on_send(move || {
                        let _ = tx.send(());
                    });
                    let add_tx = self.action_tx.clone();
                    ui.on_add(move || {
                        let _ = add_tx.send(CapsuleAction::Add);
                    });
                    let model_tx = self.action_tx.clone();
                    ui.on_model_pick(move || {
                        let _ = model_tx.send(CapsuleAction::Model);
                    });
                    let talk_tx = self.action_tx.clone();
                    ui.on_talk(move || {
                        let _ = talk_tx.send(CapsuleAction::Talk);
                    });
                }
                if self.rx.try_recv().is_ok() {
                    self.submit(ui);
                }
                while let Ok(action) = self.action_rx.try_recv() {
                    match action {
                        CapsuleAction::Add => {
                            self.ensure_ipc();
                            if let Some(client) = self.ipc.as_mut() {
                                let _ = client.send(&Request::ToggleFilesDrawer);
                            }
                        }
                        CapsuleAction::Model => {
                            self.model = current_model();
                            self.ensure_ipc();
                            if let Some(client) = self.ipc.as_mut() {
                                let _ = client.send(&Request::ShowAgentPanel);
                            }
                            self.render(ui);
                        }
                        CapsuleAction::Talk => {
                            self.start_listening(ui);
                        }
                    }
                }
                // 录音结束后取识别文本：直接填进输入框，回车才真正发出
                let finished = matches!(
                    self.voice.as_mut().map(std::process::Child::try_wait),
                    Some(Ok(Some(_)))
                );
                if finished {
                    if let Some(mut child) = self.voice.take() {
                        let mut out = String::new();
                        if let Some(mut stdout) = child.stdout.take() {
                            let _ = stdout.read_to_string(&mut out);
                        }
                        let text = out
                            .lines()
                            .rev()
                            .find(|line| !line.trim().is_empty())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        self.voice_state = 0;
                        if text.is_empty() {
                            self.set_note(
                                if self.lang.is_en() {
                                    "Didn't catch that".to_string()
                                } else {
                                    "没有听清，再说一次".to_string()
                                },
                                true,
                            );
                        } else {
                            self.insert_text(&text);
                            self.set_note(
                                if self.lang.is_en() {
                                    "Heard you — press Enter to send".to_string()
                                } else {
                                    "已转写，回车发送".to_string()
                                },
                                false,
                            );
                        }
                        self.render(ui);
                    }
                } else if self.voice.is_some() {
                    // 录音 6 秒，之后进入识别阶段；引擎卡住时兜底退出
                    if self.voice_state == 1 && self.voice_at.elapsed() > Duration::from_millis(6500) {
                        self.voice_state = 2;
                        self.render(ui);
                    }
                    if self.voice_at.elapsed() > Duration::from_secs(25) {
                        if let Some(mut child) = self.voice.take() {
                            let _ = child.kill();
                        }
                        self.voice_state = 0;
                        self.render(ui);
                    }
                }
                if let Some((_, _, at)) = &self.note {
                    if at.elapsed() >= NOTE_TTL {
                        self.note = None;
                        self.render(ui);
                    }
                }
                if self.poll_ipc(ui) {
                    self.render(ui);
                }
                ShellAction::Continue
            }
            ShellEvent::Configure { .. } => {
                self.render(ui);
                ShellAction::Continue
            }
            ShellEvent::Quit => ShellAction::Exit,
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

    let mut app = CapsuleApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
