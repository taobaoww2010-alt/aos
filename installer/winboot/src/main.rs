//! aos-winboot：Windows 端安装引导工具（spec §4.1）。
//! - Windows 默认走原生 Win32 分步向导；`--cli` 提供无人值守入口（脚本化/真机调试）；
//! - 非 Windows 平台编译为 CLI 逻辑壳：diskplan/download 纯逻辑可跑、可测。

#![cfg_attr(windows, windows_subsystem = "windows")]

// 三个模块均有大量条目只在 Windows 路径或单测中使用，非 Windows 构建不做 dead-code 判定
#[cfg_attr(not(windows), allow(dead_code))]
mod diskplan;
#[cfg_attr(not(windows), allow(dead_code))]
mod download;
#[cfg_attr(not(windows), allow(dead_code))]
mod write;
#[cfg(windows)]
mod ui;

use std::io::{self, Write as _};
use std::path::PathBuf;

use aos_installer_core::model::StagingManifest;

use diskplan::{plan_stage, render_diff, VolumeCap};

pub struct Args {
    pub cli: bool,
    /// 本地 staging.json（离线/逻辑壳模式）；缺省时从源拉取
    pub manifest: Option<PathBuf>,
    pub sources: Vec<String>,
    pub cache_dir: PathBuf,
    pub disk: Option<u32>,
    /// 非 Windows 逻辑壳：磁盘模型 JSON
    pub disk_json: Option<PathBuf>,
    /// 非 Windows 逻辑壳：可压缩卷列表 JSON
    pub vols_json: Option<PathBuf>,
    pub dry_run: bool,
    pub yes: bool,
    pub reboot: bool,
}

fn default_cache() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("aos")
        .join("staging")
}

pub fn parse_args() -> Result<Args, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        cli: false,
        manifest: None,
        sources: download::default_sources(),
        cache_dir: default_cache(),
        disk: None,
        disk_json: None,
        vols_json: None,
        dry_run: false,
        yes: false,
        reboot: false,
    };
    let mut i = 0;
    while i < argv.len() {
        let next = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            argv.get(*i).cloned().ok_or("缺少参数值".to_string())
        };
        match argv[i].as_str() {
            "--cli" => a.cli = true,
            "--manifest" => a.manifest = Some(PathBuf::from(next(&mut i)?)),
            "--sources" => {
                let raw = next(&mut i)?;
                a.sources = raw
                    .split(',')
                    .map(|s| s.trim().trim_end_matches('/').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if a.sources.is_empty() {
                    return Err("--sources 不能为空".into());
                }
            }
            "--cache-dir" => a.cache_dir = PathBuf::from(next(&mut i)?),
            "--disk" => {
                a.disk = Some(next(&mut i)?.parse().map_err(|_| "--disk 需要磁盘编号".to_string())?)
            }
            "--disk-json" => a.disk_json = Some(PathBuf::from(next(&mut i)?)),
            "--vols-json" => a.vols_json = Some(PathBuf::from(next(&mut i)?)),
            "--dry-run" => a.dry_run = true,
            "--yes" => a.yes = true,
            "--reboot" => a.reboot = true,
            "-h" | "--help" => {
                println!(
                    "用法: aos-winboot [--cli] [选项]\n\
                     \x20 --cli             无人值守命令行（默认 Windows 走图形向导）\n\
                     \x20 --manifest <f>    本地 staging.json（跳过在线拉取）\n\
                     \x20 --sources <u,..>  下载源（默认内网 164 优先、公网兜底）\n\
                     \x20 --cache-dir <d>   下载缓存目录\n\
                     \x20 --disk <n>        目标物理盘编号\n\
                     \x20 --disk-json <f>   非 Windows 逻辑壳：磁盘模型\n\
                     \x20 --vols-json <f>   非 Windows 逻辑壳：可压缩卷\n\
                     \x20 --dry-run         只输出规划与 diskpart 脚本，不写盘\n\
                     \x20 --yes             跳过二次确认\n\
                     \x20 --reboot          执行完成后自动重启"
                );
                std::process::exit(0);
            }
            other => return Err(format!("未知参数: {other}")),
        }
        i += 1;
    }
    Ok(a)
}

