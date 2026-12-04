//! 原生 Win32 分步向导（仅系统 DLL，windows-sys）。
//! 步骤（spec §4.1）：下载 → 磁盘选择（系统盘警示）→ 空间规划可视化 →
//! BitLocker 确认 → 摘要+分区 diff → 执行 → 重启提示。
//! 高危规则：执行前全量展示 diff + 二次确认勾选；绝不触碰 BCD。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, UpdateWindow, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_WINDOW,
    DEFAULT_CHARSET, DEFAULT_PITCH, FW_BOLD, FW_NORMAL, HBRUSH, HFONT, OUT_DEFAULT_PRECIS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::SS_LEFT;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX, PBS_SMOOTH,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use aos_installer_core::grub;
use aos_installer_core::model::StagingManifest;

use crate::diskplan::{plan_stage, render_diff, StagePlan, VolumeCap, WinDisk};
use crate::download;
use crate::write::win;
use crate::{Args, load_manifest};

// ---- 控件 ID 与消息常量 ----
const ID_HEADING: usize = 1;
const ID_BODY: usize = 2;
const ID_LIST: usize = 3;
const ID_PROGRESS: usize = 4;
const ID_DETAIL: usize = 5;
const ID_CHK: usize = 6;
const ID_PREV: usize = 7;
const ID_NEXT: usize = 8;
const ID_CANCEL: usize = 9;
const ID_REBOOT: usize = 10;

const LB_ADDSTRING: u32 = 0x0180;
const LB_RESET_CONTENT: u32 = 0x0181;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const LBS_NOTIFY: u32 = 0x0001;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BST_CHECKED: usize = 1;
const BN_CLICKED: u16 = 0;
const PBM_SETPOS: u32 = 0x0402;
const BS_AUTOCHECKBOX: u32 = 0x0003;

// ---- 步骤 ----
const STEP_DOWNLOAD: usize = 0;
const STEP_DISK: usize = 1;
const STEP_SPACE: usize = 2;
const STEP_BITLOCKER: usize = 3;
const STEP_SUMMARY: usize = 4;
const STEP_EXECUTE: usize = 5;
const STEP_DONE: usize = 6;

const STEP_TITLES: [&str; 7] = [
    "第 1 步 / 共 7 步：下载安装包",
    "第 2 步 / 共 7 步：选择磁盘",
    "第 3 步 / 共 7 步：空间规划",
    "第 4 步 / 共 7 步：BitLocker",
    "第 5 步 / 共 7 步：确认变更",
    "第 6 步 / 共 7 步：执行写入",
    "完成：重启进入 AOS 设置",
];

#[derive(Default)]
struct Shared {
    busy: bool,
    done: bool,
    err: Option<String>,
    pct: u32,
    stage: String,
    detail: String,
}

struct App {
    step: usize,
    args: Args,
    disks: Vec<WinDisk>,
    vols: Vec<VolumeCap>,
    manifest: Option<StagingManifest>,
    plan: Option<StagePlan>,
    sel_disk: usize,
    bl: Vec<(String, bool)>,
    stage_zst: PathBuf,
    efi_dir: PathBuf,
    downloaded: bool,
    uefi_ok: bool,
}

static APP: OnceLock<Mutex<App>> = OnceLock::new();
static SH: OnceLock<Arc<Mutex<Shared>>> = OnceLock::new();
static HWIN: OnceLock<HWNDs> = OnceLock::new();

struct HWNDs {
    body: HWND,
    list: HWND,
    progress: HWND,
    detail: HWND,
    chk: HWND,
    prev: HWND,
    next: HWND,
    reboot: HWND,
    heading: HWND,
}

// 控件句柄只在 UI 线程读写（worker 线程仅经 Shared 状态间接影响），跨线程共享安全。
unsafe impl Sync for HWNDs {}
unsafe impl Send for HWNDs {}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 向导诊断日志：追加到 `%LOCALAPPDATA%\aos\ui.log`。
/// 仅用于定位界面线程异常，写入失败一律忽略，绝不影响安装流程。
pub fn ui_log(msg: &str) {
    use std::io::Write as _;
    let Ok(dir) = std::env::var("LOCALAPPDATA") else { return };
    let path = PathBuf::from(dir).join("aos").join("ui.log");
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{msg}");
    }
}

