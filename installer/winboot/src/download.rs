//! 多源下载：内网 164 源优先、公网 daoyi.xin 兜底；HTTP Range 断点续传；SHA256 校验。
//!
//! 硬性约束（spec §4.1 / tasks P0）：文件大小、SHA256 一律来自 staging.json
//! （[`aos_installer_core::model::StagingManifest`]），严禁硬编码旧值。
//! 本模块为跨平台纯逻辑 + std 手写 HTTP（http:// 内网源），https:// 兜底源
//! 走系统 curl（Windows 10 1803+ 自带 curl.exe，属系统组件，不引入第三方 DLL）。

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256};

use aos_installer_core::model::StagingManifest;

/// 内网高速源（可选）。开源仓库里不写内网地址：默认留空，
/// 内网部署时用环境变量 `AOS_LAN_BASE` 指定，或直接改这里。
pub const LAN_BASE: &str = "";
/// 公网兜底源。
pub const WAN_BASE: &str = "https://www.daoyi.xin/downloads/aos/staging";

pub const MANIFEST_NAME: &str = "staging.json";
/// 暂存 ext4 镜像（zstd 压缩分发，winboot 流式解压直写分区）
pub const STAGE_ZST: &str = "aos-stage.img.zst";
/// ESP 引导包（含 Fedora 签名 shim / grubx64）
pub const ESP_ZST: &str = "esp.tar.zst";

/// 默认源顺序：内网（若配置）优先、公网兜底。
pub fn default_sources() -> Vec<String> {
    let mut sources = Vec::new();
    let lan = std::env::var("AOS_LAN_BASE").unwrap_or_else(|_| LAN_BASE.to_string());
    if !lan.trim().is_empty() {
        sources.push(lan);
    }
    sources.push(WAN_BASE.to_string());
    sources
}

/// 一个下载目标及其期望值。期望值全部取自 staging.json；
/// `size`/`sha256` 为 None 表示清单未提供（如 .zst 压缩尺寸不在 staging.json 里），
/// 此时以服务器 Content-Length/Content-Range 定长，解压期再做 stage_img_sha256 终检。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

impl Target {
    fn from_manifest(m: &StagingManifest, name: &str, fallback_size: Option<u64>) -> Self {
        match m.files.iter().find(|f| f.name == name) {
            Some(e) => Target {
                name: name.to_string(),
                size: Some(e.size),
                sha256: Some(e.sha256.clone()),
            },
            None => Target { name: name.to_string(), size: fallback_size, sha256: None },
        }
    }
}

/// winboot 需要的下载目标清单（暂存镜像 + ESP 引导包）。
pub fn targets(m: &StagingManifest) -> Vec<Target> {
    vec![
        Target::from_manifest(m, STAGE_ZST, None),
        Target::from_manifest(m, ESP_ZST, None),
    ]
}

/// 断点续传 Range 头（纯函数，可单测）。
/// 已下满返回 None（无需续传）；existing 超过 total 也返回 None（调用方应重置 .part）。
pub fn resume_range(existing: u64, total: u64) -> Option<String> {
    if existing >= total {
        None
    } else {
        Some(format!("bytes={existing}-"))
    }
}

/// 解析 Content-Range 响应头："bytes 512-1023/2048" → (起始, 总长)。
pub fn parse_content_range(v: &str) -> Option<(u64, u64)> {
    let rest = v.trim().strip_prefix("bytes")?.trim();
    let (span, total) = rest.split_once('/')?;
    let total: u64 = total.trim().parse().ok()?;
    let start: u64 = span.trim().split('-').next()?.trim().parse().ok()?;
    Some((start, total))
}

/// 拆分 http(s) 之外的简单 URL：返回 (host, port, path)。仅支持 http://。
pub fn parse_http_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("非 http URL: {url}"))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().map_err(|_| format!("非法端口: {p}"))?),
        None => (authority.to_string(), 80u16),
    };
    if host.is_empty() {
        return Err("URL 缺少主机名".into());
    }
    Ok((host, port, path.to_string()))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// 手写 HTTP/1.1 GET（仅 http://）。返回状态码、响应头与 body 读取器。