pub fn load_manifest(a: &Args) -> Result<StagingManifest, String> {
    match &a.manifest {
        Some(p) => {
            let s = std::fs::read_to_string(p).map_err(|e| format!("读取 {} 失败: {e}", p.display()))?;
            StagingManifest::from_json(&s)
        }
        None => download::fetch_manifest(&a.sources, &a.cache_dir),
    }
}

pub fn confirm(prompt: &str, yes: bool) -> Result<bool, String> {
    if yes {
        return Ok(true);
    }
    print!("{prompt}");
    io::stdout().flush().ok();
    let mut line = String::new();
    io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(line.trim() == "YES")
}

/// 非 Windows 逻辑壳：验证 diskplan/download 纯逻辑（macOS 上可跑）。
#[cfg_attr(windows, allow(dead_code))]
fn run_logic_shell(a: &Args) -> Result<(), String> {
    let m = load_manifest(a)?;
    println!(
        "staging.json: v{} kernel={} 暂存镜像 {:.1} GiB (sha {}…) 需要总空间 {:.1} GiB",
        m.version,
        m.kernel,
        m.stage_img_bytes as f64 / (1u64 << 30) as f64,
        &m.stage_img_sha256[..12.min(m.stage_img_sha256.len())],
        m.required_bytes() as f64 / (1u64 << 30) as f64,
    );
    let dj = a
        .disk_json
        .as_ref()
        .ok_or("逻辑壳模式需要 --disk-json（Windows 请用 --cli 走真实磁盘枚举）")?;
    let json = std::fs::read_to_string(dj).map_err(|e| format!("读取磁盘模型失败: {e}"))?;
    let disk = diskplan::disk_from_json(&dj.display().to_string(), &json)?;

    let vols: Vec<VolumeCap> = match &a.vols_json {
        Some(p) => {
            let s = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
            serde_json::from_str(&s).map_err(|e| format!("vols json 解析失败: {e}"))?
        }
        None => Vec::new(),
    };
    let plan = plan_stage(&disk, &vols, &m);
    println!("\n== 分区变更 diff ==\n{}", render_diff(&disk, &vols, &plan, &m));
    if plan.feasible {
        println!(
            "== diskpart 脚本 ==\n{}",
            diskplan::diskpart_script(a.disk.unwrap_or(0), &disk, &plan)?
        );
    }
    Ok(())
}

