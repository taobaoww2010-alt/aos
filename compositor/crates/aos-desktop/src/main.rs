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
mod reader;
mod state;
mod streams;
mod theme;
mod v3;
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

/// 包 H1：`:read` / `:grant` / `:release` 的外部工具与临时目录（默认值，可用 env 覆盖便于测试）
fn net_bin_path() -> String {
    env_str("AOS_NET_BIN", "/usr/bin/aos-net")
}

fn caps_bin_path() -> String {
    env_str("AOS_CAPS_BIN", "/usr/bin/aos-caps")
}

fn net_dir() -> PathBuf {
    PathBuf::from(env_str("AOS_NET_DIR", "/run/aos/net"))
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

/// `DESKTOP_DUMP` 单行（`panel=0|1` 紧跟 `t=`；其余字段顺序与 G3 一致；
/// 包 H15 末尾追加 ` reader_links=0 reader_missing=0`，与 DESKTOP_STATUS 同口径）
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
        "DESKTOP_DUMP path={} w={} h={} rot_deg={} t={} panel={} nonblack_pct={} amber_px={} bytes={} reader_links=0 reader_missing=0",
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
        "DESKTOP_STATUS view=result msgs=0 input_len=0 model=none state=offline w=0 h=0 nonblack_pct=0 amber_px=0 snap=0 know_exp=0 know_skills=0 know_skills_ok=0 caps_total=0 caps_avail=0 caps_leases=0 goals=0 ledger=0 rot_deg=0 t={} reader_page=0 reader_pages=1 reader_chars=0 reader_cjk=0 reader_links=0 reader_missing=0",
        now_epoch()
    );
    let _ = write_atomic(path, line.as_bytes());
    1
}

// ===== 包 H1：`:read` / `:grant` / `:release` 异步子进程 =====

/// 子进程类型（决定完成后如何把输出写回 UI）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Read,
    /// 包 H15：`aos-net read --query <text>`（NL → 搜索 URL → 取数）
    Ask,
    /// 包 H15：`:follow <n>` → 用 `last.links` 第 n 条调 `aos-net read --url`
    Follow,
    Grant,
    Release,
}

impl JobKind {
    /// 取数失败 note 的命令前缀（`:read` → READ、`:ask` → ASK、`:follow` → FOLLOW）
    fn prefix(self) -> &'static str {
        match self {
            JobKind::Ask => "ASK",
            JobKind::Follow => "FOLLOW",
            JobKind::Read | JobKind::Grant | JobKind::Release => "READ",
        }
    }

    fn is_net(self) -> bool {
        matches!(self, JobKind::Read | JobKind::Ask | JobKind::Follow)
    }
}

/// `:follow` 链接表取条失败原因（0 行 → NO LINKS；n 超出行数 → BAD INDEX）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowErr {
    NoLinks,
    BadIndex,
}

/// 从 `<net>/last.links` 文本（每行 `"<1-based idx>\t<url>"`）取第 `n` 条（1-based）。
/// 空/全空白 → `NoLinks`；`n == 0` 或 `n > 行数` → `BadIndex`。
fn follow_pick(links_text: &str, n: usize) -> Result<String, FollowErr> {
    let urls: Vec<&str> = links_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let l = l.trim_end_matches('\r');
            let u = match l.split_once('\t') {
                Some((_, u)) => u,
                None => l,
            };
            let u = u.trim();
            if u.is_empty() {
                None
            } else {
                Some(u)
            }
        })
        .collect();
    if urls.is_empty() {
        return Err(FollowErr::NoLinks);
    }
    match n.checked_sub(1).and_then(|i| urls.get(i)) {
        Some(u) => Ok((*u).to_string()),
        None => Err(FollowErr::BadIndex),
    }
}

/// 一个在跑的子进程：stdout/stderr 重定向到文件（不阻塞主循环），`try_wait` 非阻塞轮询回收
struct DeskJob {
    kind: JobKind,
    child: std::process::Child,
}

