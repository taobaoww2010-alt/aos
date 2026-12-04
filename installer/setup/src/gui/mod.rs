//! Slint 图形向导（仅 Linux，DRM/KMS 软件渲染）。
//!
//! 与 TUI 共用 [`crate::wizard`] 状态机与 [`crate::engine`] 执行引擎；
//! 退出码 3 = 图形后端不可用（无 DRM/权限不足），由 main 回退 TUI（v1 约定）。
//!
//! 注意：本模块只在 Linux 目标上编译，macOS 开发机通过 cargo check/test 覆盖不到，
//! Slint 用内联 slint! 宏（无 build.rs），界面为鼠标驱动（KMS 环境无窗口管理器）。

use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use slint::{ModelRc, SharedString, VecModel};

use crate::engine::{Engine, EngineEvent, ProcessExecutor, RunOptions, STEPS};
use crate::probe::{self, SystemProbe};
use crate::screen;
use crate::tui::render_disk_map;
use crate::wizard::{RowKind, TABS, Wizard};

slint::include_modules!();

/// 串口日志：KMS 起不来时用来定位后端问题（v1 做法）
fn serial(msg: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("/dev/ttyS0") {
        let _ = writeln!(f, "{msg}");
    }
}

fn log_to_file(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("/run/aos-setup/install.log") {
        let _ = writeln!(f, "{line}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepSt {
    Pending,
    Running,
    Ok,
    Skipped,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Wizard,
    Confirm,
    Installing,
    Done,
    Failed,
}

impl View {
    fn code(self) -> i32 {
        self as i32
    }
}

struct State {
    probe: Box<dyn SystemProbe>,
    wiz: Wizard,
    stage: Option<String>,
    tab: usize,
    view: View,
    error: String,
    steps: Vec<StepSt>,
    percent: u32,
    logs: Vec<String>,
    tick: usize,
    rx: Option<Receiver<EngineEvent>>,
    fin: Option<Receiver<Result<(), String>>>,
}

impl State {
    fn map_lines(&self) -> Vec<String> {
        if self.tab != 1 {
            return Vec::new();
        }
        match self.wiz.selected_disk() {
            Some(d) => match self.probe.disk_layout(&d.path) {
                Ok(layout) => render_disk_map(&layout, self.stage.as_deref().and_then(probe::part_num), 46),
                Err(e) => vec![format!("读取分区布局失败: {e}")],
            },
            None => Vec::new(),
        }
    }

    fn apply_ev(&mut self, ev: EngineEvent) {
        match ev {
            EngineEvent::StepStarted { step, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = StepSt::Running;
                }
            }
            EngineEvent::StepDone { step, skipped, percent, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = if skipped { StepSt::Skipped } else { StepSt::Ok };
                }
                self.percent = percent;
            }
            EngineEvent::StepFailed { step, error, .. } => {
                if let Some(s) = self.steps.get_mut(step) {
                    *s = StepSt::Failed;
                }
                self.error = error;
            }
            EngineEvent::Log(line) => {
                log_to_file(&line);
                self.logs.push(line);
                if self.logs.len() > 400 {
                    self.logs.remove(0);
                }
            }
        }
    }

    fn start_install(&mut self) {
        let plan = match self.wiz.build_plan(self.stage.clone()) {
            Ok(p) => p,
            Err(e) => {
                self.error = e;
                self.view = View::Wizard;
                return;
            }
        };
        self.steps = vec![StepSt::Pending; STEPS.len()];
        self.percent = 0;
        self.logs.clear();
        self.error.clear();
        let (ev_tx, ev_rx): (Sender<EngineEvent>, Receiver<EngineEvent>) = channel();
        let (fin_tx, fin_rx): (Sender<Result<(), String>>, Receiver<Result<(), String>>) = channel();
        std::thread::spawn(move || {
            let r = Engine::new(Box::new(ProcessExecutor), probe::default_probe(), RunOptions::default())
                .map_err(|e| e.to_string())
                .and_then(|mut e| e.run(&plan, &ev_tx));
            let _ = fin_tx.send(r);
        });
        self.rx = Some(ev_rx);
        self.fin = Some(fin_rx);
        self.view = View::Installing;
    }
}

fn heading(st: &State) -> String {
    match st.view {
        View::Wizard => match st.tab {
            0 => "地区设置".into(),
            1 => "选择目标磁盘".into(),
            2 => "磁盘加密".into(),
            3 => "创建账户".into(),
            4 => "网络设置".into(),
            _ => "确认安装".into(),
        },
        View::Confirm => "确认安装计划".into(),
        View::Installing => "正在安装 AOS…".into(),
        View::Done => "安装完成".into(),
        View::Failed => "安装失败".into(),
    }
}

