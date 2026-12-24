//! AOS 严格链图形桌面（aos-desktop）
//!
//! 纯软件渲染直写 `/dev/fb0`（efifb，32bpp）+ `/dev/tty1`（KD_GRAPHICS 互斥）+
//! `/dev/input/event*`（evdev 键盘，EVIOCGRAB 独占）；数据来自严格链既有账本与 IPC
//! （aos-ipc → aos-agent-chat）。不引入 Wayland/X11/Slint 运行时、不新增 rootfs 系统库、
//! 不读系统字体文件（字形图集编译期内嵌 `assets/atlas.bin`）。
//!
//! 用法：
//!   aos-desktop                                   # 正常运行（systemd 拉起，tty1）
//!   aos-desktop --dump out.ppm [--size WxH] [--rot DEG] [--t SEC] [--panel]
//!                                                 # 无头渲染一帧写 P6 PPM 后退出（默认 2560x1600、rot=0、t=0）
//!                                                 # --rot 指定自转角（度，可小数）；--t 指定动画时间（秒）
//!                                                 # --panel 强制展开居中面板（G4 起默认收起）
//!                                                 # 固定 --rot/--t/--panel 时输出逐字节可复现（逐帧渲染动画预览）
//!
//! 环境变量（全部有默认值，便于单测/门禁隔离）：
//!   AOS_DESKTOP_FB=/dev/fb0  AOS_DESKTOP_TTY=/dev/tty1  AOS_DESKTOP_INPUT=（空=自动扫描）
//!   AOS_GOALD_STATE_DIR=/var/lib/aos/goal  AOS_STATE_DIR=/var/lib/aos
//!   AOS_DESKTOP_STATUS=/run/aos/desktop-status.txt  AOS_DESKTOP_SNAPSHOT=/run/aos/desktop-snap.ppm
//!   XDG_RUNTIME_DIR（IPC socket）
//!
//! 信号：SIGTERM/SIGINT → 退出并恢复 KD_TEXT + 释放 grab；SIGUSR1 → 最近一帧写 PPM 快照并置 snap=1。

mod atlas;
mod canvas;
mod fb;
mod font;
mod input;
mod mobius;
mod state;
mod streams;
mod theme;
mod views;
mod world;
mod world_data;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use canvas::write_atomic;
use font::FontSet;
use state::{Action, UiState};
use views::{render_and_measure, Layout};

static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
static SNAP_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_sig: libc::c_int) {
    QUIT_FLAG.store(true, Ordering::SeqCst);
}

extern "C" fn on_usr1(_sig: libc::c_int) {
    SNAP_FLAG.store(true, Ordering::SeqCst);
}

