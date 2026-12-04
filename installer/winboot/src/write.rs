//! Windows 端磁盘/引导链操作 + 跨平台纯逻辑。
//!
//! 分工：
//! - 纯逻辑（GUID、EFI 启动变量序列化、esp.tar.zst 解包）跨平台可单测；
//! - cfg(windows) 部分：\\.\PhysicalDriveN 打开/锁卷/脱载、ruzstd 流式解压直写、
//!   ESP 卷挂载与文件投放（路径清单来自 core::grub，权威）、BitLocker 暂停/恢复、
//!   SetFirmwareEnvironmentVariable 写 BootNext + 永久项（尽力而为）。
//!
//! 硬规则（spec §3-C）：绝不触碰 Windows BCD；引导接管以 \EFI\BOOT\BOOTX64.EFI
//! fallback 路径为硬保证，NVRAM 项只是锦上添花。

use std::fs;
use std::io::{self, BufReader, Read};
use std::path::Path;

/// UEFI ESP 分区类型 GUID。core 已修正为真实值，此处保留别名供本 crate 使用。
pub const REAL_ESP_GUID: &str = aos_installer_core::partition::ESP_GUID;

/// UEFI 全局变量命名空间 {8be4df61-93ca-11d2-aa0d-00e098032b8c}
pub const EFI_GLOBAL_GUID: &str = "{8be4df61-93ca-11d2-aa0d-00e098032b8c}";

// =====================================================================
// 跨平台纯逻辑
// =====================================================================

/// 标准 GUID 字符串（data1/2/3 小端、data4 原序），与 core::partition 常量同格式。
pub fn fmt_guid(data1: u32, data2: u16, data3: u16, d4: &[u8; 8]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{}",
        data1,
        data2,
        data3,
        d4[0],
        d4[1],
        d4[2..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join("")
    )
}