/// Connection: close，body 即 socket 剩余字节。
pub fn http_get(
    url: &str,
    range: Option<&str>,
) -> Result<(u16, Vec<(String, String)>, Box<dyn Read + Send>), String> {
    let (host, port, path) = parse_http_url(url)?;
    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("解析 {host} 失败: {e}"))?
        .collect();
    let mut sock = None;
    for a in &addrs {
        if let Ok(s) = TcpStream::connect_timeout(a, Duration::from_secs(10)) {
            sock = Some(s);
            break;
        }
    }
    let mut sock = sock.ok_or_else(|| format!("连接 {host}:{port} 超时"))?;
    sock.set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|e| e.to_string())?;

    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: aos-winboot/2.0\r\n");
    if let Some(r) = range {
        req.push_str(&format!("Range: {r}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");
    sock.write_all(req.as_bytes()).map_err(|e| format!("发送请求失败: {e}"))?;

    // 逐字节读到头部结束（\r\n\r\n），避免 BufReader 预读吞掉 body。
    let mut head: Vec<u8> = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = sock.read(&mut b).map_err(|e| format!("读取响应头失败: {e}"))?;
        if n == 0 {
            return Err("服务器提前断开（响应头不完整）".into());
        }
        head.push(b[0]);
        if head.len() > 64 * 1024 {
            return Err("响应头过大".into());
        }
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("非法状态行: {status_line}"))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok((status, headers, Box::new(sock)))
}

/// 流式 SHA256（4MiB 缓冲）。
pub fn sha256_reader(mut r: impl Read) -> io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let f = File::open(path).map_err(|e| format!("打开 {} 失败: {e}", path.display()))?;
    sha256_reader(BufReader::new(f)).map_err(|e| format!("计算 SHA256 失败: {e}"))
}

/// 本地缓存文件是否满足清单期望（尺寸 + 哈希）。校验通过即可复用，不必重新下载。
pub fn cache_valid(path: &Path, t: &Target) -> bool {
    let len = match fs::metadata(path) {
        Ok(m) => m.len(),
        Err(_) => return false,
    };
    if let Some(want) = t.size {
        if len != want {
            return false;
        }
    } else if len == 0 {
        return false;
    }
    match &t.sha256 {
        Some(exp) => sha256_file(path)
            .map(|got| got.eq_ignore_ascii_case(exp))
            .unwrap_or(false),
        None => true,
    }
}

/// 残包的版本戳文件路径（`<name>.part.stamp`）。
fn stamp_path(part: &Path) -> PathBuf {
    PathBuf::from(format!("{}.stamp", part.display()))
}

/// 版本戳内容：清单里的期望大小 + SHA256，二者任一变化即视为换版本。
fn stamp_text(t: &Target) -> String {
    format!(
        "{}|{}",
        t.size.map(|v| v.to_string()).unwrap_or_default(),
        t.sha256.clone().unwrap_or_default()
    )
}

/// 残包是否由当前清单版本生成；无戳/戳不符一律视为不可续传。
fn part_is_current(part: &Path, t: &Target) -> bool {
    if !part.exists() {
        return false;
    }
    fs::read_to_string(stamp_path(part))
        .map(|s| s.trim() == stamp_text(t))
        .unwrap_or(false)
}

/// 通过系统 curl 下载（https 兜底源）。`-C -` 让 curl 自己处理 Range 续传。
fn curl_download(url: &str, part: &Path) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--fail", "--retry", "3", "--retry-delay", "2", "-C", "-", "-o"])
        .arg(part)
        .arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("启动 curl 失败: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // 续传位置失效（416）时清掉残包重来
        if err.contains("416") {
            let _ = fs::remove_file(part);
        }
        return Err(format!("curl 下载失败: {}", err.trim()));
    }
    Ok(())
}