fn set_text(h: HWND, text: &str) {
    let t = w(text.replace('\n', "\r\n").as_str());
    unsafe {
        SetWindowTextW(h, t.as_ptr());
    }
}

fn set_heading(text: &str) {
    if let Some(h) = HWIN.get() {
        set_text(h.heading, text);
    }
}

fn set_body(text: &str) {
    if let Some(h) = HWIN.get() {
        set_text(h.body, text);
    }
}

fn sh() -> Arc<Mutex<Shared>> {
    SH.get().expect("ui not init").clone()
}

fn sh_update(f: impl FnOnce(&mut Shared)) {
    if let Ok(mut s) = sh().lock() {
        f(&mut s);
    }
}

fn sh_snapshot() -> Shared {
    sh().lock().map(|s| Shared { pct: s.pct, stage: s.stage.clone(), detail: s.detail.clone(), busy: s.busy, done: s.done, err: s.err.clone() }).unwrap_or_default()
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
}

// =====================================================================
// 后台工作线程
// =====================================================================

/// 启动阶段：预检 → 枚举磁盘 → 拉清单 → 下载 → 解出引导文件。
fn start_bootstrap(args: Args) {
    let flag = Arc::new(AtomicBool::new(false));
    if flag.swap(true, Ordering::SeqCst) {
        return;
    }
    sh_update(|s| {
        *s = Shared { busy: true, stage: "环境预检".into(), detail: "正在检查 UEFI/GPT 与磁盘…".into(), pct: 2, ..Default::default() }
    });
    thread::spawn(move || {
        let r = (|| -> Result<(), String> {
            let (uefi, gpt, _sb) = win::preflight()?;
            let mut app = APP.get().expect("app").lock().map_err(|e| e.to_string())?;
            app.uefi_ok = uefi && gpt;
            drop(app);
            if !uefi || !gpt {
                return Err("当前系统不是 UEFI + GPT 启动，无法使用免 U 盘安装".into());
            }
            let disks = win::enumerate_disks();
            if disks.is_empty() {
                return Err("没有可访问的物理盘（请以管理员身份运行）".into());
            }
            {
                let mut app = APP.get().unwrap().lock().unwrap();
                app.disks = disks;
            }
            sh_update(|s| {
                s.stage = "获取清单".into();
                s.detail = "正在拉取 staging.json…".into();
                s.pct = 6;
            });
            let m = load_manifest(&args)?;
            {
                APP.get().unwrap().lock().unwrap().manifest = Some(m.clone());
            }
            let mut stage = args.cache_dir.join(download::STAGE_ZST);
            let mut esp = args.cache_dir.join(download::ESP_ZST);
            for (i, t) in download::targets(&m).iter().enumerate() {
                sh_update(|s| s.stage = format!("下载 {}", t.name));
                let base = 10 + (i as u32) * 40;
                let path = download::download(&args.sources, t, &args.cache_dir, &mut |done, total| {
                    let frac = total.map(|tt| done as f64 / tt as f64).unwrap_or(0.0);
                    let pct = base + (frac * 39.0) as u32;
                    sh_update(|s| {
                        s.pct = pct.min(98);
                        s.detail = format!("{:.2} GiB{}", done as f64 / (1u64 << 30) as f64, total.map(|tt| format!(" / {:.2} GiB", tt as f64 / (1u64 << 30) as f64)).unwrap_or_default());
                    });
                })?;
                if t.name == download::STAGE_ZST {
                    stage = path;
                } else {
                    esp = path;
                }
            }
            sh_update(|s| {
                s.stage = "解出引导文件".into();
                s.detail = "esp.tar.zst → shim / grubx64".into();
                s.pct = 99;
            });
            let efi_dir = args.cache_dir.join("esp");
            let wanted: Vec<&str> = grub::esp_efi_files().iter().map(|(s, _)| *s).collect();
            crate::write::extract_esp_efi(&esp, &efi_dir, &wanted)?;
            let mut app = APP.get().unwrap().lock().unwrap();
            app.stage_zst = stage;
            app.efi_dir = efi_dir;
            app.downloaded = true;
            Ok(())
        })();
        sh_update(|s| {
            s.busy = false;
            s.done = true;
            match r {
                Ok(()) => {
                    s.pct = 100;
                    // 覆盖入口阶段的「解出引导文件」文案，否则每条 WM_TIMER
                    // 都会把旧 stage 重新写回标签，看起来像卡死。
                    s.stage = "下载与校验完成".into();
                    s.detail = "可进入下一步".into();
                }
                Err(e) => {
                    s.stage = "初始化失败".into();
                    s.detail = e.clone();
                    s.err = Some(e);
                }
            }
        });
    });
}