/// 解析 GUID 字符串（容忍大括号与大小写）。
pub fn parse_guid(s: &str) -> Option<(u32, u16, u16, [u8; 8])> {
    let t = s.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let g4 = u16::from_str_radix(parts[3], 16).ok()?;
    if parts[4].len() != 12 {
        return None;
    }
    let mut d4 = [0u8; 8];
    d4[0] = (g4 >> 8) as u8;
    d4[1] = g4 as u8;
    for i in 0..6 {
        d4[2 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
    }
    Some((d1, d2, d3, d4))
}

/// 设备路径：HARDDISK(4,1) + FILEPATH(4,4) + END(0x7FFF)，UEFI 规范布局。
pub fn efi_device_path(
    partition_num: u32,
    start_lba: u64,
    count_sectors: u64,
    part_guid: &str,
    file_path: &str,
) -> Result<Vec<u8>, String> {
    let (d1, d2, d3, d4) = parse_guid(part_guid).ok_or_else(|| format!("非法分区 GUID: {part_guid}"))?;
    let mut hd = vec![0u8; 42];
    hd[0] = 0x04;
    hd[1] = 0x01;
    hd[2] = 42;
    hd[3] = 0;
    hd[4..8].copy_from_slice(&partition_num.to_le_bytes());
    hd[8..16].copy_from_slice(&start_lba.to_le_bytes());
    hd[16..24].copy_from_slice(&count_sectors.to_le_bytes());
    hd[24..28].copy_from_slice(&d1.to_le_bytes());
    hd[28..30].copy_from_slice(&d2.to_le_bytes());
    hd[30..32].copy_from_slice(&d3.to_le_bytes());
    hd[32..40].copy_from_slice(&d4);
    // 子设备路径必须 4 字节对齐：42 → 补 2 字节
    hd[40] = 0;
    hd[41] = 0;

    let p = utf16z(file_path);
    let flen = 4 + p.len() * 2;
    if flen > u16::MAX as usize {
        return Err("文件路径过长".into());
    }
    let mut fp = Vec::with_capacity(flen);
    fp.extend_from_slice(&[0x04, 0x04, (flen & 0xff) as u8, (flen >> 8) as u8]);
    for c in p {
        fp.extend_from_slice(&c.to_le_bytes());
    }

    let mut out = hd;
    out.extend(fp);
    out.extend_from_slice(&[0x7f, 0xff, 0x04, 0x00]);
    Ok(out)
}

/// UTF-16 + NUL 终止。
pub fn utf16z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// EFI_LOAD_OPTION：Attributes(1=ACTIVE) + FilePathListLength + Reserved + 描述 + 路径。
pub fn efi_load_option(
    desc: &str,
    partition_num: u32,
    start_lba: u64,
    count_sectors: u64,
    part_guid: &str,
    file_path: &str,
) -> Result<Vec<u8>, String> {
    let dp = efi_device_path(partition_num, start_lba, count_sectors, part_guid, file_path)?;
    let mut b = Vec::new();
    b.extend_from_slice(&1u32.to_le_bytes()); // LOAD_OPTION_ACTIVE
    b.extend_from_slice(&(dp.len() as u16).to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    for c in utf16z(desc) {
        b.extend_from_slice(&c.to_le_bytes());
    }
    b.extend_from_slice(&dp);
    Ok(b)
}

/// 从 Boot#### 变量原始字节里取描述字符串（用于识别本工具已建项）。
pub fn load_option_description(raw: &[u8]) -> Option<String> {
    if raw.len() < 8 {
        return None;
    }
    let path_len = u16::from_le_bytes([raw[4], raw[5]]) as usize;
    let mut u = Vec::new();
    let mut i = 8;
    while i + 1 < raw.len() - path_len {
        let c = u16::from_le_bytes([raw[i], raw[i + 1]]);
        i += 2;
        if c == 0 {
            break;
        }
        u.push(c);
    }
    String::from_utf16(&u).ok()
}

pub fn parse_boot_order(raw: &[u8]) -> Vec<u16> {
    raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

pub fn boot_order_bytes(order: &[u16]) -> Vec<u8> {
    let mut b = Vec::with_capacity(order.len() * 2);
    for n in order {
        b.extend_from_slice(&n.to_le_bytes());
    }
    b
}

pub fn boot_next_bytes(num: u16) -> Vec<u8> {
    num.to_le_bytes().to_vec()
}

/// 从 esp.tar.zst（ruzstd 流式）解出指定条目到 out 目录，保留相对路径。
/// wanted 用 core::grub::esp_efi_files 的源路径列（EFI/fedora/shimx64.efi 等）。
pub fn extract_esp_efi(zst: &Path, out: &Path, wanted: &[&str]) -> Result<(), String> {
    let f = fs::File::open(zst).map_err(|e| format!("打开 {} 失败: {e}", zst.display()))?;
    let dec = ruzstd::StreamingDecoder::new(BufReader::new(f))
        .map_err(|e| format!("解压 {} 失败: {e}", zst.display()))?;
    extract_efi_from_tar(dec, out, wanted)
}

/// tar 层拆出来（无压缩输入即可跨平台单测）。
pub fn extract_efi_from_tar<R: Read>(r: R, out: &Path, wanted: &[&str]) -> Result<(), String> {
    let mut ar = tar::Archive::new(r);
    let mut found: Vec<String> = Vec::new();
    let entries = ar.entries().map_err(|e| format!("读取 esp.tar 失败: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("读取 esp.tar 条目失败: {e}"))?;
        // GNU tar 常带 "./" 前缀，归一化（v1 教训）
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string();
        if !wanted.contains(&path.as_str()) {
            continue;
        }
        let dst = out.join(&path);
        if let Some(dir) = dst.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("创建 {} 失败: {e}", dir.display()))?;
        }
        let mut file = fs::File::create(&dst).map_err(|e| format!("创建 {} 失败: {e}", dst.display()))?;
        io::copy(&mut entry, &mut file).map_err(|e| format!("写入 {} 失败: {e}", dst.display()))?;
        found.push(path);
    }
    for w in wanted {
        if !found.iter().any(|f| f == *w) {
            return Err(format!("esp.tar 中缺少 {w}（签名 shim/grub 不完整）"));
        }
    }
    Ok(())
}



// =====================================================================
// 纯逻辑单测
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_roundtrip() {
        let g = REAL_ESP_GUID;
        let (d1, d2, d3, d4) = parse_guid(g).unwrap();
        assert_eq!(fmt_guid(d1, d2, d3, &d4), g);
        let (d1, d2, d3, d4) = parse_guid("{C12A7328-F81F-11D2-BA4B-00A0C93EC93B}").unwrap();
        assert_eq!(fmt_guid(d1, d2, d3, &d4), g);
        assert!(parse_guid("nope").is_none());
    }

    #[test]
    fn efi_load_option_layout() {
        let raw = efi_load_option("AOS Setup", 3, 0x1000, 0x20000, REAL_ESP_GUID, "\\EFI\\BOOT\\BOOTX64.EFI").unwrap();
        // Attributes = LOAD_OPTION_ACTIVE
        assert_eq!(&raw[0..4], &[1, 0, 0, 0]);
        let path_len = u16::from_le_bytes([raw[4], raw[5]]) as usize;
        // 尾部是设备路径，以 END(0x7fff) 结构收尾
        assert_eq!(&raw[raw.len() - 4..], &[0x7f, 0xff, 0x04, 0x00]);
        let dp = &raw[raw.len() - path_len..];
        assert_eq!(dp[0], 0x04); // MEDIA_DEVICE_PATH
        assert_eq!(dp[1], 0x01); // HARDDISK
        assert_eq!(&dp[2..4], &[42, 0]);
        assert_eq!(u32::from_le_bytes([dp[4], dp[5], dp[6], dp[7]]), 3);
        assert_eq!(u64::from_le_bytes(dp[8..16].try_into().unwrap()), 0x1000);
        // 描述可回读
        assert_eq!(load_option_description(&raw).as_deref(), Some("AOS Setup"));
    }

    #[test]
    fn boot_order_serde() {
        let order = vec![0x0001u16, 0x2003, 0xffff];
        let b = boot_order_bytes(&order);
        assert_eq!(parse_boot_order(&b), order);
        assert_eq!(boot_next_bytes(0x2003), [0x03, 0x20]);
    }

    /// 手工构造一个最小 tar（ustar）验证解包与 "./" 前缀归一化。
    fn tar_header(name: &str, size: usize) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[135] = 0;
        h[156] = b'0'; // typeflag regular
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        // checksum：按规范先把 [148..156) 置空格再求和
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        h[154] = 0;
        h[155] = b' ';
        h
    }

    #[test]
    fn extract_efi_from_tar_picks_wanted() {
        let mut blob: Vec<u8> = Vec::new();
        let shim = b"SHIM".to_vec();
        blob.extend(tar_header("./EFI/fedora/shimx64.efi", shim.len()));
        blob.extend(&shim);
        blob.resize((blob.len() + 511) / 512 * 512, 0);
        let grub = b"GRUB".to_vec();
        blob.extend(tar_header("./EFI/fedora/grubx64.efi", grub.len()));
        blob.extend(&grub);
        blob.resize((blob.len() + 511) / 512 * 512, 0);
        let fake_bootmgr = b"FAKE-WINDOWS-BOOTMGR";
        blob.extend(tar_header("./EFI/Microsoft/Boot/bootmgfw.efi", fake_bootmgr.len()));
        blob.extend(fake_bootmgr);
        blob.resize((blob.len() + 511) / 512 * 512, 0);
        blob.extend([0u8; 1024]); // tar 结尾

        let out = std::env::temp_dir().join(format!("aos-wb-esp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        let wanted: Vec<&str> = aos_installer_core::grub::esp_efi_files().iter().map(|(s, _)| *s).collect();
        extract_efi_from_tar(&blob[..], &out, &wanted).unwrap();
        assert_eq!(fs::read(out.join("EFI/fedora/shimx64.efi")).unwrap(), shim);
        assert_eq!(fs::read(out.join("EFI/fedora/grubx64.efi")).unwrap(), grub);
        assert!(!out.join("EFI/Microsoft").exists(), "白名单解包不得提取 Microsoft 目录");
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn extract_missing_entry_errors() {
        let blob = [0u8; 1024];
        let out = std::env::temp_dir().join(format!("aos-wb-esp-miss-{}", std::process::id()));
        let r = extract_efi_from_tar(&blob[..], &out, &["EFI/fedora/shimx64.efi"]);
        assert!(r.unwrap_err().contains("shimx64.efi"));
    }
}

// =====================================================================
// Windows 专属：物理盘 / ESP / BitLocker / 固件变量
// =====================================================================

#[cfg(windows)]
pub mod win {
    use std::ffi::c_void;
    use std::fs;
    use std::io::{BufReader, Read, Write};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use sha2::{Digest, Sha256};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LUID,
    };
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, FlushFileBuffers,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, SetFilePointerEx, WriteFile, FILE_ATTRIBUTE_NORMAL,
        FILE_BEGIN, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        DISK_GEOMETRY_EX, DRIVE_LAYOUT_INFORMATION_EX, FSCTL_ALLOW_EXTENDED_DASD_IO,
        FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
        IOCTL_DISK_GET_DRIVE_LAYOUT_EX, PARTITION_INFORMATION_EX, PARTITION_STYLE_GPT,
        VOLUME_DISK_EXTENTS,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::System::WindowsProgramming::{
        GetFirmwareEnvironmentVariableW, SetFirmwareEnvironmentVariableExW,
    };

    use aos_installer_core::grub;
    use aos_installer_core::model::StagingManifest;
    use aos_installer_core::partition::{DiskInfo, PartInfo, SECTOR};

    use crate::diskplan::{StagePlan, VolumeCap, WinDisk};
    use crate::write::{
        boot_next_bytes, boot_order_bytes, efi_load_option, fmt_guid, load_option_description,
        parse_boot_order, utf16z, REAL_ESP_GUID,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    static LOG: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

    /// 进程内操作日志（UI/CLI 共用；同时回显到 stderr 便于无人值守采集）。
    pub fn log_line(msg: impl Into<String>) {
        let line = msg.into();
        eprintln!("[winboot] {line}");
        LOG.get_or_init(|| Mutex::new(Vec::new())).lock().map(|mut v| v.push(line)).ok();
    }

    #[allow(dead_code)]
    pub fn log_dump() -> Vec<String> {
        LOG.get().map(|m| m.lock().map(|v| v.clone()).unwrap_or_default()).unwrap_or_default()
    }

    fn wide(s: &str) -> Vec<u16> {
        utf16z(s)
    }

    /// 执行 PowerShell（带 UTF-8 BOM，v1 已验证的中文兼容方案）。
    pub fn run_script(text: &str, envs: &[(&str, String)]) -> Result<String, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("aos-{}-{stamp}.ps1", std::process::id()));
        {
            let mut f = fs::File::create(&path).map_err(|e| format!("创建临时脚本失败：{e}"))?;
            f.write_all(b"\xEF\xBB\xBF")
                .and_then(|_| f.write_all(text.as_bytes()))
                .map_err(|e| format!("写入临时脚本失败：{e}"))?;
        }
        let mut cmd = Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&path)
            .creation_flags(CREATE_NO_WINDOW);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output();
        let _ = fs::remove_file(&path);
        let out = out.map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        if let Some(err) = stdout.lines().find_map(|l| l.strip_prefix("error=")) {
            return Err(err.trim().to_string());
        }
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            let raw = if stdout.trim().is_empty() { stderr } else { stdout };
            let first = raw
                .split("#< CLIXML")
                .next()
                .unwrap_or("")
                .lines()
                .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("+ "))
                .unwrap_or("PowerShell 执行失败")
                .to_string();
            return Err(first);
        }
        Ok(stdout)
    }

    /// 普通权限打不开 PhysicalDrive0，以此判管理员（v1 已验证）。
    pub fn is_admin() -> bool {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(r"\\.\PhysicalDrive0")
            .is_ok()
    }

    /// 非管理员时经 UAC 重新拉起自身。
    pub fn ensure_admin() -> Result<(), String> {
        if is_admin() {
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径：{e}"))?;
        let path = exe.to_string_lossy().replace('\'', "''");
        run_script(&format!("Start-Process -FilePath '{path}' -Verb RunAs"), &[])?;
        std::process::exit(0);
    }

    pub fn message(text: &str) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let t = wide(text);
        let title = wide("AOS 安装向导");
        unsafe {
            MessageBoxW(std::ptr::null_mut(), t.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }

    // ---------------- 物理盘 ----------------

    /// \\.\PhysicalDriveN 句柄 + 已锁定的卷句柄。Drop 时释放。
    pub struct DiskHandle {
        pub number: u32,
        h: HANDLE,
        locked: Vec<HANDLE>,
    }

    impl DiskHandle {
        pub fn open(number: u32) -> Result<Self, String> {
            let name = wide(&format!("\\\\.\\PhysicalDrive{number}"));
            let h = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    0x8000_0000 | 0x4000_0000, // GENERIC_READ | GENERIC_WRITE
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if h == INVALID_HANDLE_VALUE {
                return Err(format!(
                    "打开 PhysicalDrive{number} 失败（Win32 {}）",
                    unsafe { GetLastError() }
                ));
            }
            Ok(Self { number, h, locked: Vec::new() })
        }

        fn ioctl_in(&self, code: u32, out: &mut [u8], input: Option<&[u8]>) -> Result<(), String> {
            let mut ret = 0u32;
            let (ip, il) = match input {
                Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
                None => (std::ptr::null(), 0),
            };
            let ok = unsafe {
                DeviceIoControl(
                    self.h,
                    code,
                    ip,
                    il,
                    out.as_mut_ptr() as *mut c_void,
                    out.len() as u32,
                    &mut ret,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(format!("IOCTL {code:#x} 失败（Win32 {}）", unsafe { GetLastError() }));
            }
            Ok(())
        }

        pub fn geometry(&self) -> Result<(u64, u32), String> {
            let mut geo: DISK_GEOMETRY_EX = unsafe { std::mem::zeroed() };
            let buf = unsafe {
                std::slice::from_raw_parts_mut(
                    &mut geo as *mut _ as *mut u8,
                    std::mem::size_of::<DISK_GEOMETRY_EX>(),
                )
            };
            self.ioctl_in(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, buf, None)?;
            let sector = geo.Geometry.BytesPerSector;
            let sector = if sector == 0 { 512 } else { sector };
            Ok((geo.DiskSize.max(0) as u64, sector))
        }

        /// 读 GPT 分区表 → core::partition 模型（含分区名与类型 GUID，安全校验依据）。
        pub fn layout(&self) -> Result<DiskInfo, String> {
            let (size, sector) = self.geometry()?;
            let n = 512usize;
            let bytes = std::mem::size_of::<DRIVE_LAYOUT_INFORMATION_EX>()
                + (n - 1) * std::mem::size_of::<PARTITION_INFORMATION_EX>();
            let mut buf = vec![0u8; bytes];
            self.ioctl_in(IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &mut buf, None)?;
            let lay = unsafe { &*(buf.as_ptr() as *const DRIVE_LAYOUT_INFORMATION_EX) };
            if lay.PartitionStyle != PARTITION_STYLE_GPT as u32 {
                return Err(format!(
                    "磁盘 {} 不是 GPT 分区表（style={}），winboot 仅支持 UEFI+GPT",
                    self.number, lay.PartitionStyle
                ));
            }
            let count = (lay.PartitionCount as usize).min(n);
            let base = &raw const lay.PartitionEntry as *const PARTITION_INFORMATION_EX;
            let entries = unsafe { std::slice::from_raw_parts(base, count) };
            let mut parts = Vec::new();
            for e in entries {
                if e.PartitionLength == 0 {
                    continue; // 空槽
                }
                let gpt = unsafe { e.Anonymous.Gpt };
                let name = {
                    let mut u = Vec::new();
                    for &c in &gpt.Name {
                        if c == 0 {
                            break;
                        }
                        u.push(c);
                    }
                    String::from_utf16_lossy(&u)
                };
                parts.push(PartInfo {
                    num: e.PartitionNumber,
                    start: e.StartingOffset.max(0) as u64 / sector as u64,
                    size: e.PartitionLength.max(0) as u64 / sector as u64,
                    name,
                    type_guid: fmt_guid(
                        gpt.PartitionType.data1,
                        gpt.PartitionType.data2,
                        gpt.PartitionType.data3,
                        &gpt.PartitionType.data4,
                    ),
                    fstype: None,
                });
            }
            Ok(DiskInfo { path: format!("\\\\.\\PhysicalDrive{}", self.number), size, parts })
        }

        /// 锁定并脱载目标盘上的所有卷（含无盘符的 ESP/恢复卷），
        /// 再开 EXTENDED_DASD_IO 允许绕过文件系统缓存直写扇区。
        pub fn lock_volumes(&mut self) -> Result<usize, String> {
            let mut locked = 0usize;
            let mut buf = [0u16; 64];
            let hfind = unsafe { FindFirstVolumeW(buf.as_mut_ptr(), buf.len() as u32) };
            if hfind == INVALID_HANDLE_VALUE {
                return Err(format!("枚举卷失败（Win32 {}）", unsafe { GetLastError() }));
            }
            loop {
                let name: Vec<u16> = buf
                    .iter()
                    .copied()
                    .take_while(|c| *c != 0)
                    .chain(std::iter::once(0))
                    .collect();
                if let Some(vh) = self.open_volume(name.as_ptr()) {
                    if self.volume_on_disk(vh) {
                        match self.lock_and_dismount(vh) {
                            Ok(()) => {
                                self.locked.push(vh);
                                locked += 1;
                            }
                            Err(e) => {
                                log_line(format!("锁卷失败（继续尝试）：{e}"));
                                unsafe { CloseHandle(vh) };
                            }
                        }
                    } else {
                        unsafe { CloseHandle(vh) };
                    }
                }
                let more = unsafe { FindNextVolumeW(hfind, buf.as_mut_ptr(), buf.len() as u32) };
                if more == 0 {
                    break;
                }
            }
            unsafe { FindVolumeClose(hfind) };
            // 允许对已脱载卷做扩展直写
            let _ = self.ioctl_in(FSCTL_ALLOW_EXTENDED_DASD_IO, &mut [0u8; 1], None);
            Ok(locked)
        }

        fn open_volume(&self, name: *const u16) -> Option<HANDLE> {
            let h = unsafe {
                CreateFileW(
                    name,
                    0x8000_0000 | 0x4000_0000,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if h == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(h)
            }
        }

        fn volume_on_disk(&self, vh: HANDLE) -> bool {
            let mut out = [0u8; 512];
            let mut ret = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    vh,
                    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                    std::ptr::null(),
                    0,
                    out.as_mut_ptr() as *mut c_void,
                    out.len() as u32,
                    &mut ret,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return false;
            }
            let ext = unsafe { &*(out.as_ptr() as *const VOLUME_DISK_EXTENTS) };
            let n = (ext.NumberOfDiskExtents as usize).min(8);
            let base = &raw const ext.Extents as *const windows_sys::Win32::System::Ioctl::DISK_EXTENT;
            unsafe { std::slice::from_raw_parts(base, n) }
                .iter()
                .any(|e| e.DiskNumber == self.number)
        }

        fn lock_and_dismount(&self, vh: HANDLE) -> Result<(), String> {
            let mut ret = 0u32;
            let mut last = 0u32;
            for _ in 0..3 {
                let ok = unsafe {
                    DeviceIoControl(
                        vh,
                        FSCTL_LOCK_VOLUME,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut ret,
                        std::ptr::null_mut(),
                    )
                };
                if ok != 0 {
                    let _ = unsafe {
                        DeviceIoControl(
                            vh,
                            FSCTL_DISMOUNT_VOLUME,
                            std::ptr::null(),
                            0,
                            std::ptr::null_mut(),
                            0,
                            &mut ret,
                            std::ptr::null_mut(),
                        )
                    };
                    return Ok(());
                }
                last = unsafe { GetLastError() };
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(format!("FSCTL_LOCK_VOLUME 失败（Win32 {last}）"))
        }

        /// 从 offset 起顺序写入 src 直到 EOF；progress 收到已写字节。
        pub fn write_at(
            &self,
            offset_bytes: u64,
            src: &mut dyn Read,
            mut on_progress: impl FnMut(u64),
        ) -> Result<u64, String> {
            if unsafe { SetFilePointerEx(self.h, offset_bytes as i64, std::ptr::null_mut(), FILE_BEGIN) } == 0 {
                return Err(format!("定位分区偏移失败（Win32 {}）", unsafe { GetLastError() }));
            }
            let mut buf = vec![0u8; 8 * 1024 * 1024];
            let mut done = 0u64;
            loop {
                let n = src.read(&mut buf).map_err(|e| format!("读取源数据失败: {e}"))?;
                if n == 0 {
                    break;
                }
                let mut off = 0usize;
                while off < n {
                    let mut written = 0u32;
                    let ok = unsafe {
                        WriteFile(
                            self.h,
                            buf[off..n].as_ptr(),
                            (n - off) as u32,
                            &mut written,
                            std::ptr::null_mut(),
                        )
                    };
                    if ok == 0 || written == 0 {
                        return Err(format!(
                            "写盘失败（Win32 {}，已写 {done} 字节）",
                            unsafe { GetLastError() }
                        ));
                    }
                    off += written as usize;
                }
                done += n as u64;
                on_progress(done);
            }
            if unsafe { FlushFileBuffers(self.h) } == 0 {
                return Err("落盘失败（FlushFileBuffers）".into());
            }
            Ok(done)
        }
    }

    impl Drop for DiskHandle {
        fn drop(&mut self) {
            // 关闭卷句柄即隐式解锁/重载；最后关盘
            for h in self.locked.drain(..) {
                unsafe { CloseHandle(h) };
            }
            unsafe { CloseHandle(self.h) };
        }
    }

    /// 枚举全部物理盘（含系统盘标记与型号）。
    pub fn enumerate_disks() -> Vec<WinDisk> {
        let sys = system_disk_number().ok();
        let models = disk_models();
        let mut out = Vec::new();
        for n in 0..64u32 {
            let disk = match DiskHandle::open(n) {
                Ok(d) => d,
                Err(_) => break, // 编号连续，遇到打不开的即停
            };
            let info = match disk.layout() {
                Ok(i) => i,
                Err(e) => {
                    log_line(format!("跳过磁盘 {n}: {e}"));
                    continue;
                }
            };
            out.push(WinDisk {
                number: n,
                model: models.get(&n).cloned().unwrap_or_else(|| format!("磁盘 {n}")),
                is_system: sys == Some(n),
                info,
            });
        }
        out
    }

    fn disk_models() -> std::collections::HashMap<u32, String> {
        let mut m = std::collections::HashMap::new();
        let script = "$ErrorActionPreference='SilentlyContinue'\n\
                      Get-Disk | ForEach-Object { Write-Output (\"{0}|{1}\" -f $_.Number, $_.FriendlyName) }\n";
        if let Ok(out) = run_script(script, &[]) {
            for line in out.lines() {
                if let Some((n, name)) = line.split_once('|') {
                    if let Ok(n) = n.trim().parse::<u32>() {
                        m.insert(n, name.trim().to_string());
                    }
                }
            }
        }
        m
    }

    pub fn system_disk_number() -> Result<u32, String> {
        let out = run_script(
            "$ErrorActionPreference='Stop'\n\
             (Get-Partition -DriveLetter C).DiskNumber\n",
            &[],
        )?;
        out.trim().lines().last().unwrap_or("").parse().map_err(|_| "无法确定系统盘编号".to_string())
    }

    /// 目标盘上可压缩卷画像（Get-PartitionSupportedSize，v1 已验证口径）。
    pub fn volume_caps(disk_number: u32) -> Vec<VolumeCap> {
        let script = format!(
            "$ErrorActionPreference='SilentlyContinue'\n\
             $d = {disk_number}\n\
             foreach ($p in Get-Partition -DiskNumber $d) {{\n\
             \x20 if (-not $p.DriveLetter) {{ continue }}\n\
             \x20 $v = Get-Volume -DriveLetter $p.DriveLetter -ErrorAction SilentlyContinue\n\
             \x20 if (-not $v -or $v.DriveType -ne 'Fixed') {{ continue }}\n\
             \x20 if ($v.FileSystem -notin @('NTFS','ReFS')) {{ continue }}\n\
             \x20 $s = Get-PartitionSupportedSize -DiskNumber $d -PartitionNumber $p.PartitionNumber -ErrorAction SilentlyContinue\n\
             \x20 if (-not $s) {{ continue }}\n\
             \x20 Write-Output (\"{{0}}|{{1}}|{{2}}|{{3}}\" -f $p.DriveLetter, $p.PartitionNumber, $p.Size, $s.SizeMin)\n\
             }}\n"
        );
        let mut out = Vec::new();
        if let Ok(text) = run_script(&script, &[]) {
            for line in text.lines() {
                let f: Vec<&str> = line.split('|').collect();
                if f.len() != 4 {
                    continue;
                }
                let ok = (|| {
                    Some(VolumeCap {
                        letter: f[0].trim().chars().next()?,
                        part_num: f[1].trim().parse().ok()?,
                        size_bytes: f[2].trim().parse().ok()?,
                        min_bytes: f[3].trim().parse().ok()?,
                    })
                })();
                if let Some(v) = ok {
                    out.push(v);
                }
            }
        }
        out
    }

    /// UEFI + GPT + Secure Boot 预检（spec §3-C 前提）。
    pub fn preflight() -> Result<(bool, bool, bool), String> {
        // 注意：这是普通字符串（非 format!），大括号必须单反写；
        // 写成 {{ }} 会被 PowerShell 解析成"try 块内未执行的脚本块"，检测恒为 0
        let script = "$ErrorActionPreference='SilentlyContinue'\n\
                      $sb = 0\n\
                      try { if (Confirm-SecureBootUEFI) { $sb = 1 } } catch {}\n\
                      $uefi = 0\n\
                      try { if ((bcdedit /enum '{current}' 2>$null | Out-String) -match 'winload\\.efi') { $uefi = 1 } } catch {}\n\
                      $gpt = 0\n\
                      try { if ((Get-Disk -Number (Get-Partition -DriveLetter C).DiskNumber).PartitionStyle -eq 'GPT') { $gpt = 1 } } catch {}\n\
                      Write-Output \"uefi=$uefi gpt=$gpt sb=$sb\"\n";
        let out = run_script(script, &[])?;
        let kv: Vec<(&str, &str)> = out
            .lines()
            .flat_map(|l| l.split_whitespace())
            .filter_map(|t| t.split_once('='))
            .collect();
        let g = |k: &str| kv.iter().any(|(a, b)| *a == k && *b == "1");
        Ok((g("uefi"), g("gpt"), g("sb")))
    }

    // ---------------- 暂存镜像直写 ----------------

    /// 打开物理盘 → 锁卷脱载 → ruzstd 流式解压 aos-stage.img.zst 直写分区起始偏移，
    /// 边写边对解压内容做 SHA256，与 staging.json 的 stage_img_sha256 终检（端到端）。
    pub fn write_stage_image(
        disk_number: u32,
        offset_bytes: u64,
        zst: &Path,
        m: &StagingManifest,
        mut progress: impl FnMut(u64),
    ) -> Result<(), String> {
        let mut disk = DiskHandle::open(disk_number)?;
        let n = disk.lock_volumes()?;
        log_line(format!("已锁定并脱载磁盘 {disk_number} 上的 {n} 个卷"));
        let f = fs::File::open(zst).map_err(|e| format!("打开暂存镜像失败: {e}"))?;
        let dec = ruzstd::StreamingDecoder::new(BufReader::new(f))
            .map_err(|e| format!("解压暂存镜像失败: {e}"))?;
        let mut hasher = Sha256::new();
        let mut src = HashingRead { r: Box::new(dec), h: &mut hasher };
        let done = disk.write_at(offset_bytes, &mut src, &mut progress)?;
        let got = format!("{:x}", hasher.finalize());
        if done < m.stage_img_bytes {
            return Err(format!(
                "暂存镜像写入不完整：{done} < {}",
                m.stage_img_bytes
            ));
        }
        if !got.eq_ignore_ascii_case(&m.stage_img_sha256) {
            return Err(format!(
                "暂存镜像解压后 SHA256 不符（期望 {}…，实际 {got}…），请删除缓存重新下载",
                &m.stage_img_sha256[..12.min(m.stage_img_sha256.len())]
            ));
        }
        log_line("暂存镜像直写完成，端到端 SHA256 校验通过");
        Ok(())
    }

    struct HashingRead<'a> {
        r: Box<dyn Read + Send>,
        h: &'a mut Sha256,
    }

    impl Read for HashingRead<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.r.read(buf)?;
            self.h.update(&buf[..n]);
            Ok(n)
        }
    }

    use std::io;

    // ---------------- ESP 投放 ----------------

    /// 目标盘上的 ESP（按真实 ESP GUID 判定）：(分区号, 起始字节, 长度字节, 分区 GUID)
    pub fn find_esp(disk_number: u32) -> Result<(u32, u64, u64, String), String> {
        let disk = DiskHandle::open(disk_number)?;
        let info = disk.layout()?;
        let (_, sector) = disk.geometry()?;
        for p in &info.parts {
            if p.type_guid.eq_ignore_ascii_case(REAL_ESP_GUID) {
                // Windows 侧拿不到分区 GUID（layout 只有类型），用分区号定位后由 PS 补
                let guid = esp_part_guid(disk_number, p.num)?;
                return Ok((p.num, p.start * sector as u64, p.size * sector as u64, guid));
            }
        }
        Err(format!("磁盘 {disk_number} 上没有 EFI 系统分区（ESP）"))
    }

    fn esp_part_guid(disk_number: u32, part_number: u32) -> Result<String, String> {
        let script = format!(
            "$ErrorActionPreference='Stop'\n\
             (Get-Partition -DiskNumber {disk_number} -PartitionNumber {part_number}).Guid\n"
        );
        Ok(run_script(&script, &[])?.trim().trim_start_matches('{').trim_end_matches('}').to_lowercase())
    }

    /// ESP 卷根路径（\\?\Volume{...}\，v1 已验证：不挂盘符避免尾反斜杠问题）。
    pub fn esp_volume_root(disk_number: u32, part_number: u32) -> Result<String, String> {
        // Win11 26100 已移除 Get-PartitionAccessPath，改走 Get-Volume 的 Path 属性
        // （同为 \\?\Volume{...}\ 卷 GUID 路径，不挂盘符避免尾反斜杠问题）
        let script = format!(
            "$ErrorActionPreference='Stop'\n\
             $v = Get-Partition -DiskNumber {disk_number} -PartitionNumber {part_number} | Get-Volume -ErrorAction Stop | Select-Object -First 1\n\
             if (-not $v -or -not $v.Path) {{ Write-Output 'error=ESP 没有卷路径'; exit 1 }}\n\
             Write-Output \"root=$($v.Path)\"\n"
        );
        let out = run_script(&script, &[])?;
        out.lines()
            .find_map(|l| l.strip_prefix("root="))
            .map(|s| s.trim().to_string())
            .ok_or_else(|| "未找到 ESP 卷路径".to_string())
    }

    /// 引导接管：shim→\EFI\BOOT\BOOTX64.EFI + grubx64 + 暂存 grub.cfg 多目录双写。
    /// 路径清单全部来自 core::grub（权威）；已存在的目标先备份为 *.aosbak。
    pub fn install_esp(esp_root: &Path, efi_dir: &Path) -> Result<(), String> {
        let cfg = grub::staging_cfg();
        for (src, dst) in grub::esp_efi_files() {
            let from = efi_dir.join(src);
            let to = esp_root.join(dst);
            if let Some(dir) = to.parent() {
                fs::create_dir_all(dir).map_err(|e| format!("创建 {} 失败: {e}", dir.display()))?;
            }
            let bak = esp_root.join(format!("{dst}.aosbak"));
            if to.exists() && !bak.exists() {
                fs::rename(&to, &bak).map_err(|e| format!("备份 {dst} 失败: {e}"))?;
            }
            fs::copy(&from, &to).map_err(|e| format!("写入 {dst} 失败: {e}"))?;
        }
        for t in grub::esp_cfg_targets() {
            let to = esp_root.join(t);
            // \EFI\BOOT 与 \EFI\fedora 必写（fallback 硬保证）；
            // 其余目录（如华为固件指向的 \EFI\aos）仅在已存在时接管，不无中生有。
            let must = t.starts_with("EFI/BOOT/") || t.starts_with("EFI/fedora/");
            if !must && !to.parent().map(|p| p.exists()).unwrap_or(false) {
                continue;
            }
            if let Some(dir) = to.parent() {
                fs::create_dir_all(dir).map_err(|e| format!("创建 {} 失败: {e}", dir.display()))?;
            }
            let bak = esp_root.join(format!("{t}.aosbak"));
            if to.exists() && !bak.exists() {
                fs::rename(&to, &bak).map_err(|e| format!("备份 {t} 失败: {e}"))?;
            }
            fs::write(&to, cfg.as_bytes()).map_err(|e| format!("写入 {t} 失败: {e}"))?;
        }
        Ok(())
    }

    // ---------------- BitLocker ----------------

    pub struct BitLockerVol {
        pub mount: String,
        pub protection_on: bool,
    }

    pub fn bitlocker_status() -> Result<Vec<BitLockerVol>, String> {
        let script = "$ErrorActionPreference='SilentlyContinue'\n\
                      Get-BitLockerVolume | ForEach-Object { Write-Output (\"{0}|{1}\" -f $_.MountPoint, $_.ProtectionStatus) }\n";
        let out = run_script(script, &[])?;
        let mut vols = Vec::new();
        for line in out.lines() {
            if let Some((mount, st)) = line.split_once('|') {
                vols.push(BitLockerVol {
                    mount: mount.trim().to_string(),
                    protection_on: st.trim().eq_ignore_ascii_case("On"),
                });
            }
        }
        Ok(vols)
    }

    /// 分区操作前暂停保护（RebootCount=2，回 Windows 自动恢复，spec §3-B）。
    pub fn bitlocker_pause(mount: &str) -> Result<(), String> {
        let script = format!(
            "$ErrorActionPreference='Stop'\n\
             try {{ Suspend-BitLocker -MountPoint '{mount}' -RebootCount 2 -Confirm:$false | Out-Null; Write-Output 'ok=1' }}\n\
             catch {{ manage-bde -protectors -disable '{mount}' -rebootcount 2 | Out-Null; Write-Output 'ok=1' }}\n"
        );
        run_script(&script, &[]).map(|_| ())
    }

    /// 安装收尾显式恢复（即便不调用，Windows 也会在下次启动自动恢复）。
    #[allow(dead_code)]
    pub fn bitlocker_resume(mount: &str) {
        let script = format!(
            "$ErrorActionPreference='SilentlyContinue'\n\
             Resume-BitLocker -MountPoint '{mount}' -ErrorAction SilentlyContinue | Out-Null\n\
             manage-bde -protectors -enable '{mount}' 2>$null | Out-Null\n"
        );
        let _ = run_script(&script, &[]);
    }

    // ---------------- 固件启动变量（efibootmgr 等价，绝不碰 BCD） ----------------

    fn enable_env_privilege() -> Result<(), String> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) } == 0 {
            return Err(format!("OpenProcessToken 失败（Win32 {}）", unsafe { GetLastError() }));
        }
        let se = wide("SeSystemEnvironmentPrivilege");
        let mut luid = LUID { LowPart: 0, HighPart: 0 };
        let ok = unsafe { LookupPrivilegeValueW(std::ptr::null(), se.as_ptr(), &mut luid) };
        if ok == 0 {
            unsafe { CloseHandle(token) };
            return Err(format!("LookupPrivilegeValue 失败（Win32 {}）", unsafe { GetLastError() }));
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        let ok = unsafe {
            AdjustTokenPrivileges(
                token,
                0,
                &tp,
                std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        let err = unsafe { GetLastError() };
        unsafe { CloseHandle(token) };
        if ok == 0 || err == 1300 {
            return Err("缺少 SeSystemEnvironmentPrivilege（需管理员）".into());
        }
        Ok(())
    }

    fn fw_get(name: &str) -> Option<Vec<u8>> {
        let wn = wide(name);
        let wg = wide(crate::write::EFI_GLOBAL_GUID);
        let n = unsafe {
            GetFirmwareEnvironmentVariableW(wn.as_ptr(), wg.as_ptr(), std::ptr::null_mut(), 0)
        };
        let size = if n == 0 {
            if unsafe { GetLastError() } != 122 {
                return None;
            } // ERROR_INSUFFICIENT_BUFFER → 需要缓冲区
            4096u32
        } else {
            n
        };
        let mut buf = vec![0u8; size.max(1) as usize];
        let got = unsafe {
            GetFirmwareEnvironmentVariableW(
                wn.as_ptr(),
                wg.as_ptr(),
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
            )
        };
        if got == 0 {
            return None;
        }
        buf.truncate(got as usize);
        Some(buf)
    }

    fn fw_set(name: &str, data: &[u8]) -> Result<(), String> {
        let wn = wide(name);
        let wg = wide(crate::write::EFI_GLOBAL_GUID);
        let ok = unsafe {
            SetFirmwareEnvironmentVariableExW(
                wn.as_ptr(),
                wg.as_ptr(),
                data.as_ptr() as *const c_void,
                data.len() as u32,
                7, // NV | BOOTSERVICES | RUNTIME
            )
        };
        if ok == 0 {
            return Err(format!("写 {name} 失败（Win32 {}）", unsafe { GetLastError() }));
        }
        Ok(())
    }

    /// 写 Boot####（指向 \EFI\BOOT\BOOTX64.EFI）+ BootOrder 置首 + BootNext。
    /// 尽力而为：华为固件可能拒绝 NVRAM 写入，fallback 路径才是硬保证（spec §3-C）。
    pub fn install_boot_vars(
        part_num: u32,
        start_lba: u64,
        sectors: u64,
        part_guid: &str,
    ) -> Result<u16, String> {
        enable_env_privilege()?;
        let mut order: Vec<u16> = fw_get("BootOrder").as_deref().map(parse_boot_order).unwrap_or_default();

        // 复用已有 "AOS Setup" 槽位，否则找空槽
        let mut num: Option<u16> = None;
        for &n in &order {
            if let Some(raw) = fw_get(&format!("Boot{n:04X}")) {
                if load_option_description(&raw).as_deref() == Some("AOS Setup") {
                    num = Some(n);
                    break;
                }
            }
        }
        let num = match num {
            Some(n) => n,
            None => (0x0000u16..0x1000)
                .find(|n| fw_get(&format!("Boot{n:04X}")).is_none())
                .ok_or("没有可用的 Boot#### 槽位")?,
        };

        let data = efi_load_option("AOS Setup", part_num, start_lba, sectors, part_guid, "\\EFI\\BOOT\\BOOTX64.EFI")?;
        fw_set(&format!("Boot{num:04X}"), &data)?;
        order.retain(|&x| x != num);
        order.insert(0, num);
        let _ = fw_set("BootOrder", &boot_order_bytes(&order)); // 失败不致命
        fw_set("BootNext", &boot_next_bytes(num))?;
        Ok(num)
    }

    // ---------------- 执行编排 ----------------

    /// 运行 diskpart 脚本（内容必须纯 ASCII）。
    ///
    /// 判定只看退出码：diskpart 的 stdout 是控制台 OEM 代码页（中文系统为 GBK），
    /// 用 UTF-8 解码必然乱码，任何关键字匹配都不可靠——真机事故：分区已删除成功，
    /// 中文"成功"提示解成乱码被判失败，安装中断在第一步。
    /// 操作效果由调用方重读分区表（IOCTL，语言无关）校验。
    pub fn diskpart(script: &str) -> Result<(), String> {
        let path = std::env::temp_dir().join(format!("aos-dp-{}.txt", std::process::id()));
        fs::write(&path, script).map_err(|e| format!("写 diskpart 脚本失败: {e}"))?;
        let out = Command::new("diskpart.exe")
            .args(["/s"])
            .arg(&path)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("启动 diskpart 失败: {e}"))?;
        let _ = fs::remove_file(&path);
        if !out.status.success() {
            return Err(format!(
                "diskpart 执行失败（exit {}）",
                out.status.code().map(|c| c.to_string()).unwrap_or_else(|| "未知".into())
            ));
        }
        Ok(())
    }

    /// 重读分区表，确认已无 AOS 残留分区（diskpart 删除后的事实校验）。
    /// 分区表刷新生效有短暂延迟，最多重试 10 次。
    pub fn assert_no_aos_leftovers(disk_number: u32) -> Result<(), String> {
        for _ in 0..10 {
            let layout = DiskHandle::open(disk_number)?.layout()?;
            let left: Vec<u32> = layout.parts.iter().filter(|p| p.is_aos()).map(|p| p.num).collect();
            if left.is_empty() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let layout = DiskHandle::open(disk_number)?.layout()?;
        let left: Vec<String> = layout
            .parts
            .iter()
            .filter(|p| p.is_aos())
            .map(|p| format!("p{}({})", p.num, p.name))
            .collect();
        Err(format!("残留分区未清除：{}", left.join(" ")))
    }

    /// 用 PowerShell `New-Partition -Offset` 在磁盘末尾建暂存分区。
    /// 背景：`diskpart create partition primary offset=` 在部分 Win11 上对任何 offset
    /// 都报"空间不足"（VDS bug），实测 New-Partition -Offset 正常。
    /// 幂等：若 [stage_start, stage_end) 已被分区覆盖则跳过；
    /// 建完后重读分区表并验证存在性，避免"裸写无分区"的静默失败。
    pub fn create_stage_partition(disk_number: u32, plan: &StagePlan) -> Result<u32, String> {
        let start_bytes = plan.stage_start * SECTOR;
        let size_mib = plan.stage_sectors() * SECTOR / (1 << 20);
        let offset_mib = start_bytes / (1 << 20);

        // 1. 重读布局，检查是否已有分区覆盖目标区间（重入/残留）
        let cur = DiskHandle::open(disk_number)?.layout()?;
        if let Some(p) = cur.parts.iter().find(|p| p.start == plan.stage_start && p.size >= plan.stage_sectors()) {
            log_line(format!("暂存分区已存在（p{}），跳过创建", p.num));
            return Ok(p.num);
        }

        // 2. New-Partition 建区（默认 Basic Data 类型即可，GRUB 按 ext4 LABEL 找分区）
        let script = format!(
            "$ErrorActionPreference='Stop'\n\
             $p = New-Partition -DiskNumber {disk_number} -Size {size_mib}MB -Offset {offset_mib}MB\n\
             Write-Output ('num=' + $p.PartitionNumber)\n"
        );
        let out = run_script(&script, &[])?;
        let num = out
            .lines()
            .find_map(|l| l.strip_prefix("num="))
            .and_then(|s| s.trim().parse::<u32>().ok())
            .ok_or_else(|| format!("New-Partition 输出无法解析：{out}"))?;

        // 3. 重读验证：分区表必须出现覆盖 [stage_start, stage_end) 的条目
        let new_layout = DiskHandle::open(disk_number)?.layout()?;
        let ok = new_layout
            .parts
            .iter()
            .any(|p| p.start == plan.stage_start && p.size >= plan.stage_sectors());
        if !ok {
            return Err(format!(
                "New-Partition 声称成功（p{num}）但分区表未出现 stage 分区（期望 start={start} size={size}）",
                start = plan.stage_start,
                size = plan.stage_sectors()
            ));
        }
        Ok(num)
    }

    pub struct ExecOpts<'a> {
        pub disk_number: u32,
        pub disk: &'a DiskInfo,
        pub plan: &'a crate::diskplan::StagePlan,
        pub manifest: &'a StagingManifest,
        pub stage_zst: &'a Path,
        pub efi_dir: &'a Path,
        pub skip_partition: bool,
    }

    /// 完整执行序列（spec §4.1 动作职责边界）：
    /// BitLocker 暂停 → 清残留 → 压缩 → 建暂存区 → 直写镜像 → ESP 接管 → 固件项。
    pub fn execute_all(o: &ExecOpts, mut progress: impl FnMut(&str, u32)) -> Result<(), String> {
        // 1. BitLocker：暂停目标盘上的受保护卷
        progress("暂停 BitLocker", 2);
        for v in bitlocker_status()? {
            if v.protection_on {
                log_line(format!("暂停 BitLocker：{}", v.mount));
                bitlocker_pause(&v.mount)?;
            }
        }

        // 2. 分区：清理残留 → 压缩 → 末尾建 AOSSTAGE
        if !o.skip_partition {
            progress("清理旧 AOS 残留分区", 6);
            let clean = crate::diskplan::diskpart_clean_leftovers(o.disk_number, o.disk)?;
            if !clean.is_empty() {
                diskpart(&clean)?;
                assert_no_aos_leftovers(o.disk_number)?;
                log_line("残留清理完成（分区表已重读校验）");
            }
            progress("压缩可用卷", 10);
            for (letter, bytes) in &o.plan.shrink {
                diskpart(&crate::diskplan::diskpart_shrink(*letter, *bytes))?;
                log_line(format!("已压缩 {letter} 盘 {} GiB", bytes / (1 << 30)));
            }
            progress("创建暂存分区 AOSSTAGE", 15);
            let num = create_stage_partition(o.disk_number, o.plan)?;
            log_line(format!("暂存分区 p{num} 已就绪（start={} size={}）", o.plan.stage_start, o.plan.stage_sectors()));
        }

        // 3. 直写暂存镜像（分区起始偏移 = stage_start × 512）
        progress("写入暂存镜像", 20);
        let offset = o.plan.stage_start * SECTOR;
        write_stage_image(o.disk_number, offset, o.stage_zst, o.manifest, |done| {
            let pct = 20 + (done.saturating_mul(55) / o.manifest.stage_img_bytes.max(1)).min(55) as u32;
            progress("写入暂存镜像", pct);
        })?;

        // 4. ESP 引导链（fallback 硬保证）
        progress("安装 ESP 引导链", 80);
        let (esp_part, esp_off, esp_size, esp_guid) = find_esp(o.disk_number)?;
        let root = esp_volume_root(o.disk_number, esp_part)?;
        install_esp(Path::new(&root), o.efi_dir)?;
        log_line(format!("ESP 引导链已接管：\\EFI\\BOOT\\BOOTX64.EFI → 暂存 setup"));

        // 5. 固件启动项 + BootNext（尽力而为，绝不碰 BCD）
        progress("写入固件启动项", 92);
        let sector = {
            let d = DiskHandle::open(o.disk_number)?;
            d.geometry()?.1 as u64
        };
        match install_boot_vars(esp_part, esp_off / sector, esp_size / sector, &esp_guid) {
            Ok(num) => log_line(format!("NVRAM 启动项 Boot{num:04X} + BootNext 已设置")),
            Err(e) => log_line(format!("固件启动项写入失败（不影响 fallback 引导）：{e}")),
        }
        progress("完成", 100);
        Ok(())
    }

    /// 重启进暂存 setup（v1 已验证：直接走 shutdown，避免权限细节）。
    pub fn reboot() -> Result<(), String> {
        Command::new("shutdown")
            .args(["/r", "/t", "5"])
            .status()
            .map_err(|e| format!("调用 shutdown 失败：{e}"))?;
        Ok(())
    }

    /// 停掉磁盘优化服务避免抢盘（v1 真机教训），返回处理结果描述。
    pub fn pause_defrag() -> String {
        run_script(
            "Stop-Service defragsvc -Force -ErrorAction SilentlyContinue\n\
             schtasks /Change /TN '\\Microsoft\\Windows\\Defrag\\ScheduledDefrag' /Disable | Out-Null\n\
             (Get-Service defragsvc).Status",
            &[],
        )
        .unwrap_or_else(|e| format!("未知（{e}）"))
        .trim()
        .to_string()
    }

    pub fn resume_defrag() {
        let _ = run_script(
            "schtasks /Change /TN '\\Microsoft\\Windows\\Defrag\\ScheduledDefrag' /Enable | Out-Null",
            &[],
        );
    }
}