/// 单源下载（含 Range 续传），写到 .part 文件；不做最终校验。
fn fetch_from_source(url: &str, part: &Path, t: &Target, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<(), String> {
    // 残包必须属于当前清单版本才可续传：清单换了（新发布）时旧 .part 只剩前缀，
    // curl -C - 会从旧文件尾部接着写，把两个版本拼成校验必败的损坏文件
    // （真机事故：4.44GiB 下完 SHA 不符 → 删除 → 跳公网源 → 404）。
    if fs::metadata(part).is_ok() && !part_is_current(part, t) {
        let _ = fs::remove_file(part);
        let _ = fs::remove_file(stamp_path(part));
    }
    if fs::metadata(part).is_err() {
        let _ = fs::write(stamp_path(part), stamp_text(t));
    }
    let mut existing = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if let Some(total) = t.size {
        if existing > total {
            // 清单变了（如换版本），残包无效，重置
            let _ = fs::remove_file(part);
            existing = 0;
        }
        if existing == total {
            return Ok(());
        }
    }
    if url.starts_with("https://") {
        curl_download(url, part)?;
        return Ok(());
    }
    let range = resume_range(existing, t.size.unwrap_or(u64::MAX));
    let (status, headers, mut body) = http_get(url, range.as_deref())?;
    if status == 416 && existing > 0 {
        // 续传起点越界：清掉残包重来
        let _ = fs::remove_file(part);
        return Err("续传位置被服务器拒绝（416），已重置残包".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status} {url}"));
    }
    let total = if status == 206 {
        header(&headers, "content-range")
            .and_then(parse_content_range)
            .map(|(_, tot)| tot)
            .or_else(|| header(&headers, "content-length").and_then(|s| s.parse().ok()).map(|n: u64| existing + n))
    } else {
        // 服务器忽略了 Range（返回 200）：从头下
        header(&headers, "content-length").and_then(|s| s.parse().ok())
    };
    // 200 且已有残包 → 服务器不支持断点，截断重来
    let append = status == 206;
    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .append(append)
        .truncate(!append)
        .open(part)
        .map_err(|e| format!("创建 {} 失败: {e}", part.display()))?;
    if !append {
        existing = 0;
    }
    let mut done = existing;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("下载中断: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| format!("写盘失败: {e}"))?;
        done += n as u64;
        progress(done, total.or(t.size));
    }
    out.flush().ok();
    if let Some(want) = t.size.or(total) {
        if done != want {
            return Err(format!("下载不完整：{done}/{want} 字节"));
        }
    }
    Ok(())
}

/// 下载一个目标文件到缓存目录：多源依次尝试、断点续传、大小与 SHA256 终验。
/// 校验失败删除残包换源重试；本地缓存已校验通过则直接复用（spec §4.1）。
pub fn download(
    sources: &[String],
    t: &Target,
    dir: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建缓存目录失败: {e}"))?;
    let dest = dir.join(&t.name);
    if cache_valid(&dest, t) {
        return Ok(dest);
    }
    let part = dir.join(format!("{}.part", t.name));
    let mut last_err = String::from("没有可用下载源");
    for base in sources {
        let url = format!("{base}/{}", t.name);
        match fetch_from_source(&url, &part, t, progress) {
            Ok(()) => {
                if let Some(want) = t.size {
                    let got = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                    if got != want {
                        last_err = format!("{} 大小不符：{got} ≠ {want}", t.name);
                        let _ = fs::remove_file(&part);
                        let _ = fs::remove_file(stamp_path(&part));
                        continue;
                    }
                }
                if let Some(exp) = &t.sha256 {
                    let got = sha256_file(&part)?;
                    if !got.eq_ignore_ascii_case(exp) {
                        last_err = format!("{} SHA256 不符：{got}", t.name);
                        let _ = fs::remove_file(&part);
                        let _ = fs::remove_file(stamp_path(&part));
                        continue;
                    }
                }
                fs::rename(&part, &dest).map_err(|e| format!("保存缓存失败: {e}"))?;
                return Ok(dest);
            }
            Err(e) => last_err = e,
        }
    }
    Err(format!("下载 {} 失败：{last_err}", t.name))
}

/// 拉取并解析 staging.json（小文件，不续传；成功时落盘缓存供离线使用）。
pub fn fetch_manifest(sources: &[String], dir: &Path) -> Result<StagingManifest, String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建缓存目录失败: {e}"))?;
    let mut last_err = String::from("没有可用下载源");
    for base in sources {
        let url = format!("{base}/{MANIFEST_NAME}");
        let txt: Result<String, String> = if url.starts_with("https://") {
            let part = dir.join(format!("{MANIFEST_NAME}.fetch"));
            let mut cmd = Command::new("curl");
            cmd.args(["-sS", "--fail", "--retry", "3", "-o"]).arg(&part).arg(&url);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let r = match cmd.output() {
                Ok(o) if o.status.success() => fs::read_to_string(&part)
                    .map_err(|e| format!("读取 staging.json 失败: {e}")),
                Ok(o) => Err(format!("curl 拉取清单失败: {}", String::from_utf8_lossy(&o.stderr).trim())),
                Err(e) => Err(format!("启动 curl 失败: {e}")),
            };
            let _ = fs::remove_file(&part);
            r
        } else {
            match http_get(&url, None) {
                Ok((200, _, mut body)) => {
                    let mut s = String::new();
                    match body.read_to_string(&mut s) {
                        Ok(_) => Ok(s),
                        Err(e) => Err(format!("读取 staging.json 失败: {e}")),
                    }
                }
                Ok((status, _, _)) => Err(format!("HTTP {status} {url}")),
                Err(e) => Err(e),
            }
        };
        match txt.and_then(|s: String| StagingManifest::from_json(&s)) {
            Ok(m) => {
                let _ = fs::write(dir.join(MANIFEST_NAME), manifest_json(&m).unwrap_or_default());
                return Ok(m);
            }
            Err(e) => last_err = e,
        }
    }
    Err(format!("获取 {MANIFEST_NAME} 失败：{last_err}"))
}