#[cfg(windows)]
fn run_cli(a: &Args) -> Result<(), String> {
    use aos_installer_core::grub;
    use write::win;

    if !a.dry_run {
        win::ensure_admin()?;
        let st = win::pause_defrag();
        eprintln!("碎片整理服务 defragsvc：{st}");
        let (uefi, gpt, sb) = win::preflight()?;
        if !uefi || !gpt {
            return Err("当前系统不是 UEFI + GPT 启动，无法使用免 U 盘安装".into());
        }
        eprintln!("Secure Boot：{}", if sb { "已开启（Fedora shim 方案）" } else { "未开启" });
    }

    let m = load_manifest(a)?;
    let mut stage_path = a.cache_dir.join(download::STAGE_ZST);
    let mut esp_path = a.cache_dir.join(download::ESP_ZST);
    if !a.dry_run {
        for t in download::targets(&m) {
            eprintln!(
                "下载 {}（{}）",
                t.name,
                t.size
                    .map(|s| format!("{:.1} GiB", s as f64 / (1u64 << 30) as f64))
                    .unwrap_or_else(|| "大小以服务器为准".into())
            );
            let path = download::download(&a.sources, &t, &a.cache_dir, &mut |done, total| {
                match total {
                    Some(tt) => eprint!(
                        "\r  {:.2}/{:.2} GiB",
                        done as f64 / (1u64 << 30) as f64,
                        tt as f64 / (1u64 << 30) as f64
                    ),
                    None => eprint!("\r  {:.2} GiB", done as f64 / (1u64 << 30) as f64),
                }
                io::stdout().flush().ok();
            })?;
            eprintln!("\n  完成：{}", path.display());
            if t.name == download::STAGE_ZST {
                stage_path = path;
            } else {
                esp_path = path;
            }
        }
        // 解出签名 shim/grub（ESP 投放源）
        let efi_dir = a.cache_dir.join("esp");
        let wanted: Vec<&str> = grub::esp_efi_files().iter().map(|(s, _)| *s).collect();
        write::extract_esp_efi(&esp_path, &efi_dir, &wanted)?;
    }

    let disks = win::enumerate_disks();
    if disks.is_empty() {
        return Err("没有可访问的物理盘（需要管理员权限）".into());
    }
    let target = match a.disk {
        Some(n) => disks.into_iter().find(|d| d.number == n).ok_or(format!("磁盘 {n} 不存在"))?,
        None => disks
            .iter()
            .find(|d| d.is_system)
            .cloned()
            .ok_or("无法确定系统盘，请用 --disk 指定")?,
    };
    eprintln!(
        "目标盘：磁盘 {}（{}，{:.0} GiB）{}",
        target.number,
        target.model,
        target.info.size as f64 / (1u64 << 30) as f64,
        if target.is_system {
            " [系统盘：仅动空闲区，写入范围受限]"
        } else {
            " [非系统盘]"
        }
    );
    let vols = win::volume_caps(target.number);
    let plan = plan_stage(&target.info, &vols, &m);
    println!("\n== 分区变更 diff ==\n{}", render_diff(&target.info, &vols, &plan, &m));
    if !plan.feasible {
        return Err(format!("空间不足：还缺 {:.1} GiB", plan.shortfall_bytes as f64 / (1u64 << 30) as f64));
    }
    if a.dry_run {
        println!(
            "== diskpart 脚本 ==\n{}",
            diskplan::diskpart_script(target.number, &target.info, &plan)?
        );
        return Ok(());
    }
    if !confirm("\n高危操作：将修改分区表并直写磁盘。输入 YES 继续：", a.yes)? {
        return Err("用户取消".into());
    }

    let efi_dir = a.cache_dir.join("esp");
    win::execute_all(
        &write::win::ExecOpts {
            disk_number: target.number,
            disk: &target.info,
            plan: &plan,
            manifest: &m,
            stage_zst: &stage_path,
            efi_dir: &efi_dir,
            skip_partition: false,
        },
        |stage, pct| eprintln!("[{pct:3}%] {stage}"),
    )?;
    win::resume_defrag();
    println!("\n完成。重启后将自动进入 AOS setup 向导（\\EFI\\BOOT\\BOOTX64.EFI fallback 接管）。");
    // --yes 视为完全无人值守：未显式 --reboot 就不弹交互确认（管道 stdin 会挂死）
    if a.reboot || (!a.yes && confirm("现在重启？输入 YES：", false)?) {
        win::reboot()?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_cli(_a: &Args) -> Result<(), String> {
    Err("本平台不支持写盘操作；逻辑壳请用 --manifest/--disk-json 运行".into())
}

fn main() {
    let args = parse_args().unwrap_or_else(|e| {
        eprintln!("{e}\n用 --help 查看用法");
        std::process::exit(2);
    });
    #[cfg(windows)]
    {
        if !args.cli {
            ui::run(args);
            return;
        }
        if let Err(e) = run_cli(&args) {
            // 此路径必为 --cli（非 cli 已走 ui::run）：错误必须进 stderr，
            // MessageBox 在无控制台会话（SSH/计划任务）会永久阻塞且无人可见
            eprintln!("aos-winboot 失败：{e}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        let r = if args.disk_json.is_some() || args.manifest.is_some() {
            run_logic_shell(&args)
        } else if args.cli {
            run_cli(&args)
        } else {
            println!("aos-winboot 是 Windows 端安装工具；非 Windows 平台提供逻辑壳：");
            println!("  --manifest staging.json --disk-json disk.json [--vols-json vols.json]");
            return;
        };
        if let Err(e) = r {
            eprintln!("失败：{e}");
            std::process::exit(1);
        }
    }
}
