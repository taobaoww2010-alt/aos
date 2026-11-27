// AOS 图形安装器：Slint + KMS 软件渲染。
// 与 TUI 共用 aos_installer::engine；退出码 3 表示图形后端不可用（由启动脚本回退到 TUI）。

slint::include_modules!();

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use aos_installer::disk;
use aos_installer::engine::{
    self, Encryption, EngineEvent, InstallMode, Options, StepState, DEFAULT_IMGREF, STEPS,
};

const LANGS: [(&str, bool); 2] = [("简体中文", true), ("English", false)];
const KEYBOARDS: [&str; 8] = ["us", "gb", "de", "fr", "es", "jp", "kr", "ru"];
const TIMEZONES: [&str; 8] = [
    "Asia/Shanghai",
    "Asia/Tokyo",
    "Asia/Singapore",
    "Europe/Berlin",
    "Europe/London",
    "America/New_York",
    "America/Los_Angeles",
    "UTC",
];
const MODES: [(&str, InstallMode); 2] = [
    ("整盘安装", InstallMode::Erase),
    ("与已有系统并存", InstallMode::Alongside),
];

struct State {
    lang: usize,
    keyboard: usize,
    tz: usize,
    disk: usize,
    mode: usize,
    enc: usize,
    user: String,
    pass: String,
    luks: String,
    disks: Vec<disk::Disk>,
    error: String,
    rx: Option<Receiver<EngineEvent>>,
    steps: [StepState; 5],
    logs: Vec<String>,
    tick: usize,
}

/// 串口日志：live 环境下无 journal 可看时用来定位图形后端问题
fn serial(msg: &str) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/dev/ttyS0")
    {
        let _ = writeln!(f, "{msg}");
    }
}

/// 安装日志落盘，失败时用户/售后可以直接取回原因
fn log_to_file(msg: &str) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/var/log/aos-install.log")
    {
        let _ = writeln!(f, "{msg}");
    }
}

