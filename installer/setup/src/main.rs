//! aos-setup 入口（spec §4.2）：
//! - 无人值守优先级：卷标 `cidata` 上的 `aos-unattend.json` > 内核 cmdline `aos.disk=`
//!   （cidata 对标 Omarchy 的 cloud-init NoCloud：不依赖 GRUB 传参，固件刷新/一键引导丢失配置
//!   时仍可读到配置，避免退回交互向导造成"装到一半黑屏"）；
//! - 无人值守时静默跑引擎，日志走 stdout + 串口 + 文件；
//! - 否则 GUI 优先（Linux，Slint/KMS）：以子进程方式运行 `--gui`，
//!   退出码 3 表示图形后端不可用 → 回退 TUI；
//! - `--gui` / `--tui` 可强制指定界面。

mod engine;
mod probe;
mod screen;
mod tui;
mod wizard;

#[cfg(target_os = "linux")]
mod gui;

use std::io::Write as _;
use std::sync::mpsc::channel;

use aos_installer_core::unattend::Unattend;

use engine::{Engine, EngineEvent, ProcessExecutor, RunOptions};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return;
    }

    // 无人值守优先级：cidata 卷 > /proc/cmdline。
    // cidata 存在但配置非法 → 明确失败，绝不静默退回向导（否则批量装机无人值守会卡在首屏）。
    #[cfg(target_os = "linux")]
    match try_cidata_unattend() {
        Ok(Some(u)) => std::process::exit(run_unattended(u)),
        Ok(None) => {}
        Err(e) => {
            out(&format!("INSTALL_FAILED: cidata 配置错误: {e}"));
            std::process::exit(2);
        }
    }

    // 回退：aos.disk= 出现在内核命令行即视为批量安装场景
    match Unattend::read_proc() {
        Ok(Some(u)) => std::process::exit(run_unattended(u)),
        Ok(None) => {}
        Err(e) => eprintln!("解析 /proc/cmdline 失败：{e}"),
    }

    let force_tui = args.iter().any(|a| a == "--tui");
    let force_gui = args.iter().any(|a| a == "--gui");

    #[cfg(target_os = "linux")]
    {
        if force_gui {
            std::process::exit(gui::run());
        }
        if !force_tui {
            // GUI 作为子进程：退出码 3 = 平台初始化失败 → 落到 TUI；其余码直接透传
            let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("/usr/bin/aos-setup"));
            if let Ok(status) = std::process::Command::new(exe).arg("--gui").status() {
                match status.code() {
                    Some(3) | None => serial("aos-setup: GUI 不可用（rc=3），回退 TUI"),
                    Some(c) => std::process::exit(c),
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = &force_tui;
        if force_gui {
            eprintln!("本平台没有图形后端（Slint/KMS 仅支持 Linux）");
            std::process::exit(3);
        }
    }

    let images = std::env::var("AOS_IMAGES").unwrap_or_else(|_| "/images".into());
    match tui::run_tui(probe::default_probe(), images) {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("aos-setup 异常退出：{e}");
            std::process::exit(1);
        }
    }
}

fn usage() {
    println!(
        "aos-setup — AOS 首启安装向导（暂存环境内运行）\n\
         \n\
         无参数：GUI 优先（Linux/KMS），失败自动回退 TUI。\n\
         --gui   强制图形界面（退出码 3 = 图形后端不可用）\n\
         --tui   强制文本界面\n\
         \n\
         无人值守（推荐）：卷标 cidata 上放 aos-unattend.json，例如\n\
         \x20 {{\"disk\":\"/dev/nvme0n1\",\"user\":\"aos\",\"password\":\"aos\",\n\
         \x20  \"enc\":\"none\",\"net\":\"wifi\",\"wifi_ssid\":\"x\",\"wifi_pass\":\"y\",\"ssh\":\"1\"}}\n\
         \n\
         无人值守（兼容）：内核命令行 aos.disk=/dev/vda aos.user=aos aos.password=<REDACTED>\n\
         \x20 aos.enc=luks|none aos.hostname=h aos.lang=zh_CN.UTF-8 aos.keyboard=us\n\
         \x20 aos.timezone=Asia/Shanghai aos.net=wired|wifi|skip aos.wifi_ssid=x\n\
         \x20 aos.wifi_pass=y aos.ssh=1 aos.stage=/dev/vda5 aos.images=/images\n\
         \n\
         环境变量 AOS_IMAGES 覆盖载荷目录（默认 /images）。"
    );
}

