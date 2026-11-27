use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

use crate::state;

const PREFLIGHT: &str = include_str!("preflight.ps1");
const PREPARE: &str = include_str!("prepare.ps1");
const FW: &str = include_str!("fw.ps1");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Preflight {
    pub disk: u32,
    pub gpt: bool,
    pub uefi: bool,
    pub c_size: u64,
    pub c_min: u64,
    pub vols: Vec<Volume>,
    pub secure_boot: bool,
    pub bitlocker: bool,
    pub model: String,
}

pub struct Volume {
    pub letter: char,
    pub shrink: f64,
    pub size: f64,
}

impl Preflight {
    pub fn summary(&self) -> String {
        let mut vols = String::new();
        for v in &self.vols {
            vols.push_str(&format!(
                "{0} 盘：{1:.1} GiB（可压缩 {2:.1} GiB）\n",
                v.letter, v.size, v.shrink
            ));
        }
        if vols.is_empty() {
            let shrink = self.c_size.saturating_sub(self.c_min);
            vols = format!(
                "C 盘：{0:.1} GiB（可压缩 {1:.1} GiB）\n",
                self.c_size as f64 / 1_073_741_824.0,
                shrink as f64 / 1_073_741_824.0
            );
        }
        format!(
            "系统盘：#{0}  {1}（{2}，{3}）\n{4}Secure Boot：{5}\nBitLocker：{6}",
            self.disk,
            self.model,
            if self.gpt { "GPT" } else { "非 GPT" },
            if self.uefi { "UEFI" } else { "BIOS" },
            vols,
            if self.secure_boot { "已开启（使用 Fedora shim 方案）" } else { "未开启" },
            if self.bitlocker { "已开启（分区前自动暂停）" } else { "未开启" },
        )
    }
}

pub struct Layout {
    pub disk: u32,
    pub drive: char,
    pub source: char,
    pub free_start: u64,
    pub free_size: u64,
    pub shrunk: u64,
    pub esp_part: u32,
    pub esp_offset: u64,
    pub esp_size: u64,
    pub esp_guid: String,
    pub sector: u64,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn message(text: &str) {
    let text_w = wide(text);
    let title = wide("AOS 安装向导");
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn is_admin() -> bool {
    // 普通权限无法写 PhysicalDrive0
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(r"\\.\PhysicalDrive0")
        .is_ok()
}

/// 非管理员时通过 UAC 重新拉起自身；成功拉起后直接退出当前进程。
pub fn ensure_admin() -> Result<(), String> {
    if is_admin() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径：{e}"))?;
    let path = exe.to_string_lossy().replace('\'', "''");
    let script = format!("Start-Process -FilePath '{path}' -Verb RunAs");
    run_script(&script, &[])?;
    std::process::exit(0);
}

pub fn run_script(text: &str, envs: &[(&str, String)]) -> Result<String, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("aos-{}-{stamp}.ps1", std::process::id()));
    {
        // Windows PowerShell 5.1 读取无 BOM 的 -File 脚本时按 ANSI 解析，中文会乱码
        let mut f = fs::File::create(&path).map_err(|e| format!("创建临时脚本失败：{e}"))?;
        f.write_all(b"\xEF\xBB\xBF")
            .and_then(|_| f.write_all(text.as_bytes()))
            .map_err(|e| format!("写入临时脚本失败：{e}"))?;
    }

    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&path)
        .creation_flags(CREATE_NO_WINDOW);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    state::raw(format!(
        "执行 PowerShell（{} 字节，参数 {:?}）",
        text.len(),
        envs
    ));
    let out = cmd.output();
    let _ = fs::remove_file(&path);
    let out = out.map_err(|e| format!("启动 PowerShell 失败：{e}"))?;

    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if let Some(err) = stdout.lines().find_map(|l| l.strip_prefix("error=")) {
        state::raw(format!("脚本返回 error={}", err.trim()));
        return Err(err.trim().to_string());
    }
    if !out.status.success() {
        // 把脚本原文与全部输出写进日志，便于用户回传定位。
        state::raw("---- 脚本原文 ----");
        state::raw(text);
        state::raw(format!("---- 退出码 {:?} ----", out.status.code()));
        if !stdout.trim().is_empty() {
            state::raw("---- stdout ----");
            state::raw(stdout.trim());
        }
        if !stderr.trim().is_empty() {
            state::raw("---- stderr ----");
            state::raw(stderr.trim());
        }
        let raw = if stderr.trim().is_empty() {
            stdout.as_str()
        } else {
            stderr.as_str()
        };
        let msg = summarize(raw);
        return Err(if msg.is_empty() {
            "PowerShell 执行失败".to_string()
        } else {
            msg
        });
    }
    Ok(stdout)
}