fn push_steps(ui: &MainWindow, st: &State) {
    let items: Vec<StepItem> = STEPS
        .iter()
        .enumerate()
        .map(|(i, (_, name))| {
            let (glyph, tone) = match st.steps.get(i).copied().unwrap_or(StepSt::Pending) {
                StepSt::Pending => ("○", slint::Color::from_rgb_u8(0x56, 0x5f, 0x89)),
                StepSt::Running => {
                    let frames = ["◐", "◓", "◑", "◒"];
                    (frames[(st.tick / 2) % 4], slint::Color::from_rgb_u8(0x7D, 0xCF, 0xFF))
                }
                StepSt::Ok | StepSt::Skipped => ("●", slint::Color::from_rgb_u8(0x9E, 0xCE, 0x6A)),
                StepSt::Failed => ("✕", slint::Color::from_rgb_u8(0xF7, 0x76, 0x8E)),
            };
            StepItem { name: (*name).into(), glyph: glyph.into(), tone }
        })
        .collect();
    ui.set_steps(ModelRc::new(VecModel::from(items)));
}

fn log_tail(st: &State) -> String {
    let lines: Vec<&String> = st.logs.iter().rev().take(30).collect();
    lines.into_iter().rev().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
}

fn sync(ui: &MainWindow, st: &State) {
    ui.set_view(st.view.code());
    ui.set_tab(st.tab as i32);
    let tab_labels: Vec<SharedString> =
        TABS.iter().enumerate().map(|(i, t)| format!("{}. {}", i + 1, t).into()).collect();
    ui.set_tabs(ModelRc::new(VecModel::from(tab_labels)));
    let rows: Vec<RowItem> = st
        .wiz
        .tab_rows(st.tab, &st.map_lines())
        .into_iter()
        .map(|r| RowItem {
            label: r.label.into(),
            value: r.value.into(),
            kind: match r.kind {
                RowKind::Cycle => 0,
                RowKind::Text => 1,
                RowKind::Secret => 2,
                RowKind::Toggle => 3,
                RowKind::Static => 4,
            },
        })
        .collect();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));
    let summary: Vec<SharedString> =
        st.wiz.summary_lines().iter().map(|(k, v)| format!("{k}：{v}").into()).collect();
    ui.set_summary(ModelRc::new(VecModel::from(summary)));
    push_steps(ui, st);
    ui.set_progress(format!("{}%", st.percent).into());
    ui.set_log_text(log_tail(st).into());
    ui.set_error_text(st.error.as_str().into());
    ui.set_heading(heading(st).into());
    ui.set_note("AOS 只使用这块盘的空闲空间：新建 AOSBOOT/AOSROOT 分区、复用现有 ESP，\
                 不删除 Windows 分区，也不改动 Windows 启动项。"
        .into());
    let (pl, sl, sp, ss, hint) = match st.view {
        View::Wizard => (
            if st.tab + 1 < TABS.len() { "下一步" } else { "确认安装" },
            if st.tab == 0 { "退出" } else { "上一步" },
            true,
            true,
            "左右箭头修改选项 · 文本框回车提交".to_string(),
        ),
        View::Confirm => ("开始安装", "返回修改", true, true, String::new()),
        View::Installing => ("", "", false, false, "请勿断电或拔盘".to_string()),
        View::Done => ("立即重启", "", true, false, String::new()),
        View::Failed => (
            "继续安装（从失败步骤续跑）",
            "返回向导",
            true,
            true,
            "暂存分区未删除，重启后也会自动重入本向导".to_string(),
        ),
    };
    ui.set_primary_label(pl.into());
    ui.set_secondary_label(sl.into());
    ui.set_show_primary(sp);
    ui.set_show_secondary(ss);
    ui.set_hint(hint.into());
    if st.view == View::Done {
        ui.set_result_title("安装完成".into());
        ui.set_result_text("AOS 已写入目标磁盘并接管引导。按「立即重启」或断电重启进入 AOS。".into());
    }
}

