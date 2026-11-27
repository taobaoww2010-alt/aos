use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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

use crate::state::{self, Progress, Shared};
use crate::win::{self, Preflight};

const ID_START: usize = 101;
const ID_REBOOT: usize = 102;
const ID_EXIT: usize = 103;

const PBM_SETPOS: u32 = 0x0402;
const AOS_SPACE: u64 = 24 * 1024 * 1024 * 1024;
const TEMP_PART: u64 = 5 * 1024 * 1024 * 1024;

struct Ui {
    shared: Shared,
    worker: AtomicBool,
    start: AtomicIsize,
    reboot: AtomicIsize,
    status: AtomicIsize,
    detail: AtomicIsize,
    progress: AtomicIsize,
    log: AtomicIsize,
}

static UI: OnceLock<Ui> = OnceLock::new();
static PRE_INFO: OnceLock<String> = OnceLock::new();

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd(v: &AtomicIsize) -> HWND {
    v.load(Ordering::Relaxed) as HWND
}

fn set_text(h: HWND, text: &str) {
    let text = w(text);
    unsafe {
        SetWindowTextW(h, text.as_ptr());
    }
}

pub fn run(pre: Preflight) {
    let _ = PRE_INFO.set(pre.summary());
    let shared: Shared = Arc::new(Mutex::new(Progress::default()));
    let _ = UI.set(Ui {
        shared,
        worker: AtomicBool::new(false),
        start: AtomicIsize::new(0),
        reboot: AtomicIsize::new(0),
        status: AtomicIsize::new(0),
        detail: AtomicIsize::new(0),
        progress: AtomicIsize::new(0),
        log: AtomicIsize::new(0),
    });

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS,
        };
        InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(std::ptr::null());
        let class = w("AOSInstallWizard");
        let title = w("AOS 安装向导");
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
            820,
            600,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            win::message("无法创建安装向导窗口");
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

