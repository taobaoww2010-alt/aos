// 自带镜像的安装包：把 ISO 追加在 EXE 末尾，运行时释放出来再走原有流程。
//
// 文件布局：
//   [PE ...][ISO 原始字节][24 字节尾部：AOSISO01 + 偏移(u64 LE) + 长度(u64 LE)]
// PE 加载器会忽略尾部附加数据，所以这个 EXE 仍然是普通可执行文件。

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::download::{ISO_SHA, ISO_SIZE};
use crate::state::{detail, log, stage, Shared};

const MAGIC: &[u8; 8] = b"AOSISO01";
const TRAILER: u64 = 24;

/// 当前 EXE 若带有追加镜像，返回 (镜像偏移, 镜像长度)。
pub fn find() -> Option<(u64, u64)> {
    let exe = std::env::current_exe().ok()?;
    let mut f = File::open(&exe).ok()?;
    let len = f.metadata().ok()?.len();
    if len < TRAILER {
        return None;
    }
    f.seek(SeekFrom::End(-(TRAILER as i64))).ok()?;
    let mut buf = [0u8; 24];
    f.read_exact(&mut buf).ok()?;
    if &buf[0..8] != MAGIC {
        return None;
    }
    let off = u64::from_le_bytes(buf[8..16].try_into().ok()?);
    let size = u64::from_le_bytes(buf[16..24].try_into().ok()?);
    if size == 0 || off < 1024 || off + size > len - TRAILER {
        return None;
    }
    Some((off, size))
}

/// 释放镜像。返回 (镜像路径, 是否为本次新释放的临时文件)。
/// 先把镜像写到被压缩卷（例如 D:）的 `aos-iso-cache` 目录，避免占满系统盘。
pub fn unpack(shared: &Shared, off: u64, size: u64, source: char) -> Result<(PathBuf, bool), String> {
    if size != ISO_SIZE {
        return Err(format!(
            "安装包内镜像大小异常：{size} 字节，应为 {ISO_SIZE} 字节"
        ));
    }
    if let Some(cached) = crate::download::cached_iso() {
        detail(shared, "复用已解压的安装镜像");
        return Ok((cached, false));
    }

    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败：{e}"))?;
    let dir = PathBuf::from(format!("{source}:\\aos-iso-cache"));
    fs::create_dir_all(&dir).map_err(|e| format!("创建镜像缓存目录失败：{e}"))?;
    let dest = dir.join("aos-1.1.iso");

    // 上次已释放过就复用，避免重复解包 3.7 GB
    if fs::metadata(&dest).map(|m| m.len()).unwrap_or(0) == ISO_SIZE {
        stage(shared, "校验已有镜像", 46);
        if crate::download::sha256(&dest)?.eq_ignore_ascii_case(ISO_SHA) {
            detail(shared, "复用已释放的安装镜像");
            return Ok((dest, true));
        }
        let _ = fs::remove_file(&dest);
    }

    stage(shared, "从安装包释放镜像（约 3.7 GB）", 20);
    detail(shared, format!("{source}: 盘，剩余空间需 ≥ 4 GB"));
    copy_range(&exe, off, size, &dest, shared)?;

    stage(shared, "校验 SHA-256", 48);
    detail(shared, "正在校验安装镜像完整性");
    let sum = crate::download::sha256(&dest)?;
    if !sum.eq_ignore_ascii_case(ISO_SHA) {
        let _ = fs::remove_file(&dest);
        return Err(format!("安装包内的镜像 SHA-256 不匹配：{sum}"));
    }
    log(
        shared,
        format!("已从安装包释放镜像到 {source}:\\aos-iso-cache"),
    );
    Ok((dest, true))
}

fn copy_range(exe: &Path, off: u64, size: u64, dest: &Path, shared: &Shared) -> Result<(), String> {
    let mut src = File::open(exe).map_err(|e| format!("打开安装包失败：{e}"))?;
    src.seek(SeekFrom::Start(off))
        .map_err(|e| format!("定位安装包失败：{e}"))?;
    let mut out = File::create(dest).map_err(|e| format!("创建镜像文件失败：{e}"))?;

    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut left = size;
    let mut done = 0u64;
    let mut last = 0u64;
    while left > 0 {
        let want = std::cmp::min(buf.len() as u64, left) as usize;
        let n = src
            .read(&mut buf[..want])
            .map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            let _ = fs::remove_file(dest);
            return Err("安装包内的镜像不完整".to_string());
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("写入镜像失败：{e}"))?;
        left -= n as u64;
        done += n as u64;
        if done - last >= (256 << 20) || left == 0 {
            last = done;
            let pct = 20 + (done.saturating_mul(26) / size) as u8;
            stage(shared, "从安装包释放镜像", pct.min(46));
            detail(
                shared,
                format!(
                    "{:.2} / {:.2} GiB",
                    done as f64 / 1_073_741_824.0,
                    size as f64 / 1_073_741_824.0
                ),
            );
        }
    }
    out.sync_all().map_err(|e| format!("保存镜像失败：{e}"))?;
    Ok(())
}