/// 从 `NET_*` / `CAP_*` 键值行取字段（优先 `NET_READ`/`NET_FETCH` 行；匹配 ` key=` 或行首 `key=`）
fn net_field(text: &str, key: &str) -> Option<String> {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_by_key(|l| if l.starts_with("NET_READ") || l.starts_with("NET_FETCH") { 0 } else { 1 });
    for line in lines {
        let line = line.trim_end().trim_start();
        for pat in [format!(" {key}="), format!("{key}=")] {
            let mut idx = 0usize;
            let mut found: Option<String> = None;
            while idx < line.len() {
                let Some(p) = line[idx..].find(&pat) else { break };
                let s = idx + p + pat.len();
                let e = line[s..].find(char::is_whitespace).map(|x| s + x).unwrap_or(line.len());
                if e > s {
                    found = Some(line[s..e].to_string());
                }
                idx = s;
            }
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

fn read_limited(path: &Path, max: usize) -> String {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = f.take(max as u64).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// 启动 `aos-net read --url <url> --actor desktop --rule web --out <net>/last.out --links-out <net>/last.links`
/// （stderr → last.err）
fn spawn_read(url: &str, gdir: &Path, ndir: &Path) -> Result<DeskJob, String> {
    spawn_net_read(&net_bin_path(), url, gdir, ndir, JobKind::Read)
}

/// 包 H15 取数公用：`:read`（kind=Read）与 `:follow <n>`（kind=Follow）都走 `aos-net read --url <url>`，
/// 同时 `--links-out <net>/last.links` 落盘本页链接表；spawn 前先删旧 `last.links`（防残留）。
/// 诊断：把本次实际请求的 URL 原文（trim 后、无换行）落盘到 `<net>/last.url`（写失败忽略，不影响取数）。
fn spawn_net_read(bin: &str, url: &str, gdir: &Path, ndir: &Path, kind: JobKind) -> Result<DeskJob, String> {
    std::fs::create_dir_all(ndir).map_err(|e| format!("mkdir {}: {e}", ndir.display()))?;
    let out_p = ndir.join("last.out");
    let err_p = ndir.join("last.err");
    let out_f = std::fs::File::create(&out_p).map_err(|e| format!("create {}: {e}", out_p.display()))?;
    let err_f = std::fs::File::create(&err_p).map_err(|e| format!("create {}: {e}", err_p.display()))?;
    let links_p = ndir.join("last.links");
    let _ = std::fs::remove_file(&links_p);
    let _ = std::fs::write(ndir.join("last.url"), url.trim());
    let child = std::process::Command::new(bin)
        .arg("--state-dir")
        .arg(gdir)
        .arg("read")
        .arg("--url")
        .arg(url)
        .arg("--actor")
        .arg("desktop")
        .arg("--rule")
        .arg("web")
        .arg("--out")
        .arg(&out_p)
        .arg("--links-out")
        .arg(&links_p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(out_f))
        .stderr(std::process::Stdio::from(err_f))
        .spawn()
        .map_err(|e| format!("spawn {bin}: {e}"))?;
    Ok(DeskJob { kind, child })
}

/// 包 H15 `:ask <text>`：启动 `aos-net read --query <text> --actor desktop --rule web --out <net>/last.out
/// --url-out <net>/last.url --links-out <net>/last.links`（stderr → last.err）。
/// `last.url` 由 aos-net 在 resolve 之后原子写入，本函数**不预写**（resolve 失败时不留假 URL）。
fn spawn_ask(text: &str, gdir: &Path, ndir: &Path) -> Result<DeskJob, String> {
    spawn_ask_with(&net_bin_path(), text, gdir, ndir)
}

fn spawn_ask_with(bin: &str, text: &str, gdir: &Path, ndir: &Path) -> Result<DeskJob, String> {
    std::fs::create_dir_all(ndir).map_err(|e| format!("mkdir {}: {e}", ndir.display()))?;
    let out_p = ndir.join("last.out");
    let err_p = ndir.join("last.err");
    let out_f = std::fs::File::create(&out_p).map_err(|e| format!("create {}: {e}", out_p.display()))?;
    let err_f = std::fs::File::create(&err_p).map_err(|e| format!("create {}: {e}", err_p.display()))?;
    let links_p = ndir.join("last.links");
    let _ = std::fs::remove_file(&links_p);
    let url_p = ndir.join("last.url");
    let child = std::process::Command::new(bin)
        .arg("--state-dir")
        .arg(gdir)
        .arg("read")
        .arg("--query")
        .arg(text)
        .arg("--actor")
        .arg("desktop")
        .arg("--rule")
        .arg("web")
        .arg("--out")
        .arg(&out_p)
        .arg("--url-out")
        .arg(&url_p)
        .arg("--links-out")
        .arg(&links_p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(out_f))
        .stderr(std::process::Stdio::from(err_f))
        .spawn()
        .map_err(|e| format!("spawn {bin}: {e}"))?;
    Ok(DeskJob {
        kind: JobKind::Ask,
        child,
    })
}

/// 启动 `aos-caps --state-dir <goal> <args...>`（stdout → caps.out，stderr → caps.err）
fn spawn_caps(kind: JobKind, args: &[&str], gdir: &Path, ndir: &Path) -> Result<DeskJob, String> {
    std::fs::create_dir_all(ndir).map_err(|e| format!("mkdir {}: {e}", ndir.display()))?;
    let out_p = ndir.join("caps.out");
    let err_p = ndir.join("caps.err");
    let out_f = std::fs::File::create(&out_p).map_err(|e| format!("create {}: {e}", out_p.display()))?;
    let err_f = std::fs::File::create(&err_p).map_err(|e| format!("create {}: {e}", err_p.display()))?;
    let child = std::process::Command::new(caps_bin_path())
        .arg("--state-dir")
        .arg(gdir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(out_f))
        .stderr(std::process::Stdio::from(err_f))
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", caps_bin_path()))?;
    Ok(DeskJob { kind, child })
}

/// 子进程结束：读取捕获的输出并更新 UI（READER 文档或 note 摘要）
fn finish_job(ui: &mut UiState, job: &DeskJob, status: std::process::ExitStatus, font: &FontSet, ndir: &Path) {
    let code = status.code();
    match job.kind {
        JobKind::Read | JobKind::Ask | JobKind::Follow => {
            let err_text = read_limited(&ndir.join("last.err"), 8192);
            if status.success() {
                // 输出上限 1 MiB（与 aos-net 正文上限一致），UTF-8 容错防截断在多字节中间
                let raw = read_limited(&ndir.join("last.out"), 1_048_576);
                let host = net_field(&err_text, "host").unwrap_or_else(|| "-".to_string());
                // 包 H15：链接数取 NET_READ 行尾 links=<n>（缺失/非数字 → 0）
                let links: usize = net_field(&err_text, "links").and_then(|v| v.parse().ok()).unwrap_or(0);
                ui.reader_loaded(&raw, &host, links, font);
            } else {
                let line = err_text
                    .lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("NET_ERR") || l.starts_with("NET_DENY"))
                    .or_else(|| err_text.lines().map(str::trim).find(|l| !l.is_empty()))
                    .unwrap_or("");
                // 失败文案按命令前缀泛化：READ / ASK / FOLLOW
                let note = state::failure_note_for(job.kind.prefix(), code, line);
                ui.reader_failed(&note);
            }
        }
        JobKind::Grant | JobKind::Release => {
            let out = read_limited(&ndir.join("caps.out"), 4096);
            let err = read_limited(&ndir.join("caps.err"), 2048);
            let note = state::caps_note(&out, &err, code);
            ui.system_note(&note);
        }
    }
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
    // 包 H1：`/run/aos/net` 产物目录与当前在跑的网络/授权子进程
    let ndir = net_dir();
    let mut job: Option<DeskJob> = None;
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

        // 包 H1：回收已结束的 `:read` / `:grant` / `:release` 子进程（非阻塞），把结果写回 UI
        if let Some(j) = job.as_mut() {
            match j.child.try_wait() {
                Ok(Some(status)) => {
                    let done = job.take().unwrap();
                    finish_job(&mut ui, &done, status, font, &ndir);
                    dirty = true;
                    status_dirty = true;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("aos-desktop: wait subprocess failed: {e}");
                    let done = job.take().unwrap();
                    if done.kind.is_net() {
                        ui.reader_failed(&format!("{} FAILED - wait-failed", done.kind.prefix()));
                    } else {
                        ui.system_note("CAPS FAILED - WAIT-FAILED");
                    }
                    dirty = true;
                    status_dirty = true;
                }
            }
        }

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
                Action::Read(url) => {
                    dirty = true;
                    status_dirty = true;
                    if job.is_some() {
                        ui.system_note("BUSY - PREVIOUS COMMAND STILL RUNNING");
                    } else {
                        match spawn_read(&url, &gdir, &ndir) {
                            Ok(j) => {
                                eprintln!("aos-desktop: :read started pid={}", j.child.id());
                                job = Some(j);
                            }
                            Err(e) => {
                                eprintln!("aos-desktop: spawn aos-net failed: {e}");
                                let note = state::read_failure_note(None, "");
                                ui.reader_failed(&note);
                            }
                        }
                    }
                }
                Action::Ask(text) => {
                    dirty = true;
                    status_dirty = true;
                    if job.is_some() {
                        ui.system_note("BUSY - PREVIOUS COMMAND STILL RUNNING");
                    } else {
                        match spawn_ask(&text, &gdir, &ndir) {
                            Ok(j) => {
                                eprintln!("aos-desktop: :ask started pid={}", j.child.id());
                                job = Some(j);
                            }
                            Err(e) => {
                                eprintln!("aos-desktop: spawn aos-net failed: {e}");
                                let note = state::failure_note_for("ASK", None, "");
                                ui.reader_failed(&note);
                            }
                        }
                    }
                }
                Action::Follow(n) => {
                    dirty = true;
                    status_dirty = true;
                    if job.is_some() {
                        ui.system_note("BUSY - PREVIOUS COMMAND STILL RUNNING");
                    } else {
                        // 包 H15：取最近一次取数的链接表 `<net>/last.links`（每行 "<idx>\t<url>"）第 n 条
                        let links_text = read_limited(&ndir.join("last.links"), 1_048_576);
                        match follow_pick(&links_text, n) {
                            Err(FollowErr::NoLinks) => ui.system_note("FOLLOW FAILED - NO LINKS"),
                            Err(FollowErr::BadIndex) => ui.system_note("FOLLOW FAILED - BAD INDEX"),
                            Ok(url) => match spawn_net_read(&net_bin_path(), &url, &gdir, &ndir, JobKind::Follow) {
                                Ok(j) => {
                                    eprintln!("aos-desktop: :follow started pid={}", j.child.id());
                                    job = Some(j);
                                }
                                Err(e) => {
                                    eprintln!("aos-desktop: spawn aos-net failed: {e}");
                                    let note = state::failure_note_for("FOLLOW", None, "");
                                    ui.reader_failed(&note);
                                }
                            },
                        }
                    }
                }
                Action::Grant { rule, cap } => {
                    dirty = true;
                    status_dirty = true;
                    if job.is_some() {
                        ui.system_note("BUSY - PREVIOUS COMMAND STILL RUNNING");
                    } else {
                        let args = [
                            "grant",
                            "--for-rule",
                            rule.as_str(),
                            "--cap",
                            cap.as_str(),
                            "--actor",
                            "desktop",
                            "--reason",
                            "desktop-grant",
                        ];
                        match spawn_caps(JobKind::Grant, &args, &gdir, &ndir) {
                            Ok(j) => job = Some(j),
                            Err(e) => {
                                eprintln!("aos-desktop: spawn aos-caps failed: {e}");
                                ui.system_note("CAPS FAILED - AOS-CAPS UNAVAILABLE");
                            }
                        }
                    }
                }
                Action::Release(rule) => {
                    dirty = true;
                    status_dirty = true;
                    if job.is_some() {
                        ui.system_note("BUSY - PREVIOUS COMMAND STILL RUNNING");
                    } else {
                        let args = ["release", "--for-rule", rule.as_str()];
                        match spawn_caps(JobKind::Release, &args, &gdir, &ndir) {
                            Ok(j) => job = Some(j),
                            Err(e) => {
                                eprintln!("aos-desktop: spawn aos-caps failed: {e}");
                                ui.system_note("CAPS FAILED - AOS-CAPS UNAVAILABLE");
                            }
                        }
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
            let closed = client.is_closed();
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
            // 对端（aos-comp-headless / agent-runtime）重启或退出：丢弃死连接并按
            // 2s 节拍重连；否则面板会一直挂在一个再也不会来事件的 socket 上，
            // 表现为「智能体突然不回话了」，直到桌面自身重启。
            if closed {
                ipc = None;
                next_ipc_try = Instant::now();
                ui.on_ipc_disconnected();
                dirty = true;
                status_dirty = true;
                eprintln!("aos-desktop: IPC closed by peer, will reconnect");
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
            ui.data.plans = fresh.plans;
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

    // 收尾：中止仍在跑的网络/授权子进程（如有）+ 释放 grab + 恢复 KD_TEXT（Drop 也会兜底）+ 写最终状态
    if let Some(mut j) = job.take() {
        let _ = j.child.kill();
        let _ = j.child.wait();
    }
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
        // 包 H15：末尾追加 reader_links / reader_missing（--dump 固定 0）
        assert!(l0.ends_with(" reader_links=0 reader_missing=0"), "{l0}");
        let l1 = dump_line("/tmp/x.ppm", w, h, 40.0, 2.0, true, 29, 3082, 3072016);
        assert!(l1.contains(" t=2 panel=1 "), "{l1}");
        assert!(l1.ends_with(" reader_links=0 reader_missing=0"), "{l1}");
        assert_eq!(l0.matches('=').count(), l1.matches('=').count(), "两种状态字段数一致");
        assert_eq!(l0.matches('=').count(), 11, "DESKTOP_DUMP 字段数固定（path/w/h/rot/t/panel/nonblack_pct/amber_px/bytes/reader_links/reader_missing）");
        let keys: Vec<&str> = l0.split_whitespace().skip(1).map(|kv| kv.split('=').next().unwrap()).collect();
        assert_eq!(
            keys,
            ["path", "w", "h", "rot_deg", "t", "panel", "nonblack_pct", "amber_px", "bytes", "reader_links", "reader_missing"],
            "{l0}"
        );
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
    fn net_field_prefers_net_read_line_and_parses_values() {
        let err = "NET_WARN ledger=off path=/run/aos/aos-core.sock\nNET_READ ok=1 status=200 bytes=10 chars=10 truncated=0 title_bytes=4 ms=3 host=example.test\n";
        assert_eq!(net_field(err, "host").as_deref(), Some("example.test"));
        assert_eq!(net_field(err, "status").as_deref(), Some("200"));
        assert_eq!(
            net_field("NET_DENY reason=no-lease cap=web.read rule=web actor=desktop", "reason").as_deref(),
            Some("no-lease")
        );
        assert_eq!(
            net_field("NET_READ ok=1 status=200 bytes=1 chars=1 truncated=0 title_bytes=0 ms=1 host=127.0.0.1", "host").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(net_field("", "host"), None);
        assert_eq!(net_field("no fields here", "host"), None);
    }

    #[test]
    fn read_limited_reads_at_most_max_bytes_and_tolerates_missing() {
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-rl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.out");
        std::fs::write(&p, "abcdefghij").unwrap();
        assert_eq!(read_limited(&p, 4), "abcd");
        assert_eq!(read_limited(&p, 100), "abcdefghij");
        assert_eq!(read_limited(&dir.join("missing"), 10), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_read_records_last_url_without_newline_even_if_spawn_fails() {
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-lasturl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = std::env::var_os("AOS_NET_BIN");
        std::env::set_var("AOS_NET_BIN", dir.join("missing-aos-net"));
        let r = spawn_read("http://127.0.0.1/c", &dir.join("goal"), &dir.join("net"));
        match old {
            Some(v) => std::env::set_var("AOS_NET_BIN", v),
            None => std::env::remove_var("AOS_NET_BIN"),
        }
        assert!(r.is_err(), "缺 aos-net 时 spawn 应失败");
        let body = std::fs::read(dir.join("net").join("last.url")).unwrap();
        assert_eq!(body.as_slice(), b"http://127.0.0.1/c");
        assert_eq!(body.len(), 18, "last.url 为 trim 后原文、不带换行");
        let _ = std::fs::remove_dir_all(&dir);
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

    fn fake_bin(dir: &Path, name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let mut perm = std::fs::metadata(&p).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&p, perm).unwrap();
        p.display().to_string()
    }

    #[test]
    fn follow_pick_reads_one_based_tab_separated_links() {
        let links = "1\thttp://a.test/one\n2\thttp://a.test/two\n3\thttp://a.test/three\n";
        assert_eq!(follow_pick(links, 1), Ok("http://a.test/one".to_string()));
        assert_eq!(follow_pick(links, 3), Ok("http://a.test/three".to_string()));
        assert_eq!(follow_pick(links, 4), Err(FollowErr::BadIndex));
        assert_eq!(follow_pick(links, 0), Err(FollowErr::BadIndex));
        assert_eq!(follow_pick("", 1), Err(FollowErr::NoLinks));
        assert_eq!(follow_pick("\n  \n", 1), Err(FollowErr::NoLinks));
        // 无制表符的旧式单行也容错为整行 URL；行尾 \r 被剥掉
        assert_eq!(follow_pick("http://a.test/only\r\n", 1), Ok("http://a.test/only".to_string()));
        // 超过 64 条（aos-net 上限）不应出现，但若出现仍按行号取
        let mut many = String::new();
        for i in 1..=65 {
            many.push_str(&format!("{i}\thttp://a.test/{i}\n"));
        }
        assert_eq!(follow_pick(&many, 65), Ok("http://a.test/65".to_string()));
        assert_eq!(follow_pick(&many, 66), Err(FollowErr::BadIndex));
    }

    #[test]
    fn spawn_ask_args_and_no_prewritten_last_url_or_stale_links() {
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let netd = dir.join("net");
        std::fs::create_dir_all(&netd).unwrap();
        // 旧链接表：spawn 前应被删
        std::fs::write(netd.join("last.links"), "1\thttp://stale.test/old\n").unwrap();
        let argv_txt = dir.join("argv.txt");
        let fake = fake_bin(
            &dir,
            "fake-aos-net",
            &format!(
                "#!/bin/sh\n{{ printf 'ARGV: %s\\n' \"$*\"; if [ -e \"{}\" ]; then echo PREWROTE_URL=1; else echo PREWROTE_URL=0; fi; if [ -e \"{}\" ]; then echo STALE_LINKS=1; else echo STALE_LINKS=0; fi; }} > \"{}\"\nprintf 'TITLE\\n\\nbody\\n'\necho 'NET_RESOLVE ok=1 url=http://search.test/s?q=atlas ms=1' >&2\necho 'NET_READ ok=1 status=200 bytes=10 chars=10 truncated=0 title_bytes=5 ms=2 host=search.test enc=identity charset=utf-8 bad=0 links=1' >&2\nexit 0\n",
                netd.join("last.url").display(),
                netd.join("last.links").display(),
                argv_txt.display()
            ),
        );
        let mut job = spawn_ask_with(&fake, "查一下 atlas", &dir.join("goal"), &netd).unwrap();
        assert_eq!(job.kind, JobKind::Ask);
        assert!(job.child.wait().unwrap().success());
        let argv = std::fs::read_to_string(&argv_txt).unwrap();
        assert!(argv.contains("--state-dir "), "{argv}");
        assert!(argv.contains(" read --query 查一下 atlas --actor desktop --rule web --out "), "{argv}");
        assert!(argv.contains(&format!("--url-out {}", netd.join("last.url").display())), "{argv}");
        assert!(argv.contains(&format!("--links-out {}", netd.join("last.links").display())), "{argv}");
        assert!(!argv.contains("--url "), "ask 不应走 --url: {argv}");
        assert!(argv.contains("PREWROTE_URL=0"), "spawn_ask 不得预写 last.url: {argv}");
        assert!(argv.contains("STALE_LINKS=0"), "spawn 前应删旧 last.links: {argv}");
        assert!(!netd.join("last.url").exists(), "假 aos-net 未写 --url-out → last.url 不应存在（不预写）");
        // 取数成功路径：links 从 NET_READ 行尾解析并传给 reader_loaded
        let ui_src = std::fs::read_to_string(netd.join("last.err")).unwrap();
        assert!(ui_src.contains("NET_RESOLVE ok=1 url=http://search.test/s?q=atlas ms=1"), "{ui_src}");
        assert_eq!(net_field(&ui_src, "links").as_deref(), Some("1"));
        assert_eq!(net_field(&ui_src, "host").as_deref(), Some("search.test"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_follow_uses_url_and_links_out_and_writes_last_url() {
        let dir = std::env::temp_dir().join(format!("aos-desktop-test-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let netd = dir.join("net");
        let argv_txt = dir.join("argv.txt");
        let fake = fake_bin(
            &dir,
            "fake-aos-net",
            &format!("#!/bin/sh\nprintf 'ARGV: %s\\n' \"$*\" > \"{}\"\nexit 0\n", argv_txt.display()),
        );
        let mut job = spawn_net_read(&fake, "http://127.0.0.1:18890/next.html", &dir.join("goal"), &netd, JobKind::Follow).unwrap();
        assert_eq!(job.kind, JobKind::Follow);
        assert_eq!(job.kind.prefix(), "FOLLOW");
        assert!(job.child.wait().unwrap().success());
        let argv = std::fs::read_to_string(&argv_txt).unwrap();
        assert!(argv.contains(" read --url http://127.0.0.1:18890/next.html --actor desktop --rule web --out "), "{argv}");
        assert!(argv.contains(&format!("--links-out {}", netd.join("last.links").display())), "{argv}");
        assert!(!argv.contains("--url-out"), "follow 即 :read --url，不传 --url-out: {argv}");
        assert_eq!(std::fs::read(netd.join("last.url")).unwrap(), b"http://127.0.0.1:18890/next.html");
        // 前缀：Read=READ、Ask=ASK、Follow=FOLLOW、Grant/Release 不参与取数
        assert_eq!(JobKind::Read.prefix(), "READ");
        assert_eq!(JobKind::Ask.prefix(), "ASK");
        assert!(JobKind::Read.is_net() && JobKind::Ask.is_net() && JobKind::Follow.is_net());
        assert!(!JobKind::Grant.is_net() && !JobKind::Release.is_net());
        // 失败文案前缀泛化（与 state::failure_note_for 一致）
        assert_eq!(
            state::failure_note_for(JobKind::Ask.prefix(), Some(3), "NET_DENY reason=no-lease cap=web.read rule=web actor=desktop"),
            "ASK DENIED - NO LEASE - TYPE :grant web.read"
        );
        assert_eq!(
            state::failure_note_for(JobKind::Follow.prefix(), Some(4), "NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=1"),
            "FOLLOW FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)"
        );
        // 包 H2：ASK/FOLLOW 的 TLS 文案同样走 failure_note_for（:ask 走默认 CA，无 --insecure）
        assert_eq!(
            state::failure_note_for(JobKind::Ask.prefix(), Some(4), "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=3 scheme=https"),
            "ASK FAILED - TLS CERT UNTRUSTED"
        );
        assert_eq!(
            state::failure_note_for(JobKind::Follow.prefix(), Some(4), "NET_ERR reason=tls-downgrade host=- status=0 bytes=0 ms=3 scheme=https"),
            "FOLLOW FAILED - TLS DOWNGRADE BLOCKED"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
