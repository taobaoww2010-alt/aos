use std::fs::{self, File};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::state::{detail, stage, Shared};
use crate::win;

pub const ISO_URL: &str = "https://www.daoyi.xin/downloads/aos/aos-1.1.iso";
pub const ISO_SIZE: u64 = 4_050_550_784;
pub const ISO_SHA: &str = "f151cdb0169474b1640f3178e41ed3847618c085455a38b69e3371e5a78025bd";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn cache_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("aos");
    fs::create_dir_all(&dir).map_err(|e| format!("创建缓存目录失败：{e}"))?;
    Ok(dir)
}

/// 缓存里已有完整且校验通过的镜像时直接返回，避免重复下载/释放。
pub fn cached_iso() -> Option<PathBuf> {
    let dir = cache_dir().ok()?;
    let dest = dir.join("aos-1.1.iso");
    let len = fs::metadata(&dest).ok()?.len();
    if len != ISO_SIZE {
        return None;
    }
    let sum = sha256(&dest).ok()?;
    sum.eq_ignore_ascii_case(ISO_SHA).then_some(dest)
}

pub fn ensure_iso(shared: &Shared, local: Option<&PathBuf>) -> Result<PathBuf, String> {
    // 被压缩卷上的临时镜像（自带镜像版释放的位置）优先复用，避免重复下载
    if let Some(path) = local {
        if fs::metadata(path).map(|m| m.len()).unwrap_or(0) == ISO_SIZE {
            stage(shared, "校验已有镜像", 18);
            if sha256(path)?.eq_ignore_ascii_case(ISO_SHA) {
                detail(shared, format!("复用已有镜像：{}", path.display()));
                return Ok(path.clone());
            }
            let _ = fs::remove_file(path);
        }
    }

    let dir = cache_dir()?;
    let dest = dir.join("aos-1.1.iso");

    if dest.is_file() {
        if fs::metadata(&dest).map(|m| m.len()).unwrap_or(0) == ISO_SIZE {
            stage(shared, "校验已下载的镜像", 18);
            if sha256(&dest)?.eq_ignore_ascii_case(ISO_SHA) {
                detail(shared, "复用已下载的安装镜像");
                return Ok(dest);
            }
            let _ = fs::remove_file(&dest);
        } else {
            let _ = fs::remove_file(&dest);
        }
    }

    let part = dir.join("aos-1.1.iso.part");
    stage(shared, "下载安装镜像（约 3.7 GB，支持断点续传）", 20);

    let mut child = Command::new("curl.exe")
        .args([
            "-L",
            "--fail",
            "--retry",
            "5",
            "--retry-delay",
            "3",
            "-C",
            "-",
            "-o",
        ])
        .arg(&part)
        .arg(ISO_URL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();

    let mut ok = false;
    if let Ok(proc) = child.as_mut() {
        loop {
            match proc.try_wait() {
                Ok(Some(status)) => {
                    ok = status.success();
                    break;
                }
                Ok(None) => {
                    if let Ok(meta) = fs::metadata(&part) {
                        let got = meta.len().min(ISO_SIZE);
                        let pct = 20 + (got.saturating_mul(28) / ISO_SIZE) as u8;
                        stage(shared, "下载安装镜像", pct);
                        detail(
                            shared,
                            format!(
                                "{:.2} / {:.2} GiB",
                                got as f64 / 1_073_741_824.0,
                                ISO_SIZE as f64 / 1_073_741_824.0
                            ),
                        );
                    }
                    thread::sleep(Duration::from_millis(500));
                }
                Err(_) => break,
            }
        }
    }

    if !ok {
        stage(shared, "下载安装镜像（PowerShell 回退）", 20);
        let path = part.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri '{ISO_URL}' -OutFile '{path}'"
        );
        win::run_script(&script, &[])?;
    }

    let len = fs::metadata(&part)
        .map(|m| m.len())
        .map_err(|e| format!("读取下载文件失败：{e}"))?;
    if len != ISO_SIZE {
        return Err(format!(
            "镜像大小不正确：{len} 字节，应为 {ISO_SIZE} 字节。请删除 {} 后重试。",
            part.display()
        ));
    }

    stage(shared, "校验 SHA-256", 48);
    detail(shared, "正在校验安装镜像完整性");
    let sum = sha256(&part)?;
    if !sum.eq_ignore_ascii_case(ISO_SHA) {
        let _ = fs::remove_file(&part);
        return Err(format!("SHA-256 不匹配：{sum}"));
    }
    fs::rename(&part, &dest).map_err(|e| format!("保存镜像失败：{e}"))?;
    Ok(dest)
}

pub fn sha256(path: &PathBuf) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