fn main() -> std::process::ExitCode {
    serial("aos-installer-gui: start");
    let mut imgref = DEFAULT_IMGREF.to_string();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--imgref" {
            if let Some(v) = args.get(i + 1) {
                imgref = v.clone();
            }
            i += 1;
        }
        i += 1;
    }

    let bootstrap = engine::read_bootstrap();
    let disks: Vec<disk::Disk> = disk::list()
        .into_iter()
        .filter(|d| {
            !d.live
                || bootstrap
                    .as_ref()
                    .map(|b| b.disk == d.path)
                    .unwrap_or(false)
        })
        .collect();
    let disk_index = bootstrap
        .as_ref()
        .and_then(|b| disks.iter().position(|d| d.path == b.disk))
        .unwrap_or(0);
    let mode = if bootstrap.is_some() {
        1
    } else if disks.first().map(|d| d.partitions > 0).unwrap_or(false) {
        1
    } else {
        0
    };
    let state = Rc::new(RefCell::new(State {
        lang: 0,
        keyboard: 0,
        tz: 0,
        disk: disk_index,
        mode,
        enc: 1,
        user: "aos".to_string(),
        pass: String::new(),
        luks: String::new(),
        disks,
        error: String::new(),
        rx: None,
        steps: [StepState::Pending; 5],
        logs: Vec::new(),
        tick: 0,
    }));

    let ui = match MainWindow::new() {
        Ok(ui) => ui,
        Err(e) => {
            serial(&format!("aos-installer-gui: backend error: {e}"));
            eprintln!("图形后端不可用：{e}");
            return std::process::ExitCode::from(3);
        }
    };

    refresh(&ui, &state.borrow());
    push_steps(&ui, &state.borrow());

    {
        let weak = ui.as_weak();
        let st = state.clone();
        let locked = bootstrap.is_some();
        ui.on_row_adjust(move |row, delta| {
            let ui = weak.upgrade();
            {
                let mut s = st.borrow_mut();
                // LineEdit 双向绑定只更新到 UI 属性，调整其它行前先回收输入
                if let Some(ui) = &ui {
                    s.user = ui.get_username().to_string();
                    s.pass = ui.get_password().to_string();
                    s.luks = ui.get_luks_pass().to_string();
                }
                s.error.clear();
                match row {
                    0 => s.lang = cycle(s.lang, LANGS.len(), delta),
                    1 => s.keyboard = cycle(s.keyboard, KEYBOARDS.len(), delta),
                    2 => s.tz = cycle(s.tz, TIMEZONES.len(), delta),
                    3 => {
                        if !locked && !s.disks.is_empty() {
                            s.disk = cycle(s.disk, s.disks.len(), delta);
                            if s.current_partitions() == 0 {
                                s.mode = 0;
                            } else if s.mode == 0 {
                                s.mode = 1;
                            }
                        }
                    }
                    4 => {
                        if !locked && s.current_partitions() > 0 {
                            s.mode = cycle(s.mode, MODES.len(), delta);
                        }
                    }
                    5 => {
                        // 并存安装复用已有 ESP，加密只支持整盘
                        if s.mode == 0 {
                            s.enc = cycle(s.enc, 2, delta);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(ui) = weak.upgrade() {
                refresh(&ui, &st.borrow());
            }        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        let imgref = imgref.clone();
        let bootstrap_req = bootstrap.clone();
        ui.on_request_install(move || {
            let weak2 = weak.clone();
            let mut s = st.borrow_mut();
            if let Some(ui) = weak.upgrade() {
                s.user = ui.get_username().to_string();
                s.pass = ui.get_password().to_string();
                s.luks = ui.get_luks_pass().to_string();
            }
            if ui_page(&weak) == 0 {
                if s.user.is_empty() || !valid_user(&s.user) {
                    s.error = "用户名需小写字母开头，只能包含 a-z、0-9、_、-".to_string();
                } else if s.pass.is_empty() {
                    s.error = "请设置口令".to_string();
                } else if s.disks.is_empty() {
                    s.error = "未找到可用磁盘".to_string();
                } else if s.mode == 1 && s.current_partitions() == 0 {
                    s.error = "该磁盘没有已有系统，无法并存安装".to_string();
                } else if s.mode == 1 && !alongside_ok(&s.disks[s.disk]) {
                    s.error = "该磁盘空闲空间不足 14 GiB，无法并存安装".to_string();
                } else if s.mode == 0
                    && s.enc == 1
                    && !s.luks.is_empty()
                    && s.luks.chars().count() < 8
                {
                    s.error = "LUKS 解锁口令至少 8 位（留空则使用账户口令）".to_string();
                } else {
                    s.error.clear();
                    let text = confirm_text(&s, bootstrap_req.is_some());
                    drop(s);
                    if let Some(ui) = weak2.upgrade() {
                        ui.set_confirm_text(text.as_str().into());
                        ui.set_confirm_checked(false);
                        ui.set_page(1);
                        refresh(&ui, &st.borrow());
                    }
                    return;
                }
            } else if ui_page(&weak) == 1 {
                drop(s);
                start_install(&weak, &st, &imgref, bootstrap_req.as_ref());
                return;
            } else {
                drop(s);
                return;
            }
            drop(s);
            if let Some(ui) = weak.upgrade() {
                refresh(&ui, &st.borrow());
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_go_back(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_page(0);
            }
        });
    }

    {
        ui.on_reboot(move || {
            let _ = std::process::Command::new("systemctl").arg("reboot").status();
        });
    }

    ui.on_quit(move || {
        let _ = slint::quit_event_loop();
    });

    // 轮询安装线程事件
    let timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let st = state.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(150), move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.tick = s.tick.wrapping_add(1);
            if s.rx.is_some() {
                let mut done: Option<Result<(), String>> = None;
                let rx = s.rx.take().expect("rx");
                while let Ok(ev) = rx.try_recv() {
                    match ev {
                        EngineEvent::Step(i, state) => {
                            s.steps[i] = state;
                            if state == StepState::Failed {
                                done = Some(Err(format!("{} 失败", STEPS[i])));
                            }
                        }
                        EngineEvent::Log(line) => {
                            log_to_file(&line);
                            s.logs.push(line);
                            if s.logs.len() > 400 {
                                s.logs.remove(0);
                            }
                        }
                        EngineEvent::Failed(msg) => {
                            done = Some(Err(msg));
                        }
                    }
                }
                if done.is_none() && s.steps.iter().all(|x| *x == StepState::Ok) {
                    done = Some(Ok(()));
                }
                push_steps(&ui, &s);
                ui.set_log_text(log_tail(&s).into());
                if let Some(result) = done {
                    match result {
                        Ok(()) => {
                            ui.set_result_title("安装完成".into());
                            ui.set_result_text(
                                "AOS 已写入目标磁盘。重启后请拔出安装介质，在 UEFI 启动菜单里选择 AOS。"
                                    .into(),
                            );
                            ui.set_page(3);
                        }
                        Err(msg) => {
                            ui.set_result_title("安装失败".into());
                            ui.set_result_text(
                                format!("{msg}。详细日志在 /var/log/aos-install.log。").into(),
                            );
                            ui.set_page(4);
                        }
                    }
                } else {
                    s.rx = Some(rx);
                }
            } else if ui_page(&weak) == 2 {
                // 安装中让「运行中」的转圈动起来
                push_steps(&ui, &s);
            }
        });
    }

    serial("aos-installer-gui: window created, entering event loop");
    match ui.run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            serial(&format!("aos-installer-gui: run error: {e}"));
            eprintln!("图形界面异常退出：{e}");
            std::process::ExitCode::from(3)
        }
    }
}

impl State {
    fn current_partitions(&self) -> usize {
        self.disks.get(self.disk).map(|d| d.partitions).unwrap_or(0)
    }

    fn current_disk(&self) -> Option<&disk::Disk> {
        self.disks.get(self.disk)
    }
}

fn ui_page(weak: &slint::Weak<MainWindow>) -> i32 {
    weak.upgrade().map(|ui| ui.get_page()).unwrap_or(-1)
}

fn cycle(cur: usize, len: usize, delta: i32) -> usize {
    ((cur as i32 + delta).rem_euclid(len as i32)) as usize
}

fn valid_user(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn alongside_ok(d: &disk::Disk) -> bool {
    // 粗略门槛：磁盘至少 24 GiB 且已有分区（引擎会再按真实空闲区校验）
    d.partitions > 0 && d.size_gib >= 24.0
}

fn disk_label(st: &State) -> String {
    match st.current_disk() {
        Some(d) => format!(
            "{}   {:.0} GiB   {}{}{}",
            d.path,
            d.size_gib,
            d.model,
            if d.removable { "  [USB]" } else { "" },
            if d.partitions > 0 { "  [已有系统]" } else { "" }
        ),
        None => "未找到可用磁盘".to_string(),
    }
}

fn confirm_text(st: &State, bootstrap: bool) -> String {
    let disk = st
        .current_disk()
        .map(|d| format!("{}   {:.0} GiB   {}", d.path, d.size_gib, d.model))
        .unwrap_or_default();
    format!(
        "目标磁盘：{disk}\n安装方式：{}\n语言 / 键盘 / 时区：{} / {} / {}\n账户：{}\n磁盘加密：{}\n\n{}",
        MODES[st.mode].0,
        LANGS[st.lang].0,
        KEYBOARDS[st.keyboard],
        TIMEZONES[st.tz],
        st.user,
        if st.mode == 0 && st.enc == 1 {
            "LUKS（开机输入解锁口令）"
        } else {
            "关闭"
        },
        if bootstrap {
            "AOS 只会在 Windows 预留的空闲空间里新建分区，复用现有 ESP，不改动 Windows 分区。"
        } else if MODES[st.mode].1 == InstallMode::Alongside {
            "AOS 只会在空闲空间新建根分区，复用现有 ESP，不改动其它系统。"
        } else {
            "目标磁盘的分区表与全部数据都会被清除。"
        }
    )
}

fn log_tail(st: &State) -> String {
    let lines: Vec<&String> = st.logs.iter().rev().take(10).collect();
    lines
        .into_iter()
        .rev()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn refresh(ui: &MainWindow, st: &State) {
    ui.set_lang_index(st.lang as i32);
    ui.set_keyboard_index(st.keyboard as i32);
    ui.set_tz_index(st.tz as i32);
    ui.set_disk_index(st.disk as i32);
    ui.set_mode_index(st.mode as i32);
    ui.set_enc_index(st.enc as i32);
    ui.set_username(st.user.as_str().into());
    ui.set_password(st.pass.as_str().into());
    ui.set_luks_pass(st.luks.as_str().into());
    ui.set_disk_label(disk_label(st).as_str().into());
    ui.set_alongside_available(st.current_partitions() > 0);
    ui.set_error_text(st.error.as_str().into());
}

fn push_steps(ui: &MainWindow, st: &State) {
    let mut items = Vec::with_capacity(STEPS.len());
    for (i, name) in STEPS.iter().enumerate() {
        let (glyph, tone) = match st.steps[i] {
            StepState::Pending => ("○", slint::Color::from_rgb_u8(0x56, 0x5f, 0x89)),
            StepState::Running => {
                let frames = ["◐", "◓", "◑", "◒"];
                (
                    frames[(st.tick / 2) % 4],
                    slint::Color::from_rgb_u8(0x7d, 0xcf, 0xff),
                )
            }
            StepState::Ok => ("●", slint::Color::from_rgb_u8(0x9e, 0xce, 0x6a)),
            StepState::Failed => ("✕", slint::Color::from_rgb_u8(0xf7, 0x76, 0x8e)),
        };
        items.push(StepItem {
            name: name.to_string().into(),
            glyph: glyph.into(),
            tone,
        });
    }
    ui.set_steps(slint::ModelRc::new(slint::VecModel::from(items)));
}

fn start_install(
    weak: &slint::Weak<MainWindow>,
    st: &Rc<RefCell<State>>,
    imgref: &str,
    bootstrap: Option<&engine::Bootstrap>,
) {
    let Some(ui) = weak.upgrade() else { return };
    let mut s = st.borrow_mut();
    s.steps = [StepState::Pending; 5];
    s.logs.clear();
    s.tick = 0;
    let opts = Options {
        disk: s.current_disk().map(|d| d.path.clone()).unwrap_or_default(),
        lang_zh: LANGS[s.lang].1,
        keyboard: KEYBOARDS[s.keyboard].to_string(),
        timezone: TIMEZONES[s.tz].to_string(),
        username: s.user.clone(),
        password: s.pass.clone(),
        luks_pass: if s.enc == 1 {
            if s.luks.is_empty() { s.pass.clone() } else { s.luks.clone() }
        } else {
            String::new()
        },
        // 并存安装复用已有 ESP，加密只支持整盘
        encryption: if s.mode == 0 && s.enc == 1 {
            Encryption::Luks
        } else {
            Encryption::None
        },
        mode: MODES[s.mode].1,
        imgref: imgref.to_string(),
        free: bootstrap.map(|b| b.free),
        bootstrap: bootstrap.cloned(),
    };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        if let Err(err) = engine::install(&opts, tx.clone()) {
            let _ = tx.send(EngineEvent::Log(format!("安装失败：{err}")));
            let _ = tx.send(EngineEvent::Failed(err));
        }
    });
    s.rx = Some(rx);
    push_steps(&ui, &s);
    ui.set_log_text("".into());
    ui.set_page(2);
}