fn install_signals() {
    unsafe {
        libc::signal(libc::SIGTERM, on_term as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_term as libc::sighandler_t);
        libc::signal(libc::SIGUSR1, on_usr1 as libc::sighandler_t);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

fn env_str(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

fn goal_dir() -> PathBuf {
    PathBuf::from(env_str("AOS_GOALD_STATE_DIR", "/var/lib/aos/goal"))
}

fn state_dir() -> PathBuf {
    PathBuf::from(env_str("AOS_STATE_DIR", "/var/lib/aos"))
}

fn status_path() -> PathBuf {
    PathBuf::from(env_str("AOS_DESKTOP_STATUS", "/run/aos/desktop-status.txt"))
}

fn snapshot_path() -> PathBuf {
    PathBuf::from(env_str("AOS_DESKTOP_SNAPSHOT", "/run/aos/desktop-snap.ppm"))
}

fn parse_size(s: &str) -> Result<(usize, usize), String> {
    let lower = s.to_lowercase();
    let (w, h) = lower
        .split_once('x')
        .ok_or_else(|| format!("--size 需要 WxH，收到: {s}"))?;
    let w: usize = w.parse().map_err(|_| format!("--size 宽度非法: {s}"))?;
    let h: usize = h.parse().map_err(|_| format!("--size 高度非法: {s}"))?;
    if w < 320 || h < 240 || w > 16384 || h > 16384 {
        return Err(format!("--size 超出范围 [320x240, 16384x16384]: {s}"));
    }
    Ok((w, h))
}

fn usage() {
    println!(
        "usage:\n  aos-desktop                              run on /dev/fb0 + /dev/tty1 + evdev keyboard\n  aos-desktop --dump <out.ppm> [--size WxH] [--rot DEG] [--t SEC] [--panel]  headless render one frame (default 2560x1600, rot 0, t 0, panel hidden)\n  aos-desktop --help"
    );
}

/// 解析 `--t SEC`（动画时间，秒）：有限且 >= 0
fn parse_t(s: &str) -> Result<f64, String> {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => Ok(v),
        _ => Err(format!("--t 时间无效（需有限且 >= 0 的秒数）: {s}")),
    }
}

fn now_epoch() -> i64 {
    state::now_epoch()
}

/// 无头渲染一帧写 P6 PPM（读当前状态目录/环境变量）。
/// `panel=false` 为 G4 默认（居中面板收起，只有世界地图 + 粒子环 + 知识粒子流）；
/// `panel=true`（CLI `--panel`）强制展开面板，等价于 G3 的可见面板状态。
fn run_dump(out_path: &str, w: usize, h: usize, rot_deg: f32, t: f64, panel: bool, font: &FontSet) -> i32 {
    let gdir = goal_dir();
    let sdir = state_dir();
    // `--dump` 默认 rot=0、t=0、panel=false（可复现的一帧）；`--rot DEG` / `--t SEC` / `--panel` 可覆盖
    let data = state::load_data(&gdir, &sdir);
    let mut ui = UiState::new(w, h, data, now_epoch());
    ui.rot_yaw = rot_deg.to_radians();
    ui.anim_t = t;
    ui.panel_open = panel;
    ui.agent_state = state::AgentState::Offline;
    let canvas = render_and_measure(&mut ui, font);
    let ppm = canvas.to_ppm();
    let path = Path::new(out_path);
    if let Err(e) = write_atomic(path, &ppm) {
        eprintln!("aos-desktop: write {out_path} failed: {e}");
        return 1;
    }
    println!(
        "{}",
        dump_line(
            out_path,
            canvas.w,
            canvas.h,
            rot_deg,
            t,
            panel,
            ui.frame.nonblack_pct,
            ui.frame.amber_px,
            ppm.len()
        )
    );
    let _ = io_flush();
    0
}

/// `DESKTOP_DUMP` 单行（`panel=0|1` 紧跟 `t=`；其余字段顺序与 G3 一致）
#[allow(clippy::too_many_arguments)]
fn dump_line(
    path: &str,
    w: usize,
    h: usize,
    rot_deg: f32,
    t: f64,
    panel: bool,
    nonblack_pct: u32,
    amber_px: u64,
    bytes: usize,
) -> String {
    format!(
        "DESKTOP_DUMP path={} w={} h={} rot_deg={} t={} panel={} nonblack_pct={} amber_px={} bytes={}",
        path,
        w,
        h,
        rot_deg,
        t,
        if panel { 1 } else { 0 },
        nonblack_pct,
        amber_px,
        bytes
    )
}

fn io_flush() -> std::io::Result<()> {
    std::io::stdout().flush()
}

fn write_status(path: &Path, ui: &UiState) {
    if let Err(e) = write_atomic(path, ui.status_line().as_bytes()) {
        eprintln!("aos-desktop: write status {} failed: {e}", path.display());
    }
}

fn connect_ipc() -> Option<IpcClient> {
    let sock = aos_ipc::default_socket_path();
    let mut client = IpcClient::connect(&sock).ok()?;
    if let Err(e) = client.send(&Request::Subscribe {
        name: "aos-desktop".to_string(),
    }) {
        eprintln!("aos-desktop: subscribe failed: {e}");
        return None;
    }
    // 请求一次模型身份上报（agent-chat 会回 AgentModel）
    let _ = client.send(&Request::AgentModelQuery);
    Some(client)
}

fn dump_status_failclosed(path: &Path, reason: &str) -> i32 {
    eprintln!("aos-desktop: {reason}");
    let line = format!(
        "DESKTOP_STATUS view=result msgs=0 input_len=0 model=none state=offline w=0 h=0 nonblack_pct=0 amber_px=0 snap=0 know_exp=0 know_skills=0 know_skills_ok=0 caps_total=0 caps_avail=0 caps_leases=0 goals=0 ledger=0 rot_deg=0 t={}",
        now_epoch()
    );
    let _ = write_atomic(path, line.as_bytes());
    1
}

/// 正常运行模式（fbdev + tty1 + evdev + IPC）
fn run_desktop(font: &FontSet) -> i32 {
    let status_p = status_path();
    let snap_p = snapshot_path();

    // panic hook：尽力恢复 KD_TEXT 与释放 EVIOCGRAB
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        fb::emergency_restore();
        prev_hook(info);
    }));

    install_signals();

    let fb_path = env_str("AOS_DESKTOP_FB", "/dev/fb0");
    let mut framebuffer = match fb::Framebuffer::open(&fb_path) {
        Ok(f) => f,
        Err(e) => return dump_status_failclosed(&status_p, &e),
    };
    let w = framebuffer.info.w;
    let h = framebuffer.info.h;
    eprintln!(
        "aos-desktop: fb {fb_path} {}x{} stride={} bpp={}",
        w, h, framebuffer.info.stride, framebuffer.info.bpp
    );

    // tty1：切 KD_GRAPHICS（与 fbcon 互斥）；失败仅告警（无 tty 的环境仍可渲染）
    let tty_path = env_str("AOS_DESKTOP_TTY", "/dev/tty1");
    let mut tty = match fb::TtyMode::open(&tty_path) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("aos-desktop: warn: {e}");
            None
        }
    };
    if let Some(t) = tty.as_mut() {
        if let Err(e) = t.set_graphics() {
            eprintln!("aos-desktop: warn: {e}");
        }
    }

    // 输入设备
    let input_env = env_str("AOS_DESKTOP_INPUT", "");
    let input_paths: Vec<PathBuf> = if input_env.is_empty() {
        input::scan_event_devices()
    } else {
        input_env
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect()
    };
    let mut input_reader = input::InputReader::open(&input_paths);
    let dev_paths = input_reader.device_paths();
    if input_reader.is_empty() {
        eprintln!("aos-desktop: warn: no evdev keyboard found (looked at {input_paths:?})");
    } else {
        eprintln!("aos-desktop: input devices: {dev_paths:?}");
    }
    input_reader.grab_all();

    // IPC（aos-agent-chat）
    let mut ipc = connect_ipc();
    if ipc.is_none() {
        eprintln!("aos-desktop: IPC not connected yet (will retry)");
    }

    // 初始数据（notify.jsonl 既有条目作为基线，不重放进结果流）
    let gdir = goal_dir();
    let sdir = state_dir();
    let data = state::load_data(&gdir, &sdir);
    let mut ui = UiState::new(w, h, data, now_epoch());
    if ipc.is_some() {
        ui.on_ipc_connected();
    } else {
        ui.on_ipc_disconnected();
    }

    let mut last_canvas: Option<canvas::Canvas> = None;
    let mut dirty = true;
    let mut status_dirty = true;
    let mut last_render = Instant::now() - Duration::from_secs(2);
    let mut last_status_sec: i64 = 0;
    let mut last_data_sec: i64 = 0;
    let mut next_ipc_try = Instant::now() + Duration::from_secs(2);
    let mut quit = false;
    // 莫比斯环自转 + 知识粒子流动画：按真实时间连续推进 yaw（OMEGA rad/s）与 anim_t（秒）；
    // yaw 不再量化到整度，每帧（≤30fps）只要角度或动画时间有微小变化就重绘，
    // 避免 1° 一跳到约 14fps 的阶梯感，并让粒子流/到达微光/地图呼吸连续运动。
    let anim_start = Instant::now();
    let mut last_yaw: f32 = ui.rot_yaw;

    while !quit {
        if QUIT_FLAG.load(Ordering::SeqCst) {
            break;
        }
        let now = now_epoch();
        ui.now = now;

        // 动画：yaw = OMEGA * elapsed（f64 秒，避免长时间累积误差），归一化到 [0, 2π)
        {
            let elapsed = anim_start.elapsed().as_secs_f64();
            let two_pi = std::f64::consts::TAU;
            let yaw = ((elapsed * mobius::OMEGA as f64) % two_pi) as f32;
            if (yaw - last_yaw).abs() > 1e-5 || (elapsed - ui.anim_t).abs() > 1e-4 {
                ui.rot_yaw = yaw;
                ui.anim_t = elapsed;
                last_yaw = yaw;
                dirty = true;
                status_dirty = true;
            }
        }

        // SIGUSR1：最近一帧写 P6 PPM 快照（原子重写）并置 snap=1
        if SNAP_FLAG.swap(false, Ordering::SeqCst) {
            if last_canvas.is_none() {
                let c = render_and_measure(&mut ui, font);
                framebuffer.write_frame(&c);
                last_canvas = Some(c);
            }
            if let Some(c) = &last_canvas {
                match write_atomic(&snap_p, &c.to_ppm()) {
                    Ok(_) => {
                        ui.snap = true;
                        eprintln!("aos-desktop: snapshot written {} ({}x{})", snap_p.display(), c.w, c.h);
                    }
                    Err(e) => eprintln!("aos-desktop: snapshot {} failed: {e}", snap_p.display()),
                }
            }
            dirty = true;
            status_dirty = true;
        }

        // 键盘事件
        let keys = input_reader.poll_keys();
        for key in keys {
            match ui.handle_key(key) {
                Action::None => {
                    dirty = true;
                    status_dirty = true;
                }
                Action::Quit => {
                    quit = true;
                    break;
                }
                Action::Send(text) => {
                    dirty = true;
                    status_dirty = true;
                    if let Some(client) = ipc.as_mut() {
                        match client.send(&Request::AgentPrompt { text }) {
                            Ok(_) => ui.on_prompt_sent(),
                            Err(e) => {
                                ui.on_prompt_failed(&format!("send failed: {e}"));
                                ipc = None;
                                ui.on_ipc_disconnected();
                            }
                        }
                    } else {
                        ui.on_prompt_failed("agent runtime not connected");
                    }
                }
            }
        }
        if quit {
            break;
        }

        // IPC 事件
        if let Some(client) = ipc.as_mut() {
            let events = client.poll();
            for ev in events {
                match ev {
                    Event::AgentReply { text } => {
                        ui.on_reply(&text, now);
                        dirty = true;
                        status_dirty = true;
                    }
                    Event::AgentModel {
                        provider,
                        model,
                        state,
                        ..
                    } => {
                        ui.on_model(&provider, &model, &state);
                        dirty = true;
                        status_dirty = true;
                    }
                    Event::AgentStatus { state, .. } => {
                        ui.on_status(&state);
                    }
                    _ => {}
                }
            }
        } else if Instant::now() >= next_ipc_try {
            next_ipc_try = Instant::now() + Duration::from_secs(2);
            if let Some(client) = connect_ipc() {
                ipc = Some(client);
                ui.on_ipc_connected();
                dirty = true;
                status_dirty = true;
                eprintln!("aos-desktop: IPC connected");
            } else if ui.agent_state != state::AgentState::Offline {
                ui.on_ipc_disconnected();
                dirty = true;
                status_dirty = true;
            }
        }

        // 数据刷新：账本/状态文件 1s 一次
        if now != last_data_sec {
            last_data_sec = now;
            let before = state::data_fingerprint(&ui.data);
            let fresh = state::load_data(&gdir, &sdir);
            ui.data.notifications = fresh.notifications;
            ui.data.rules = fresh.rules;
            ui.data.leases = fresh.leases;
            ui.data.grants = fresh.grants;
            ui.data.manifest_total = fresh.manifest_total;
            ui.data.manifest_available = fresh.manifest_available;
            ui.data.manifest = fresh.manifest;
            ui.data.experiences = fresh.experiences;
            ui.data.skills = fresh.skills;
            ui.data.skills_approved = fresh.skills_approved;
            ui.data.ledger_rows = fresh.ledger_rows;
            // notify.jsonl 新增条目 → 作为 Aos 结果追加（游标 + 去重，基线不重放）
            let notified = ui.sync_notifications();
            if notified || state::data_fingerprint(&ui.data) != before {
                dirty = true;
                status_dirty = true;
            }
        }

        // 重绘：30fps 上限（16ms），状态变化或 1s tick（时钟）触发
        let due = dirty || last_render.elapsed() >= Duration::from_millis(1000);
        if due && last_render.elapsed() >= Duration::from_millis(16) {
            let c = render_and_measure(&mut ui, font);
            framebuffer.write_frame(&c);
            last_canvas = Some(c);
            last_render = Instant::now();
            dirty = false;
            status_dirty = true;
        }

        // 状态文件：状态变化或 ≥1s 一次（原子重写）
        if status_dirty || now != last_status_sec {
            write_status(&status_p, &ui);
            last_status_sec = now;
            status_dirty = false;
        }

        std::thread::sleep(Duration::from_millis(16));
    }

    // 收尾：释放 grab + 恢复 KD_TEXT（Drop 也会兜底）+ 写最终状态
    input_reader.ungrab_all();
    if let Some(t) = tty.as_mut() {
        t.set_text();
    }
    write_status(&status_p, &ui);
    let _ = io_flush();
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut dump_out: Option<String> = None;
    let mut size = (2560usize, 1600usize);
    let mut dump_rot: f32 = 0.0;
    let mut dump_t: f64 = 0.0;
    let mut dump_panel = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dump" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("aos-desktop: --dump 需要输出路径");
                    std::process::exit(2);
                }
                dump_out = Some(args[i].clone());
            }
            "--size" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("aos-desktop: --size 需要 WxH");
                    std::process::exit(2);
                }
                match parse_size(&args[i]) {
                    Ok(s) => size = s,
                    Err(e) => {
                        eprintln!("aos-desktop: {e}");
                        std::process::exit(2);
                    }
                }
            }
            "--rot" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("aos-desktop: --rot 需要角度（度）");
                    std::process::exit(2);
                }
                match args[i].parse::<f32>() {
                    Ok(v) if v.is_finite() => dump_rot = v,
                    _ => {
                        eprintln!("aos-desktop: --rot 角度无效: {}", args[i]);
                        std::process::exit(2);
                    }
                }
            }
            "--t" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("aos-desktop: --t 需要动画时间（秒）");
                    std::process::exit(2);
                }
                match parse_t(&args[i]) {
                    Ok(v) => dump_t = v,
                    Err(e) => {
                        eprintln!("aos-desktop: {e}");
                        std::process::exit(2);
                    }
                }
            }
            "--panel" => {
                // G4：--dump 默认收起居中面板；`--panel` 强制展开（布尔开关，无参数）
                dump_panel = true;
            }
            "--help" | "-h" => {
                usage();
                return;
            }
            other => {
                eprintln!("aos-desktop: unknown argument {other}");
                usage();
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let font = FontSet::embedded();
    if font.faces.is_empty() {
        eprintln!("aos-desktop: embedded font atlas invalid (build accident)");
        std::process::exit(2);
    }

    let code = match dump_out {
        Some(out) => run_dump(&out, size.0, size.1, dump_rot, dump_t, dump_panel, font),
        None => run_desktop(font),
    };
    std::process::exit(code);
}