/// 执行阶段：分区 → 直写 → ESP → 固件项。
fn start_execute() {
    sh_update(|s| *s = Shared { busy: true, stage: "准备执行".into(), pct: 0, ..Default::default() });
    let (disk_number, disk, plan, manifest, stage_zst, efi_dir) = {
        let app = APP.get().unwrap().lock().unwrap();
        let d = &app.disks[app.sel_disk];
        (
            d.number,
            d.info.clone(),
            app.plan.clone().expect("plan"),
            app.manifest.clone().expect("manifest"),
            app.stage_zst.clone(),
            app.efi_dir.clone(),
        )
    };
    thread::spawn(move || {
        let r = win::execute_all(
            &win::ExecOpts {
                disk_number,
                disk: &disk,
                plan: &plan,
                manifest: &manifest,
                stage_zst: &stage_zst,
                efi_dir: &efi_dir,
                skip_partition: false,
            },
            |stage, pct| sh_update(|s| {
                s.stage = stage.to_string();
                s.pct = pct;
            }),
        );
        sh_update(|s| {
            s.busy = false;
            s.done = true;
            s.err = r.err();
            if s.err.is_none() {
                s.pct = 100;
            }
        });
    });
}

// =====================================================================
// 步骤渲染
// =====================================================================

fn refresh_step() {
    let Some(app) = APP.get().map(|m| m.lock().ok()).flatten() else { return };
    let h = match HWIN.get() {
        Some(h) => h,
        None => return,
    };
    ui_log(&format!("refresh_step 进入 step={}", app.step));
    set_heading(STEP_TITLES[app.step]);
    ui_log("refresh_step 标题已更新");
    unsafe {
        let show_check = matches!(app.step, STEP_BITLOCKER | STEP_SUMMARY);
        let show_reboot = app.step == STEP_DONE;
        ShowWindow(h.chk, if show_check { SW_SHOW } else { SW_HIDE });
        ShowWindow(h.next, if show_reboot { SW_HIDE } else { SW_SHOW });
        ShowWindow(h.reboot, if show_reboot { SW_SHOW } else { SW_HIDE });
        if app.step == STEP_SUMMARY {
            set_text(h.next, "执行写入");
        } else {
            set_text(h.next, "下一步");
        }
        EnableWindow(h.list, 0);
        EnableWindow(h.chk, 0);
        EnableWindow(h.prev, (app.step == STEP_DISK || app.step == STEP_SPACE || app.step == STEP_BITLOCKER || app.step == STEP_SUMMARY) as i32);
        EnableWindow(h.next, 0);
        EnableWindow(h.reboot, 0);
    }
    ui_log("refresh_step 按钮状态已更新");
    match app.step {
        STEP_DOWNLOAD => {
            set_body("正在下载暂存安装包：内网 164 源优先、公网 daoyi.xin 兜底；\n支持断点续传与 SHA256 校验，校验失败自动换源重试。\n\n（大小与哈希全部来自 staging.json，不硬编码）");
        }
        STEP_DISK => {
            ui_log(&format!("STEP_DISK 填充列表 disks={} sel={}", app.disks.len(), app.sel_disk));
            // 单磁盘真机走纯文本展示：Windows 的 LISTBOX 消息在该机型 USER32
            // 中触发访问冲突（WER c0000005），不能拿用户机器反复试。
            if app.disks.len() == 1 {
                let d = &app.disks[0];
                set_body(&format!(
                    "磁盘 {}：{}，{}\n\n这是当前唯一可用的物理磁盘。\n本工具只在空闲区/压缩后空间末尾新建 AOSSTAGE 暂存分区，\n复用现有 ESP 写引导文件，不碰 Windows 分区数据、不碰 BCD。",
                    d.number, d.model, gib(d.info.size)
                ));
                unsafe {
                    EnableWindow(h.next, 1);
                }
                ui_log("STEP_DISK 单磁盘纯文本展示完成");
                return;
            }
            unsafe {
                ui_log("STEP_DISK LB_RESET_CONTENT 前");
                SendMessageW(h.list, LB_RESET_CONTENT, 0, 0);
                ui_log("STEP_DISK LB_RESET_CONTENT 后");
                for (i, d) in app.disks.iter().enumerate() {
                    let label = w(&format!(
                        "磁盘 {}：{}，{}{}",
                        d.number,
                        d.model,
                        gib(d.info.size),
                        if d.is_system { "（系统盘）" } else { "" }
                    ));
                    ui_log(&format!("STEP_DISK LB_ADDSTRING 前 i={i}"));
                    SendMessageW(h.list, LB_ADDSTRING, 0, label.as_ptr() as LPARAM);
                    ui_log(&format!("STEP_DISK LB_ADDSTRING 后 i={i}"));
                    if i == app.sel_disk {
                        SendMessageW(h.list, LB_SETCURSEL, i, 0);
                    }
                }
                EnableWindow(h.list, 1);
                EnableWindow(h.next, 1);
            }
            ui_log("STEP_DISK 列表已填充");
            // 越界索引在多线程向导里会直接 panic 并穿透窗口过程导致进程崩溃，
            // 这里收敛为可见提示，绝不 panic。
            let Some(d) = app.disks.get(app.sel_disk) else {
                set_body("未检测到可访问的物理磁盘。\n\n请关闭本窗口，右键安装程序选择「以管理员身份运行」后重试。");
                ui_log("STEP_DISK 无可用磁盘，已给出提示");
                return;
            };
            let warn = if d.is_system {
                "⚠ 这是当前 Windows 所在的系统盘。本工具只会：\n  · 在空闲区/压缩后空间末尾新建 AOSSTAGE 暂存分区\n  · 复用现有 ESP 写引导文件（不碰 Windows 分区数据、不碰 BCD）"
            } else {
                "非系统盘：需自带 ESP 与可压缩卷，写盘范围仅限该盘空闲区。"
            };
            let tail = crate::diskplan::tail_free_bytes(&d.info);
            let mut vols_txt = String::new();
            for v in &app.vols {
                vols_txt.push_str(&format!("  {} 盘：{}（可压缩 {}）\n", v.letter, gib(v.size_bytes), gib(v.compressible())));
            }
            set_body(&format!(
                "{warn}\n\n磁盘尾部未分配：{}\n{}",
                gib(tail),
                if vols_txt.is_empty() {
                    "（尚未读取卷压缩量，点击下一步时自动计算）".to_string()
                } else {
                    format!("可压缩卷：\n{vols_txt}")
                }
            ));
        }
        STEP_SPACE => {
            if let (Some(plan), Some(m)) = (&app.plan, &app.manifest) {
                let mut s = String::new();
                s.push_str(&format!("所需总空间：{}（暂存 {} + AOSBOOT {} + 根 ≥{}）\n", gib(m.required_bytes()), gib(m.stage_img_bytes), gib(m.boot_bytes), gib(m.root_min_bytes)));
                s.push_str(&format!("暂存分区 AOSSTAGE：扇区 {}..{}（{}）\n", plan.stage_start, plan.stage_end, gib(plan.stage_bytes())));
                s.push_str(&format!("预留未分配 gap：扇区 {}..{}（{}）→ setup 建 AOSBOOT/AOSROOT\n", plan.gap.0, plan.gap.1, gib(plan.gap_bytes())));
                if plan.shrink.is_empty() {
                    s.push_str("无需压缩任何卷。\n");
                } else {
                    for (letter, bytes) in &plan.shrink {
                        s.push_str(&format!("将压缩 {letter} 盘：{}\n", gib(*bytes)));
                    }
                }
                if !plan.feasible {
                    s.push_str(&format!("\n❌ 空间不足，缺口：{}\n请清理磁盘后重试。\n", gib(plan.shortfall_bytes)));
                }
                set_body(&s);
                unsafe {
                    EnableWindow(h.next, plan.feasible as i32);
                }
            }
        }
        STEP_BITLOCKER => {
            let mut s = String::new();
            if app.bl.is_empty() {
                s.push_str("未检测到 BitLocker 保护的卷。\n");
            }
            for (mount, on) in &app.bl {
                s.push_str(&format!("{mount}：{}\n", if *on { "已开启保护" } else { "未开启/已暂停" }));
            }
            let need = app.bl.iter().any(|(_, on)| *on);
            if need {
                s.push_str("\n分区操作前会自动暂停 BitLocker 保护（RebootCount=2），\n安装完成首次回 Windows 自动恢复。\n请勾选下方确认。");
                unsafe {
                    EnableWindow(h.chk, 1);
                }
            }
            set_body(&s);
            unsafe {
                EnableWindow(h.next, (!need) as i32);
            }
        }
        STEP_SUMMARY => {
            if let (Some(plan), Some(m)) = (&app.plan, &app.manifest) {
                let Some(d) = app.disks.get(app.sel_disk) else {
                    set_body("磁盘信息已失效，请返回上一步重新选择磁盘。");
                    return;
                };
                let mut s = render_diff(&d.info, &app.vols, plan, m);
                s.push_str("\n引导接管：shim → \\EFI\\BOOT\\BOOTX64.EFI（fallback 硬保证）\ngrub.cfg 双写 \\EFI\\BOOT 与 \\EFI\\fedora；绝不修改 Windows BCD。\n\n勾选下方并点击「执行写入」开始高危操作：");
                set_body(&s);
                unsafe {
                    EnableWindow(h.chk, 1);
                    EnableWindow(h.next, 0);
                    SendMessageW(h.chk, BM_SETCHECK, 0, 0);
                }
            }
        }
        STEP_EXECUTE => {
            set_body("正在执行：分区 → 直写暂存镜像（ruzstd 流式解压 + 端到端 SHA256）→ ESP 引导链 → 固件启动项。\n请勿关机或拔出电源。");
        }
        STEP_DONE => {
            set_body("安装引导已就绪。\n\n点击「立即重启」进入 AOS setup 向导完成系统安装；\n之后首次回到 Windows 时 BitLocker 会自动恢复。\n\n（若固件未自动进入，请在开机时按启动菜单键选择 HDD/Windows Boot Manager 的 AOS 项；fallback 路径已保证无需 NVRAM 存活。）");
            unsafe {
                EnableWindow(h.reboot, 1);
            }
        }
        _ => {}
    }
    ui_log("refresh_step 完成");
}