/// 从卷标为 cidata 的配置卷读取无人值守配置（对标 Omarchy / cloud-init NoCloud）。
/// - 设备不存在 / 挂载失败 → Ok(None)，回退 /proc/cmdline（不阻断交互向导）
/// - 配置文件存在但解析失败 → Err，明确失败，不静默退回向导
#[cfg(target_os = "linux")]
fn try_cidata_unattend() -> Result<Option<Unattend>, String> {
    use aos_installer_core::cidata::{self, CIDATA_LABEL};
    use std::path::Path;

    // FAT32 卷标在 BPB 里强制大写（mkfs.vfat -n cidata → udev 暴露 CIDATA），
    // ISO9660 则可保留小写。两种都认，避免"按文档做了却读不到配置"。
    let by_label = Path::new("/dev/disk/by-label");
    let dev = match [CIDATA_LABEL, "CIDATA"]
        .iter()
        .map(|l| by_label.join(l))
        .find(|p| p.exists())
    {
        Some(p) => p,
        None => return Ok(None),
    };
    let mp = Path::new("/run/aos-cidata");
    if let Err(e) = std::fs::create_dir_all(mp) {
        serial(&format!("cidata: 创建挂载点失败: {e}，回退 /proc/cmdline"));
        return Ok(None);
    }
    let ok = std::process::Command::new("mount")
        .args(["-o", "ro"])
        .arg(&dev)
        .arg(mp)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        serial("cidata: 挂载失败，回退 /proc/cmdline");
        return Ok(None);
    }
    let result = cidata::load_from(mp);
    // 无论解析成功与否都要卸载，避免残留挂载影响后续步骤
    let _ = std::process::Command::new("umount").arg(mp).status();
    result
}

/// 无人值守：引擎在后台线程跑，主线程把事件镜像到 stdout、串口与日志文件。
fn run_unattended(u: Unattend) -> i32 {
    let plan = match u.to_plan() {
        Ok(p) => p,
        Err(e) => {
            out(&format!("INSTALL_FAILED: 无人值守参数不完整: {e}"));
            return 2;
        }
    };
    out(&format!(
        "aos-setup 无人值守：目标盘 {}，加密 {}，载荷 {}",
        plan.disk,
        if plan.encrypt { "LUKS2" } else { "关闭" },
        plan.images_dir
    ));
    let opts = RunOptions { reboot: true, ..Default::default() };
    let (tx, rx) = channel::<EngineEvent>();
    let handle = std::thread::spawn(move || {
        let mut eng = Engine::new(Box::new(ProcessExecutor), probe::default_probe(), opts)
            .map_err(|e| e.to_string())?;
        eng.run(&plan, &tx)
    });
    for ev in rx {
        match ev {
            EngineEvent::StepStarted { name, .. } => out(&format!("→ {name}")),
            EngineEvent::StepDone { name, skipped, percent, .. } => {
                out(&format!("[{percent:3}%] {}{name}", if skipped { "(跳过) " } else { "" }))
            }
            EngineEvent::StepFailed { name, error, .. } => out(&format!("✗ {name}: {error}")),
            EngineEvent::Log(line) => out(&line),
        }
    }
    match handle.join().unwrap_or_else(|_| Err("引擎线程 panic".into())) {
        Ok(()) => {
            out("INSTALL_DONE");
            0
        }
        Err(e) => {
            out(&format!("INSTALL_FAILED: {e}"));
            1
        }
    }
}

fn out(line: &str) {
    println!("{line}");
    let _ = std::io::stdout().flush();
    serial(line);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("/run/aos-setup/install.log") {
        let _ = writeln!(f, "{line}");
    }
}

/// 串口镜像：QEMU/服务器无人值守验收（v1 做法）
fn serial(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open("/dev/ttyS0") {
        let _ = writeln!(f, "{line}");
    }
}