/// GUI 入口。返回进程退出码：0 正常结束，3 图形后端不可用（回退 TUI）。
pub fn run() -> i32 {
    serial("aos-setup-gui: start");
    let scale = screen::apply_scale_factor();
    let (sw, sh) = screen::screen_size().unwrap_or((1024, 768));
    serial(&format!("aos-setup-gui: screen {sw}x{sh} scale {scale:.3}"));

    let ui = match MainWindow::new() {
        Ok(u) => u,
        Err(e) => {
            serial(&format!("aos-setup-gui: backend error: {e}"));
            eprintln!("图形后端不可用：{e}");
            return 3;
        }
    };

    let probe = probe::default_probe();
    let stage = probe.stage_device();
    let mut wiz = Wizard::new(&*probe);
    wiz.images_dir = std::env::var("AOS_IMAGES").unwrap_or_else(|_| "/images".into());
    let state = Rc::new(RefCell::new(State {
        probe,
        wiz,
        stage,
        tab: 0,
        view: View::Wizard,
        error: String::new(),
        steps: vec![StepSt::Pending; STEPS.len()],
        percent: 0,
        logs: Vec::new(),
        tick: 0,
        rx: None,
        fin: None,
    }));
    sync(&ui, &state.borrow());

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_tab_clicked(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = st.borrow_mut();
        if s.view == View::Wizard {
            s.tab = (i.max(0) as usize).min(TABS.len() - 1);
            s.error.clear();
        }
        sync(&ui, &s);
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_row_adjust(move |row, delta| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = st.borrow_mut();
        if s.view == View::Wizard {
            s.error.clear();
            let tab = s.tab; // 先取副本，避免与 s.wiz 的可变借用冲突
            s.wiz.cycle(tab, row.max(0) as usize, delta);
        }
        sync(&ui, &s);
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_row_edit(move |row, text| {
        // 实时回收输入但不重建模型（避免 TextInput 失焦）
        let _ = &weak;
        let mut s = st.borrow_mut();
        if let Some(f) = s.wiz.field_at(s.tab, row.max(0) as usize) {
            s.wiz.set_field(f, text.to_string());
        }
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_row_commit(move |row, text| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = st.borrow_mut();
        if let Some(f) = s.wiz.field_at(s.tab, row.max(0) as usize) {
            s.wiz.set_field(f, text.to_string());
        }
        s.error = s.wiz.validate().join("；");
        sync(&ui, &s);
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_primary(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = st.borrow_mut();
        match s.view {
            View::Wizard => {
                if s.tab + 1 < TABS.len() {
                    s.tab += 1;
                    s.error.clear();
                } else {
                    let errs = s.wiz.validate();
                    if errs.is_empty() {
                        s.view = View::Confirm;
                    } else {
                        s.error = errs.join("；");
                    }
                }
            }
            View::Confirm => s.start_install(),
            View::Failed => s.start_install(), // 续跑：state.json 保证幂等
            View::Done => {
                let _ = std::process::Command::new("systemctl").arg("reboot").status();
                let _ = slint::quit_event_loop();
            }
            View::Installing => {}
        }
        sync(&ui, &s);
    });

    let weak = ui.as_weak();
    let st = state.clone();
    ui.on_secondary(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = st.borrow_mut();
        match s.view {
            View::Wizard => {
                if s.tab == 0 {
                    let _ = slint::quit_event_loop();
                    return;
                }
                s.tab -= 1;
                s.error.clear();
            }
            View::Confirm => s.view = View::Wizard,
            View::Failed => {
                s.view = View::Wizard;
                s.tab = 0;
                s.error.clear();
            }
            _ => {}
        }
        sync(&ui, &s);
    });

    // 轮询引擎线程事件
    let timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let st = state.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(120), move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if s.view != View::Installing {
                return;
            }
            s.tick = s.tick.wrapping_add(1);
            let mut changed = false;
            if let Some(rx) = s.rx.take() {
                while let Ok(ev) = rx.try_recv() {
                    s.apply_ev(ev);
                    changed = true;
                }
                s.rx = Some(rx);
            }
            if let Some(fin) = s.fin.take() {
                match fin.try_recv() {
                    Ok(res) => {
                        if let Some(rx) = s.rx.take() {
                            while let Ok(ev) = rx.try_recv() {
                                s.apply_ev(ev);
                            }
                        }
                        match res {
                            Ok(()) => {
                                s.percent = 100;
                                s.view = View::Done;
                            }
                            Err(e) => {
                                if s.error.is_empty() {
                                    s.error = e;
                                }
                                s.view = View::Failed;
                            }
                        }
                        changed = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        s.error = "引擎线程异常退出".into();
                        s.view = View::Failed;
                        changed = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => s.fin = Some(fin),
                }
            }
            // 转圈动画 + 日志滚动
            push_steps(&ui, &s);
            ui.set_log_text(log_tail(&s).into());
            if changed {
                sync(&ui, &s);
            }
        });
    }

    serial("aos-setup-gui: window created, entering event loop");
    match ui.run() {
        Ok(()) => 0,
        Err(e) => {
            serial(&format!("aos-setup-gui: run error: {e}"));
            eprintln!("图形界面异常退出：{e}");
            3
        }
    }
}