fn create(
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
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let h = unsafe {
        CreateWindowExW(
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
        )
    };
    if !h.is_null() && !font.is_null() {
        unsafe {
            SendMessageW(h, WM_SETFONT, font as usize, 1);
        }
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

unsafe fn create_controls(hwnd: HWND) {
    let body = make_font(16, FW_NORMAL);
    let title = make_font(26, FW_BOLD);
    let mono = make_font(14, FW_NORMAL);

    let heading = create(
        "STATIC",
        "AOS 安装向导",
        WS_CHILD | WS_VISIBLE | SS_LEFT,
        24,
        18,
        760,
        40,
        hwnd,
        0,
        title,
    );
    let _ = heading;

    let info = PRE_INFO.get().map(String::as_str).unwrap_or("");
    create(
        "STATIC",
        info,
        WS_CHILD | WS_VISIBLE | SS_LEFT,
        24,
        64,
        760,
        96,
        hwnd,
        0,
        body,
    );

    let status = create(
        "STATIC",
        "准备就绪。点击「开始安装」后会自动下载镜像并准备临时分区。",
        WS_CHILD | WS_VISIBLE | SS_LEFT,
        24,
        172,
        760,
        26,
        hwnd,
        0,
        body,
    );
    let progress = create(
        "msctls_progress32",
        "",
        WS_CHILD | WS_VISIBLE | PBS_SMOOTH,
        24,
        204,
        760,
        24,
        hwnd,
        0,
        body,
    );
    let detail = create(
        "STATIC",
        "安装前会暂停 BitLocker（下次进入 Windows 自动恢复）。",
        WS_CHILD | WS_VISIBLE | SS_LEFT,
        24,
        236,
        760,
        40,
        hwnd,
        0,
        body,
    );
    let log = create(
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
        24,
        284,
        760,
        190,
        hwnd,
        0,
        mono,
    );

    let start = create(
        "BUTTON",
        "开始安装",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        556,
        494,
        110,
        40,
        hwnd,
        ID_START,
        body,
    );
    let reboot = create(
        "BUTTON",
        "立即重启",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        674,
        494,
        110,
        40,
        hwnd,
        ID_REBOOT,
        body,
    );
    EnableWindow(reboot, 0);

    let exit = create(
        "BUTTON",
        "退出",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        438,
        494,
        110,
        40,
        hwnd,
        ID_EXIT,
        body,
    );

    if let Some(ui) = UI.get() {
        ui.start.store(start as isize, Ordering::Relaxed);
        ui.reboot.store(reboot as isize, Ordering::Relaxed);
        ui.status.store(status as isize, Ordering::Relaxed);
        ui.detail.store(detail as isize, Ordering::Relaxed);
        ui.progress.store(progress as isize, Ordering::Relaxed);
        ui.log.store(log as isize, Ordering::Relaxed);
    }
    let _ = exit;
    SetTimer(hwnd, 1, 150, None);
}

fn refresh() {
    let Some(ui) = UI.get() else { return };
    let Ok(p) = ui.shared.lock() else { return };

    let status = hwnd(&ui.status);
    let detail = hwnd(&ui.detail);
    let progress = hwnd(&ui.progress);
    let log = hwnd(&ui.log);

    if let Some(err) = &p.error {
        set_text(status, "安装准备失败");
        set_text(
            detail,
            &format!("错误：{err}\r\n完整日志：{}", state::log_path().display()),
        );
    } else if p.finished {
        set_text(status, "准备完成，点击「立即重启」进入 AOS 安装程序");
        set_text(detail, "重启后会出现 AOS 安装界面；安装完成后会自动删除临时分区并扩容。");
    } else {
        if !p.stage.is_empty() {
            set_text(status, &p.stage);
        }
        if !p.detail.is_empty() {
            set_text(detail, &p.detail);
        }
    }

    unsafe {
        SendMessageW(progress, PBM_SETPOS, p.percent as usize, 0);
    }
    if !p.log.is_empty() {
        set_text(log, &p.log.join("\r\n"));
        unsafe {
            SendMessageW(log, WM_VSCROLL, SB_BOTTOM as usize, 0);
        }
    }

    if p.finished && p.error.is_none() {
        unsafe {
            EnableWindow(hwnd(&ui.start), 0);
            EnableWindow(hwnd(&ui.reboot), 1);
        }
    }
}

fn start_worker() {
    let Some(ui) = UI.get() else { return };
    if ui.worker.swap(true, Ordering::SeqCst) {
        return;
    }
    unsafe {
        EnableWindow(hwnd(&ui.start), 0);
    }
    let shared = ui.shared.clone();
    std::thread::spawn(move || match do_work(&shared) {
        Ok(()) => state::finish(&shared),
        Err(err) => state::fail(&shared, err),
    });
}

fn do_work(shared: &Shared) -> Result<(), String> {
    state::stage(shared, "暂停 BitLocker 并准备临时分区", 8);
    state::detail(shared, "正在检查系统盘并创建 AOSLIVE 临时分区");
    let layout = win::prepare_layout(AOS_SPACE, TEMP_PART)?;
    if layout.shrunk > 0 {
        state::log(
            shared,
            format!(
                "已压缩 {} 盘 {:.1} GiB",
                layout.source,
                layout.shrunk as f64 / 1_073_741_824.0
            ),
        );
    } else {
        state::log(shared, format!("使用 {} 盘右侧的未分配空间", layout.source));
    }
    state::detail(shared, format!(
        "系统盘 #{}，临时分区盘符 {}:",
        layout.disk, layout.drive
    ));

    let local = std::path::PathBuf::from(format!(
        "{}:\\aos-iso-cache\\aos-1.1.iso",
        layout.source
    ));
    let (iso, extracted) = match crate::bundle::find() {
        Some((off, size)) => crate::bundle::unpack(shared, off, size, layout.source)?,
        None => (crate::download::ensure_iso(shared, Some(&local))?, false),
    };
    crate::iso::stage_iso(&iso, &layout, shared)?;
    if extracted {
        // 临时释放的镜像已复制到临时分区，删掉释放空间
        let _ = std::fs::remove_file(&iso);
    }

    state::stage(shared, "写入 ESP 默认引导路径", 90);
    state::detail(shared, "把 live 引导器写到 \\EFI\\BOOT\\BOOTX64.EFI");
    win::write_esp_boot(&layout, layout.drive)?;

    state::stage(shared, "写入 UEFI 启动项", 95);
    state::detail(shared, "设置为仅下次启动进入 AOS 安装程序");
    match win::set_boot_next(&layout) {
        Ok(()) => state::detail(shared, "下次启动将自动进入 AOS 安装程序"),
        Err(err) => {
            state::log(shared, format!("自动启动项失败：{err}"));
            state::detail(shared, "重启后若未进入安装程序：开机按 F12，选择 HDD Device 1");
        }
    }

    state::stage(shared, "准备完成", 100);
    state::detail(shared, "现在可以重启进入 AOS 安装程序");
    Ok(())
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            create_controls(hwnd);
            0
        }
        WM_TIMER => {
            refresh();
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            match id {
                ID_START => start_worker(),
                ID_REBOOT => {
                    let _ = win::reboot();
                }
                ID_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            if let Some(ui) = UI.get() {
                let busy = ui.worker.load(Ordering::Relaxed)
                    && !ui.shared.lock().map(|p| p.finished).unwrap_or(true);
                if busy {
                    win::message("安装准备正在进行，请等待完成后再关闭。");
                    return 0;
                }
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