/// PowerShell 在重定向时会往 stderr 写 CLIXML，先截掉；再取前几行有效信息。
fn summarize(text: &str) -> String {
    let text = text.split("#< CLIXML").next().unwrap_or(text);
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end())
        .filter(|l| {
            let t = l.trim_start();
            !t.is_empty() && !t.starts_with("+ ") && !t.starts_with("+ CategoryInfo")
        })
        .collect();
    let mut out = lines.iter().take(4).copied().collect::<Vec<_>>().join("\r\n");
    if lines.len() > 4 {
        out.push_str("\r\n…（完整输出见日志）");
    }
    out
}

fn kv(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn field(map: &HashMap<String, String>, key: &str) -> Result<String, String> {
    map.get(key)
        .cloned()
        .ok_or_else(|| format!("PowerShell 结果缺少 {key}"))
}

pub fn preflight() -> Result<Preflight, String> {
    let map = kv(&run_script(PREFLIGHT, &[])?);
    let vols = map
        .get("vols")
        .map(|s| {
            s.split(',')
                .filter_map(|item| {
                    let mut it = item.split(':');
                    let letter = it.next()?.chars().next()?;
                    let shrink = it.next()?.parse().ok()?;
                    let size = it.next()?.parse().ok()?;
                    Some(Volume {
                        letter,
                        shrink,
                        size,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Preflight {
        disk: field(&map, "disk")?.parse().unwrap_or(0),
        gpt: field(&map, "gpt")? == "1",
        uefi: field(&map, "uefi")? == "1",
        c_size: field(&map, "c_size")?.parse().unwrap_or(0),
        c_min: field(&map, "c_min")?.parse().unwrap_or(0),
        vols,
        secure_boot: field(&map, "secure_boot")? == "1",
        bitlocker: field(&map, "bitlocker")? == "1",
        model: map.get("model").cloned().unwrap_or_else(|| "Disk".to_string()),
    })
}

pub fn prepare_layout(space: u64, temp: u64) -> Result<Layout, String> {
    let out = run_script(
        PREPARE,
        &[
            ("AOS_SPACE_BYTES", space.to_string()),
            ("AOS_TEMP_BYTES", temp.to_string()),
        ],
    )?;
    let map = kv(&out);
    let drive = field(&map, "drive")?
        .chars()
        .next()
        .ok_or_else(|| "临时分区盘符为空".to_string())?;
    Ok(Layout {
        disk: field(&map, "disk")?.parse().unwrap_or(0),
        drive,
        source: map
            .get("source")
            .and_then(|s| s.chars().next())
            .unwrap_or('C'),
        free_start: field(&map, "free_start")?.parse().unwrap_or(0),
        free_size: field(&map, "free_size")?.parse().unwrap_or(0),
        shrunk: field(&map, "shrunk")?.parse().unwrap_or(0),
        esp_part: field(&map, "esp_part")?.parse().unwrap_or(1),
        esp_offset: field(&map, "esp_offset")?.parse().unwrap_or(0),
        esp_size: field(&map, "esp_size")?.parse().unwrap_or(0),
        esp_guid: field(&map, "esp_guid")?,
        sector: field(&map, "sector")?.parse().unwrap_or(512),
    })
}

pub fn mount_iso(iso: &Path) -> Result<char, String> {
    let path = iso.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'\n\
         Dismount-DiskImage -ImagePath '{path}' -ErrorAction SilentlyContinue | Out-Null\n\
         Mount-DiskImage -ImagePath '{path}' | Out-Null\n\
         $vol = Get-DiskImage -ImagePath '{path}' | Get-Volume\n\
         if (-not $vol.DriveLetter) {{ Write-Output 'error=无法识别 ISO 镜像'; exit 1 }}\n\
         Write-Output \"drive=$($vol.DriveLetter)\"\n"
    );
    let map = kv(&run_script(&script, &[])?);
    field(&map, "drive")?
        .chars()
        .next()
        .ok_or_else(|| "ISO 盘符为空".to_string())
}

pub fn dismount_iso(iso: &Path) {
    let path = iso.to_string_lossy().replace('\'', "''");
    let script = format!("Dismount-DiskImage -ImagePath '{path}' -ErrorAction SilentlyContinue | Out-Null\n");
    let _ = run_script(&script, &[]);
}

/// 取 ESP 的卷根路径（`\\?\Volume{...}\`）。不挂盘符：
/// 直接走卷 GUID 路径可以避免 mountvol 尾反斜杠被 PowerShell 吞掉的问题。
pub fn esp_root(layout: &Layout) -> Result<String, String> {
    let script = format!(
        "$ErrorActionPreference='Stop'\n\
         $d=[int]$env:AOS_DISK\n\
         $p=[int]$env:AOS_PART\n\
         $v = Get-Partition -DiskNumber $d -PartitionNumber $p -ErrorAction Stop | Get-Volume -ErrorAction Stop\n\
         if (-not $v) {{ Write-Output 'error=no-volume'; exit 1 }}\n\
         Write-Output ('root=' + $v.UniqueId)\n"
    );
    let map = kv(&run_script(
        &script,
        &[
            ("AOS_DISK", layout.disk.to_string()),
            ("AOS_PART", layout.esp_part.to_string()),
        ],
    )?);
    let root = field(&map, "root")?.to_string();
    if !root.starts_with("\\\\?\\Volume{") {
        return Err(format!("ESP 卷路径异常：{root}"));
    }
    Ok(root)
}

/// 把 live 引导器写到 ESP 的固件默认路径，并让 shim 的固定前缀目录也有配置。
pub fn write_esp_boot(layout: &Layout, temp: char) -> Result<(), String> {
    let src = Path::new(&format!("{temp}:\\")).join("EFI").join("fedora");
    let esp = PathBuf::from(esp_root(layout)?);
    let result = (|| -> Result<(), String> {
        let boot = esp.join("EFI").join("BOOT");
        let fedora = esp.join("EFI").join("fedora");
        fs::create_dir_all(&boot).map_err(|e| format!("创建 ESP \\EFI\\BOOT 失败：{e}"))?;
        fs::create_dir_all(&fedora).map_err(|e| format!("创建 ESP \\EFI\\fedora 失败：{e}"))?;

        let loader = boot.join("BOOTX64.EFI");
        if loader.exists() && !boot.join("BOOTX64.EFI.aosbak").exists() {
            fs::rename(&loader, boot.join("BOOTX64.EFI.aosbak"))
                .map_err(|e| format!("备份现有 BOOTX64.EFI 失败：{e}"))?;
        }
        fs::copy(src.join("shimx64.efi"), &loader)
            .map_err(|e| format!("写入 ESP BOOTX64.EFI 失败：{e}"))?;
        fs::copy(src.join("grubx64.efi"), boot.join("grubx64.efi"))
            .map_err(|e| format!("写入 ESP grubx64.efi 失败：{e}"))?;

        let cfg = fedora.join("grub.cfg");
        if cfg.exists() && !fedora.join("grub.cfg.aosbak").exists() {
            fs::rename(&cfg, fedora.join("grub.cfg.aosbak"))
                .map_err(|e| format!("备份现有 grub.cfg 失败：{e}"))?;
        }
        fs::copy(src.join("grub.cfg"), &cfg)
            .map_err(|e| format!("写入 ESP grub.cfg 失败：{e}"))?;

        // shim 放在 \EFI\BOOT，GRUB 的 prefix 随之变成 \EFI\BOOT，
        // 只会读该目录下的 grub.cfg；缺了它就会停在 grub> 提示符。
        let boot_cfg = boot.join("grub.cfg");
        if boot_cfg.exists() && !boot.join("grub.cfg.aosbak").exists() {
            fs::rename(&boot_cfg, boot.join("grub.cfg.aosbak"))
                .map_err(|e| format!("备份 \\EFI\\BOOT\\grub.cfg 失败：{e}"))?;
        }
        fs::copy(src.join("grub.cfg"), &boot_cfg)
            .map_err(|e| format!("写入 \\EFI\\BOOT\\grub.cfg 失败：{e}"))?;
        Ok(())
    })();
    result
}

/// 写 Boot#### + BootOrder + BootNext，等价于 efibootmgr -c/--bootorder/--bootnext。
/// 固件拒绝写入时返回错误，由调用方降级为「F12 选 HDD Device」。
pub fn set_boot_next(layout: &Layout) -> Result<(), String> {
    let out = run_script(
        FW,
        &[
            ("AOS_DISK", layout.disk.to_string()),
            ("AOS_PART", layout.esp_part.to_string()),
            ("AOS_OFFSET", layout.esp_offset.to_string()),
            ("AOS_SIZE", layout.esp_size.to_string()),
            ("AOS_SECTOR", layout.sector.to_string()),
            ("AOS_GUID", layout.esp_guid.clone()),
        ],
    )?;
    let map = kv(&out);
    if map.get("ok").map(String::as_str) != Some("1") {
        return Err(map
            .get("error")
            .cloned()
            .unwrap_or_else(|| "固件没有接受启动项".to_string()));
    }
    state::raw(format!(
        "UEFI 启动项 {}，BootNext 已设置",
        map.get("bootnum").cloned().unwrap_or_default()
    ));
    Ok(())
}

pub fn reboot() -> Result<(), String> {
    Command::new("shutdown")
        .args(["/r", "/t", "5"])
        .status()
        .map_err(|e| format!("调用 shutdown 失败：{e}"))?;
    Ok(())
}
