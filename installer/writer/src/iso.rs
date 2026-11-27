use std::fs::{self, File};
use std::io::{self, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::state::{detail, log, stage, Shared};
use crate::win::{self, Layout};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// 默认走 nomodeset：部分 Intel Xe 机型（如华为笔记本）内核对 eDP 的 KMS 会黑屏，
// 安装器只需要软件渲染；保留第二个 entry 供正常机型使用。
const GRUB_CFG: &str = "\
set timeout=2
set default=0
search --no-floppy --label AOSLIVE --set=root
menuentry 'AOS Installer' {
    linux /live/vmlinuz root=live:LABEL=AOSLIVE rd.live.image rd.live.overlay.overlayfs=1 rw quiet loglevel=3 console=tty0 console=ttyS0,115200 enforcing=0 nomodeset
    initrd /live/initrd.img
}
menuentry 'AOS Installer (KMS graphics)' {
    linux /live/vmlinuz root=live:LABEL=AOSLIVE rd.live.image rd.live.overlay.overlayfs=1 rw quiet loglevel=3 console=tty0 console=ttyS0,115200 enforcing=0
    initrd /live/initrd.img
}
";

pub fn stage_iso(iso: &Path, layout: &Layout, shared: &Shared) -> Result<(), String> {
    stage(shared, "挂载安装镜像", 52);
    let iso_drive = win::mount_iso(iso)?;
    detail(shared, format!("ISO 已挂载到 {iso_drive}:"));

    let result = copy_files(iso_drive, layout, shared);

    let _ = win::dismount_iso(iso);
    result
}

fn copy_files(iso_drive: char, layout: &Layout, shared: &Shared) -> Result<(), String> {
    let src = format!("{iso_drive}:\\");
    let dst = format!("{}:\\", layout.drive);
    stage(shared, "复制安装文件（约 3.7 GB，需要几分钟）", 55);
    detail(shared, format!("{src} → {dst}"));

    let status = Command::new("robocopy")
        .arg(&src)
        .arg(&dst)
        .args(["/E", "/NFL", "/NDL", "/NJH", "/NJS", "/R:1", "/W:1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("启动 robocopy 失败：{e}"))?;
    let code = status.code().unwrap_or(99);
    // robocopy：0–7 表示成功（1 表示复制了文件）
    if code > 7 {
        return Err(format!("复制安装文件失败（robocopy 退出码 {code}）"));
    }

    // ISO 里的目录/文件带只读属性，复制后要清掉，否则无法写入 EFI/fedora
    let attrib = format!("attrib -R -S -H '{dst}*.*' /S /D");
    let _ = win::run_script(&attrib, &[]);

    stage(shared, "写入 Secure Boot 引导文件", 82);
    detail(shared, "解压签名版 Fedora shim / grub");

    let dst_root = PathBuf::from(format!("{}:\\", layout.drive));
    let fedora = dst_root.join("EFI").join("fedora");
    fs::create_dir_all(&fedora).map_err(|e| format!("创建引导目录失败：{e}"))?;

    extract_signed_boot(&dst_root, &fedora)?;
    fs::write(fedora.join("grub.cfg"), GRUB_CFG)
        .map_err(|e| format!("写入 grub.cfg 失败：{e}"))?;

    let conf = format!(
        "AOS_TEMP_LABEL='AOSLIVE'\nAOS_FREE_START={}\nAOS_FREE_SIZE={}\n",
        layout.free_start, layout.free_size
    );
    fs::write(dst_root.join("aos-bootstrap.conf"), conf)
        .map_err(|e| format!("写入 aos-bootstrap.conf 失败：{e}"))?;

    log(
        shared,
        format!(
            "Free region: start={} sectors, size={} sectors ({:.1} GiB)",
            layout.free_start,
            layout.free_size,
            (layout.free_size as f64 * 512.0) / 1_073_741_824.0
        ),
    );
    Ok(())
}

fn extract_signed_boot(dst_root: &Path, fedora: &Path) -> Result<(), String> {
    let archive = dst_root.join("images").join("esp.tar.zst");
    let file = File::open(&archive)
        .map_err(|e| format!("打开 {} 失败：{e}", archive.display()))?;
    let decoder = ruzstd::StreamingDecoder::new(BufReader::new(file))
        .map_err(|e| format!("解压 esp.tar.zst 失败：{e}"))?;
    let mut tar = tar::Archive::new(decoder);

    let mut have_shim = false;
    let mut have_grub = false;
    let entries = tar.entries().map_err(|e| format!("读取 esp.tar.zst 失败：{e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("读取 esp.tar.zst 条目失败：{e}"))?;
        // tar 条目可能带 "./" 前缀（GNU tar 常见），先归一化再匹配
        let path = entry
            .path()
            .map_err(|e| format!("读取条目路径失败：{e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        let path = path.trim_start_matches("./");
        let name = match path {
            "EFI/fedora/shimx64.efi" => "shimx64.efi",
            "EFI/fedora/grubx64.efi" => "grubx64.efi",
            _ => continue,
        };
        let out = fedora.join(name);
        let mut file = File::create(&out)
            .map_err(|e| format!("创建 {} 失败：{e}", out.display()))?;
        io::copy(&mut entry, &mut file)
            .map_err(|e| format!("写入 {} 失败：{e}", out.display()))?;
        if name == "shimx64.efi" {
            have_shim = true;
        } else {
            have_grub = true;
        }
    }
    if !have_shim || !have_grub {
        return Err("esp.tar.zst 中缺少签名的 shimx64.efi / grubx64.efi".to_string());
    }
    Ok(())
}