/// 供单测/调试：布局参数（与 views 同源）
#[allow(dead_code)]
fn layout_for(w: usize, h: usize, font: &FontSet) -> Layout {
    views::compute_layout(w, h, font)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_accepts_wxh_and_rejects_garbage() {
        assert_eq!(parse_size("2560x1600").unwrap(), (2560, 1600));
        assert_eq!(parse_size("1024X768").unwrap(), (1024, 768));
        assert!(parse_size("1024").is_err());
        assert!(parse_size("abcxdef").is_err());
        assert!(parse_size("10x10").is_err());
    }

    #[test]
    fn dump_writes_ppm_with_stats_for_both_sizes() {
        let font = FontSet::embedded();
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (w, h) in [(2560usize, 1600usize), (1024, 768)] {
            let out = dir.join(format!("frame-{w}x{h}.ppm"));
            let out_s = out.display().to_string();
            let rc = run_dump(&out_s, w, h, 0.0, 0.0, false, font);
            assert_eq!(rc, 0, "run_dump 应返回 0");
            let data = std::fs::read(&out).unwrap();
            let header = format!("P6\n{w} {h}\n255\n");
            assert!(data.starts_with(header.as_bytes()));
            assert_eq!(data.len(), header.len() + w * h * 3);
            // 解析像素统计：非黑比例 ≥1%、amber >0
            let px = &data[header.len()..];
            let mut nonblack = 0u64;
            let mut amber = 0u64;
            let bg = theme::BG;
            let acc = theme::ACCENT;
            for chunk in px.chunks_exact(3) {
                let (r, g, b) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32);
                if (r - bg[0] as i32).abs() > 4 || (g - bg[1] as i32).abs() > 4 || (b - bg[2] as i32).abs() > 4 {
                    nonblack += 1;
                }
                if (r - acc[0] as i32).abs() <= 24 && (g - acc[1] as i32).abs() <= 24 && (b - acc[2] as i32).abs() <= 24 {
                    amber += 1;
                }
            }
            let total = (w * h) as u64;
            let pct = (nonblack * 100 + total / 2) / total;
            assert!(pct >= 1, "{w}x{h} nonblack_pct={pct}");
            assert!(amber > 0, "{w}x{h} amber_px 应 >0");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_t_accepts_seconds_and_rejects_garbage() {
        assert_eq!(parse_t("0").unwrap(), 0.0);
        assert_eq!(parse_t("2.0").unwrap(), 2.0);
        assert_eq!(parse_t("12.75").unwrap(), 12.75);
        assert!(parse_t("-1").is_err());
        assert!(parse_t("abc").is_err());
        assert!(parse_t("NaN").is_err());
        assert!(parse_t("inf").is_err());
        assert!(parse_t("").is_err());
    }

    #[test]
    fn dump_rot_and_t_are_reproducible_and_t_changes_pixels() {
        let font = FontSet::embedded();
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-t-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (640usize, 400usize);
        let a = dir.join("a.ppm");
        let b = dir.join("b.ppm");
        let c = dir.join("c.ppm");
        // 固定 --rot 40 --t 2.0：两次 dump 逐字节一致
        assert_eq!(run_dump(&a.display().to_string(), w, h, 40.0, 2.0, false, font), 0);
        assert_eq!(run_dump(&b.display().to_string(), w, h, 40.0, 2.0, false, font), 0);
        let (pa, pb) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        // 顶栏右上角时钟取自墙钟（now_epoch）；跨秒时两次运行只差在时钟像素上 →
        // 逐字节一致性断言作用于顶栏以下（世界地图 / 粒子环 / 粒子流 / 字幕带 / 输入行）。
        let header = format!("P6\n{w} {h}\n255\n").len();
        let top = header + 48 * w * 3;
        assert_eq!(&pa[top..], &pb[top..], "固定 --rot/--t 输出应逐字节可复现（顶栏以下）");
        // --t 不同：画面不同（rot 相同）
        assert_eq!(run_dump(&c.display().to_string(), w, h, 40.0, 2.7, false, font), 0);
        let pc = std::fs::read(&c).unwrap();
        assert_ne!(&pa[top..], &pc[top..], "--t 2.0 与 --t 2.7 画面应不同");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dump_panel_flag_changes_pixels_and_dump_line_reports_panel() {
        let font = FontSet::embedded();
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-panel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (640usize, 400usize);
        let hidden_a = dir.join("hidden-a.ppm");
        let hidden_b = dir.join("hidden-b.ppm");
        let shown = dir.join("shown.ppm");
        // 默认（panel=false）：两次逐字节一致
        assert_eq!(run_dump(&hidden_a.display().to_string(), w, h, 40.0, 2.0, false, font), 0);
        assert_eq!(run_dump(&hidden_b.display().to_string(), w, h, 40.0, 2.0, false, font), 0);
        let pa = std::fs::read(&hidden_a).unwrap();
        let pb = std::fs::read(&hidden_b).unwrap();
        // 顶栏右上角时钟取自墙钟（now_epoch，与 G3 相同）；跨秒时两次运行只允许时钟像素不同。
        // 顶栏以下（世界地图/粒子环/粒子流/底行输入行）必须逐字节一致。
        let header = format!("P6\n{w} {h}\n255\n").len();
        let top = header + 48 * w * 3;
        assert_eq!(&pa[top..], &pb[top..], "默认 --dump（面板收起）应逐字节可复现（顶栏以下）");
        // --panel：与默认不同
        assert_eq!(run_dump(&shown.display().to_string(), w, h, 40.0, 2.0, true, font), 0);
        let ps = std::fs::read(&shown).unwrap();
        assert_ne!(&pa[top..], &ps[top..], "--panel 与默认（收起）画面应不同");
        // DESKTOP_DUMP 行：panel=0|1 紧跟 t=
        let l0 = dump_line("/tmp/x.ppm", w, h, 40.0, 2.0, false, 29, 3082, 3072016);
        assert!(l0.starts_with("DESKTOP_DUMP path=/tmp/x.ppm w=640 h=400 rot_deg=40 t=2 panel=0 nonblack_pct=29 amber_px=3082 bytes=3072016"), "{l0}");
        let l1 = dump_line("/tmp/x.ppm", w, h, 40.0, 2.0, true, 29, 3082, 3072016);
        assert!(l1.contains(" t=2 panel=1 "), "{l1}");
        assert_eq!(l0.matches('=').count(), l1.matches('=').count(), "两种状态字段数一致");
        assert_eq!(l0.matches('=').count(), 9, "DESKTOP_DUMP 字段数固定（path/w/h/rot/t/panel/nonblack_pct/amber_px/bytes）");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_defaults_and_overrides() {
        // 默认值不依赖环境（仅在未设置时生效）
        assert!(!goal_dir().as_os_str().is_empty());
        assert!(!state_dir().as_os_str().is_empty());
        assert!(!status_path().as_os_str().is_empty());
        assert!(!snapshot_path().as_os_str().is_empty());
    }

    #[test]
    fn layout_helper_matches_views() {
        let font = FontSet::embedded();
        let l = layout_for(2560, 1600, font);
        assert_eq!(l.w, 2560);
        assert_eq!(l.h, 1600);
        assert!(l.panel.w > 160 && l.panel.h > 160);
        assert!(l.panel.inside_canvas(2560, 1600));
        // 没有顶栏页签/右坞卡/平铺面板：环心在画面中线略偏上，环半径为 h/1600 缩放
        assert_eq!(l.ring_cx, 1280.0);
        assert!((l.ring_r - 832.0).abs() < 0.01);
        let small = layout_for(1024, 768, font);
        assert!(small.panel.inside_canvas(1024, 768));
        assert!(small.panel.bottom() <= small.input.y);
    }
}