fn manifest_json(m: &StagingManifest) -> Result<String, String> {
    serde_json::to_string_pretty(m).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aos_installer_core::model::FileEntry;

    #[test]
    fn resume_range_rules() {
        assert_eq!(resume_range(0, 100).as_deref(), Some("bytes=0-"));
        assert_eq!(resume_range(40, 100).as_deref(), Some("bytes=40-"));
        // 已下满 / 超过总长：不再续传（调用方处理）
        assert_eq!(resume_range(100, 100), None);
        assert_eq!(resume_range(120, 100), None);
        // 总长未知（u64::MAX 哨兵）时照常发 Range
        assert_eq!(resume_range(1024, u64::MAX).as_deref(), Some("bytes=1024-"));
    }

    #[test]
    fn content_range_parse() {
        assert_eq!(parse_content_range("bytes 512-1023/2048"), Some((512, 2048)));
        assert_eq!(parse_content_range("bytes 0-99/100"), Some((0, 100)));
        assert_eq!(parse_content_range("bytes */2048"), None);
        assert_eq!(parse_content_range("items 1-2/3"), None);
    }

    #[test]
    fn url_parse() {
        // 192.0.2.0/24 是 RFC 5737 保留的文档示例网段
        let (h, p, path) = parse_http_url("http://192.0.2.10/downloads/aos/staging/staging.json").unwrap();
        assert_eq!(h, "192.0.2.10");
        assert_eq!(p, 80);
        assert_eq!(path, "/downloads/aos/staging/staging.json");
        let (_, p2, _) = parse_http_url("http://host:8080/x").unwrap();
        assert_eq!(p2, 8080);
        assert!(parse_http_url("https://x/y").is_err());
        assert!(parse_http_url("http:///x").is_err());
    }

    #[test]
    fn manifest_targets_take_expected_from_files() {
        let m = StagingManifest {
            version: "2".into(),
            kernel: "6.x".into(),
            stage_img_bytes: 7 << 30,
            stage_img_sha256: "aa".into(),
            root_min_bytes: 20 << 30,
            boot_bytes: 1 << 30,
            files: vec![FileEntry {
                name: ESP_ZST.into(),
                sha256: "bb".into(),
                size: 1234,
            }],
            built_at: "now".into(),
        };
        let ts = targets(&m);
        // aos-stage.img.zst 不在 files 里：期望值缺省（走服务器长度 + 解压期终检）
        let stage = ts.iter().find(|t| t.name == STAGE_ZST).unwrap();
        assert_eq!(stage.size, None);
        assert_eq!(stage.sha256, None);
        // esp.tar.zst 在 files 里：大小与哈希严格取自清单
        let esp = ts.iter().find(|t| t.name == ESP_ZST).unwrap();
        assert_eq!(esp.size, Some(1234));
        assert_eq!(esp.sha256.as_deref(), Some("bb"));
        // required_bytes 语义（分区规划用）
        assert_eq!(m.required_bytes(), (7 + 1 + 20) << 30);
    }

    #[test]
    fn sha256_streaming_verify() {
        let dir = std::env::temp_dir().join(format!("aos-wb-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("blob.bin");
        fs::write(&f, b"hello").unwrap();
        // "hello" 的标准 SHA256
        assert_eq!(
            sha256_file(&f).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let t = Target {
            name: "blob.bin".into(),
            size: Some(5),
            sha256: Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into()),
        };
        assert!(cache_valid(&f, &t));
        // 哈希不符 → 缓存不可复用
        let bad = Target { sha256: Some("deadbeef".into()), ..t.clone() };
        assert!(!cache_valid(&f, &bad));
        // 尺寸不符 → 缓存不可复用
        let wrong_size = Target { size: Some(6), sha256: None, ..t.clone() };
        assert!(!cache_valid(&f, &wrong_size));
        let _ = fs::remove_dir_all(&dir);
    }

    /// 换版本后旧残包必须被判定为不可续传（真机事故回归用例）：
    /// 旧 .part 只有前缀时若继续 Range 续写，两个版本会被拼成一个校验必败的文件。
    #[test]
    fn stale_part_rejected_after_manifest_change() {
        let dir = std::env::temp_dir().join(format!("aos-wb-part-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let part = dir.join("aos-stage.img.zst.part");
        fs::write(&part, vec![7u8; 1024]).unwrap();

        let old = Target { name: "aos-stage.img.zst".into(), size: Some(4096), sha256: Some("aa".into()) };
        fs::write(stamp_path(&part), stamp_text(&old)).unwrap();
        assert!(part_is_current(&part, &old), "同版本残包应允许续传");

        let new = Target { name: "aos-stage.img.zst".into(), size: Some(8192), sha256: Some("bb".into()) };
        assert!(!part_is_current(&part, &new), "换版本后残包必须丢弃");

        // 无戳（历史残留）同样视为不可续传
        let _ = fs::remove_file(stamp_path(&part));
        assert!(!part_is_current(&part, &old));
        let _ = fs::remove_dir_all(&dir);
    }
}