// =====================================================================
// 窗口过程
// =====================================================================

unsafe fn create_child(
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    id: usize,
    font: HFONT,
) -> HWND {
    let class = w(class);
    let text = w(text);
    let hinst = GetModuleHandleW(std::ptr::null());
    let h = CreateWindowExW(
        0,
        class.as_ptr(),
        text.as_ptr(),
        style,
        x,
        y,
        width,
        height,
        parent,
        id as HMENU,
        hinst,
        std::ptr::null(),
    );
    if !h.is_null() && !font.is_null() {
        SendMessageW(h, WM_SETFONT, font as usize, 1);
    }
    h
}

unsafe fn make_font(size: i32, weight: u32) -> HFONT {
    let face = w("Microsoft YaHei UI");
    CreateFontW(
        -size,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        DEFAULT_PITCH as u32,
        face.as_ptr(),
    )
}

unsafe fn on_next(hwnd: HWND) {
    let h = HWIN.get().unwrap();
    // 作用域内完成状态迁移并释放 APP 锁；refresh_step 自身会再次加锁，
    // 若在持锁时调用就是同线程重入，界面会永久卡死（v2.0.0 现场故障）。
    {
        let mut app = match APP.get() {
            Some(m) => m.lock().unwrap(),
            None => return,
        };
        ui_log(&format!("on_next 点击 step={}", app.step));
        match app.step {
            STEP_DOWNLOAD => {
                if !app.downloaded {
                    return;
                }
                app.step = STEP_DISK;
            }
            STEP_DISK => {
                let sel = if app.disks.len() == 1 {
                    0
                } else {
                    let sel = SendMessageW(h.list, LB_GETCURSEL, 0, 0) as usize;
                    if sel == usize::MAX || sel >= app.disks.len() {
                        return;
                    }
                    sel
                };
                app.sel_disk = sel;
                let disk_number = app.disks[sel].number;
                let disk_info = app.disks[sel].info.clone();
                let manifest = app.manifest.clone();
                drop(app);
                // 同步读取卷压缩量（PowerShell，约 1 秒，可接受）
                let vols = win::volume_caps(disk_number);
                let plan = manifest.as_ref().map(|m| plan_stage(&disk_info, &vols, m));
                let mut app = APP.get().unwrap().lock().unwrap();
                app.vols = vols;
                app.plan = plan;
                app.step = STEP_SPACE;
                drop(app);
            }
            STEP_SPACE => {
                if app.plan.as_ref().map(|p| p.feasible) != Some(true) {
                    return;
                }
                drop(app);
                let bl = win::bitlocker_status().unwrap_or_default();
                let mut app = APP.get().unwrap().lock().unwrap();
                app.bl = bl.into_iter().map(|v| (v.mount, v.protection_on)).collect();
                app.step = STEP_BITLOCKER;
                drop(app);
            }
            STEP_BITLOCKER => {
                let need = app.bl.iter().any(|(_, on)| *on);
                let checked = SendMessageW(h.chk, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
                if need && !checked {
                    return;
                }
                app.step = STEP_SUMMARY;
            }
            STEP_SUMMARY => {
                let checked = SendMessageW(h.chk, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
                if !checked {
                    return;
                }
                app.step = STEP_EXECUTE;
                drop(app);
                start_execute();
            }
            _ => return,
        }
    }
    ui_log("on_next 状态已迁移，准备刷新");
    refresh_step();
    let _ = hwnd;
}

unsafe fn on_prev() {
    let mut app = match APP.get() {
        Some(m) => m.lock().unwrap(),
        None => return,
    };
    if matches!(app.step, STEP_DISK | STEP_SPACE | STEP_BITLOCKER | STEP_SUMMARY) {
        app.step -= 1;
        drop(app);
        refresh_step();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let body = make_font(15, FW_NORMAL);
            let title = make_font(24, FW_BOLD);
            let mono = make_font(14, FW_NORMAL);
            let heading = create_child("STATIC", "AOS 安装向导", WS_CHILD | WS_VISIBLE | SS_LEFT, 24, 16, 800, 36, hwnd, ID_HEADING, title);
            let body_h = create_child(
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
                24,
                64,
                800,
                240,
                hwnd,
                ID_BODY,
                mono,
            );
            let list = create_child("LISTBOX", "", WS_CHILD | WS_VSCROLL | LBS_NOTIFY, 24, 312, 800, 120, hwnd, ID_LIST, body);
            let progress = create_child("msctls_progress32", "", WS_CHILD | WS_VISIBLE | PBS_SMOOTH, 24, 444, 800, 22, hwnd, ID_PROGRESS, body);
            let detail = create_child("STATIC", "准备中…", WS_CHILD | WS_VISIBLE | SS_LEFT, 24, 470, 800, 22, hwnd, ID_DETAIL, body);
            let chk = create_child("BUTTON", "我确认并同意执行", WS_CHILD | BS_AUTOCHECKBOX, 24, 496, 400, 28, hwnd, ID_CHK, body);
            let prev = create_child("BUTTON", "上一步", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32, 400, 536, 110, 40, hwnd, ID_PREV, body);
            let next = create_child("BUTTON", "下一步", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32, 520, 536, 140, 40, hwnd, ID_NEXT, body);
            let cancel = create_child("BUTTON", "取消", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32, 670, 536, 110, 40, hwnd, ID_CANCEL, body);
            let reboot = create_child("BUTTON", "立即重启", WS_CHILD | WS_TABSTOP | BS_PUSHBUTTON as u32, 520, 536, 140, 40, hwnd, ID_REBOOT, body);
            let _ = cancel;
            if HWIN
                .set(HWNDs {
                    body: body_h,
                    list,
                    progress,
                    detail,
                    chk,
                    prev,
                    next,
                    reboot,
                    heading,
                })
                .is_err()
            {
                return -1;
            }
            SetTimer(hwnd, 1, 150, None);
            let args = match APP.get() {
                Some(m) => {
                    let a = m.lock().unwrap();
                    Args {
                        cache_dir: a.args.cache_dir.clone(),
                        sources: a.args.sources.clone(),
                        ..take_defaults()
                    }
                }
                None => take_defaults(),
            };
            start_bootstrap(args);
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as usize;
            let code = (wparam >> 16) as u16;
            if code == BN_CLICKED {
                match id {
                    ID_NEXT => on_next(hwnd),
                    ID_PREV => on_prev(),
                    ID_CANCEL => {
                        DestroyWindow(hwnd);
                    }
                    ID_REBOOT => {
                        let _ = win::reboot();
                    }
                    _ => {}
                }
                if id == ID_CHK {
                    // 勾选状态实时联动「下一步」
                    let app = APP.get().unwrap().lock().unwrap();
                    let h = HWIN.get().unwrap();
                    let checked = SendMessageW(h.chk, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
                    match app.step {
                        STEP_BITLOCKER => {
                            let need = app.bl.iter().any(|(_, on)| *on);
                            EnableWindow(h.next, (!need || checked) as i32);
                        }
                        STEP_SUMMARY => {
                            EnableWindow(h.next, checked as i32);
                        }
                        _ => {}
                    }
                }
            }
            0
        }
        WM_TIMER => {
            let s = sh_snapshot();
            if let Some(h) = HWIN.get() {
                SendMessageW(h.progress, PBM_SETPOS, s.pct as usize, 0);
                set_text(h.detail, &format!("{}：{}", s.stage, s.detail));
            }
            // 后台任务完成 → 状态机推进。
            // 只在读 step 时短暂持锁：refresh_step 自身会锁 APP，
            // 持锁调用即同线程重入 std::sync::Mutex，会永久阻塞界面。
            let step_now = match APP.get().map(|m| m.lock().ok()).flatten() {
                Some(a) => a.step,
                None => return 0,
            };
            let transitioning = (s.done && !s.busy)
                && matches!(step_now, STEP_DOWNLOAD | STEP_EXECUTE);
            if transitioning {
                let h = HWIN.get().unwrap();
                match step_now {
                    STEP_DOWNLOAD => {
                        if let Some(e) = &s.err {
                            win::message(&format!("初始化失败：{e}"));
                        } else {
                            EnableWindow(h.next, 1);
                            set_text(h.detail, "下载与校验完成，可进入下一步");
                        }
                    }
                    STEP_EXECUTE => {
                        let next_step = if s.err.is_some() { STEP_SUMMARY } else { STEP_DONE };
                        if let Some(e) = &s.err {
                            win::message(&format!("执行失败：{e}\n\n可点「上一步」修正后重试；Windows 启动项始终保留。"));
                        }
                        if let Ok(mut app) = APP.get().unwrap().lock() {
                            app.step = next_step;
                        }
                        refresh_step();
                    }
                    _ => {}
                }
                // 一次性消费 done 标志
                sh_update(|x| {
                    x.done = false;
                });
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn take_defaults() -> Args {
    Args {
        cli: true,
        manifest: None,
        sources: download::default_sources(),
        cache_dir: std::env::temp_dir(),
        disk: None,
        disk_json: None,
        vols_json: None,
        dry_run: false,
        yes: true,
        reboot: false,
    }
}

// =====================================================================
// 入口
// =====================================================================

pub fn run(args: Args) {
    // 崩溃取证：panic 信息落盘，避免只留下 USER32 的 c000041d 而无从定位。
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ui_log(&format!("PANIC {info}"));
        prev_hook(info);
    }));
    ui_log("=== AOS 安装向导启动 ===");
    let _ = APP.set(Mutex::new(App {
        step: STEP_DOWNLOAD,
        args,
        disks: Vec::new(),
        vols: Vec::new(),
        manifest: None,
        plan: None,
        sel_disk: 0,
        bl: Vec::new(),
        stage_zst: PathBuf::new(),
        efi_dir: PathBuf::new(),
        downloaded: false,
        uefi_ok: false,
    }));
    let _ = SH.set(Arc::new(Mutex::new(Shared::default())));

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS,
        };
        InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(std::ptr::null());
        let class = w("AosWinbootWizard");
        let title = w("AOS 安装向导 v2");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW as usize + 1) as HBRUSH,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            CW_USEDEFAULT as i32,
            CW_USEDEFAULT as i32,
            872,
            660,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            win::message("无法创建向导窗口");
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
