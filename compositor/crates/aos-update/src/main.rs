//! AOS 更新与固件维护 CLI
//!
//! 基于 bootc 的原子镜像机制：
//! - `status`   读取当前 / 暂存部署、更新通道与最近一次检查结果（无需 root）
//! - `check`    向仓库检查是否有新版本，并缓存结果（需 root，由 systemd 定时器调用）
//! - `upgrade`  下载并暂存更新（`bootc upgrade`）
//! - `rollback` 回到上一个部署（`bootc rollback`）
//! - `channel`  查看 / 切换 stable / edge 通道
//! - `firmware` 通过 fwupdmgr 查看或安装固件更新
//!
//! 顶栏更新徽标不直接访问镜像仓库：`check` 把结论写到
//! `/var/lib/aos/update-status.json`，合成器只读这份缓存。

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// 更新通道（stable / edge）
const CHANNEL_FILE: &str = "/etc/aos/update-channel";
/// 检查结果缓存（由 root 写入，桌面会话只读）
const STATE_FILE: &str = "/var/lib/aos/update-status.json";
/// 镜像内的版本标记
const RELEASE_FILE: &str = "/usr/lib/aos-release";
const DEFAULT_CHANNEL: &str = "stable";
/// 检查需要访问镜像仓库，给足时间
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);
/// 本地状态查询
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);

/// 供 `status --json` 输出、并作为检查缓存复用的结构
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub channel: String,
    pub version: String,
    pub available: bool,
    pub booted: String,
    pub staged: Option<String>,
    pub staged_version: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("错误：{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|item| item == "-h" || item == "--help") {
        print_usage();
        return Ok(());
    }
    let json = args.iter().any(|item| item == "--json");
    let positional: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|item| !item.starts_with("--"))
        .collect();
    let command = positional.first().copied().unwrap_or("status");

    match command {
        "status" => {
            let status = live_status();
            if json {
                print_json(&status);
            } else {
                print_status(&status);
            }
        }
        "check" => {
            require_root()?;
            let status = check_updates()?;
            if json {
                print_json(&status);
            } else {
                print_status(&status);
            }
        }
        "upgrade" => {
            require_root()?;
            upgrade()?;
        }
        "rollback" => {
            require_root()?;
            rollback()?;
        }
        "channel" => match positional.get(1) {
            Some(channel) => set_channel(channel)?,
            None => {
                let channel = read_channel();
                if json {
                    println!("{}", serde_json::json!({ "channel": channel }));
                } else {
                    println!("更新通道：{channel}");
                }
            }
        },
        "firmware" => firmware(positional.get(1).copied())?,
        other => bail!("未知子命令：{other}（--help 查看用法）"),
    }
    Ok(())
}

fn print_usage() {
    println!(
        "aos-update {}\n\n\
         用法：aos-update <子命令> [--json]\n\n\
         \x20 status                    读取当前更新状态与检查缓存\n\
         \x20 check                     检查新版本并写缓存（需 root）\n\
         \x20 upgrade                   下载并暂存更新（需 root）\n\
         \x20 rollback                  回滚到上一个部署（需 root）\n\
         \x20 channel [stable|edge]     查看或切换通道（需 root）\n\
         \x20 firmware [status|update]  固件更新（fwupdmgr；update 需 root）",
        env!("CARGO_PKG_VERSION")
    );
}

fn print_json(status: &UpdateStatus) {
    match serde_json::to_string(status) {
        Ok(text) => println!("{text}"),
        Err(_) => println!("{{}}"),
    }
}

fn print_status(status: &UpdateStatus) {
    println!("通道      {}", status.channel);
    println!(
        "当前版本  {}",
        if status.version.is_empty() {
            "未知"
        } else {
            &status.version
        }
    );
    println!(
        "当前部署  {}",
        if status.booted.is_empty() {
            "-"
        } else {
            &status.booted
        }
    );
    println!("暂存部署  {}", status.staged.as_deref().unwrap_or("-"));
    if let Some(version) = &status.staged_version {
        println!("暂存版本  {version}");
    }
    println!(
        "可更新    {}",
        if status.available {
            "是（sudo aos-update upgrade）"
        } else {
            "否"
        }
    );
    println!(
        "检查时间  {}",
        status.checked_at.as_deref().unwrap_or("尚未检查")
    );
    if let Some(error) = &status.error {
        println!("检查错误  {error}");
    }
}

/// 读取缓存并与 bootc 的实时状态合并（不需要 root）
fn live_status() -> UpdateStatus {
    let mut status = read_cached();
    if let Some(report) = bootc_report() {
        if let Some(version) = text_at(&report, &["status", "booted", "image", "version"]) {
            if !version.is_empty() {
                status.version = version;
            }
        }
        if let Some(image) = booted_image(&report) {
            status.booted = image;
        }
        let staged = report
            .pointer("/status/staged")
            .or_else(|| report.pointer("/status/booted/staged"))
            .filter(|value| !value.is_null());
        match staged {
            Some(staged) => {
                status.staged = staged_id(staged);
                status.staged_version = staged_version(staged);
                status.available = true;
            }
            None => {
                status.staged = None;
                status.staged_version = None;
            }
        }
    }
    if status.version.is_empty() {
        status.version = release_version().unwrap_or_default();
    }
    status
}

/// 检查更新：结果写入缓存，供顶栏徽标读取
fn check_updates() -> Result<UpdateStatus> {
    let mut status = live_status();
    match run_capture("bootc", &["upgrade", "--check"], CHECK_TIMEOUT) {
        Some((success, stdout, stderr)) => {
            let text = format!("{stdout}\n{stderr}").to_lowercase();
            if text.contains("no update") {
                status.available = false;
                status.error = None;
            } else if text.contains("update available") {
                status.available = true;
                status.error = None;
            } else if success {
                // 输出格式随 bootc 版本变化，没有明确提示时按「无更新」处理
                status.available = false;
                status.error = None;
            } else {
                status.error = first_line(&stderr)
                    .or_else(|| first_line(&stdout))
                    .or_else(|| Some("bootc 检查失败".into()));
            }
        }
        None => status.error = Some("bootc 不可用或检查超时".into()),
    }
    status.checked_at = Some(now_rfc3339());
    save_status(&status)?;
    Ok(status)
}

fn upgrade() -> Result<()> {
    let code = run_inherit("bootc", &["upgrade"])?;
    if code != 0 {
        bail!("bootc upgrade 失败（退出码 {code}）");
    }
    let mut status = live_status();
    status.available = false;
    status.checked_at = Some(now_rfc3339());
    status.error = None;
    save_status(&status)?;
    match &status.staged_version {
        Some(version) => println!("更新已暂存（{version}），重启后生效"),
        None => println!("更新已暂存，重启后生效"),
    }
    println!("如需撤回：sudo aos-update rollback");
    Ok(())
}

fn rollback() -> Result<()> {
    let code = run_inherit("bootc", &["rollback"])?;
    if code != 0 {
        bail!("bootc rollback 失败（退出码 {code}）");
    }
    println!("已切换回上一个部署，重启后生效");
    Ok(())
}

/// 切换通道：优先按当前镜像仓库换 tag，再调用 `bootc switch`
fn set_channel(channel: &str) -> Result<()> {
    if !matches!(channel, "stable" | "edge") {
        bail!("通道只能是 stable 或 edge");
    }
    require_root()?;
    write_file(CHANNEL_FILE, &format!("{channel}\n"), 0o644)?;
    println!("更新通道已设为 {channel}");

    if let Some(report) = bootc_report() {
        if let Some(image) = booted_image(&report) {
            let target = with_tag(&image, channel);
            if target != image {
                println!("切换镜像：{target}");
                let code = run_inherit("bootc", &["switch", "--quiet", &target])?;
                if code != 0 {
                    bail!("bootc switch 失败（退出码 {code}）");
                }
                println!("镜像已切换，重启后生效");
            }
        }
    }
    Ok(())
}

fn firmware(action: Option<&str>) -> Result<()> {
    match action.unwrap_or("status") {
        "status" => match run_inherit("fwupdmgr", &["get-updates"]) {
            // fwupdmgr 无更新时返回 2
            Ok(2) => println!("没有可用固件更新"),
            Ok(_) => {}
            Err(_) => println!("fwupd 未安装或不可用"),
        },
        "update" => {
            require_root()?;
            let code = run_inherit("fwupdmgr", &["update", "-y"])?;
            if code != 0 {
                bail!("固件更新失败（退出码 {code}）");
            }
            println!("固件更新已提交，按固件要求重启或断电后生效");
        }
        other => bail!("未知固件子命令：{other}（status / update）"),
    }
    Ok(())
}

fn read_cached() -> UpdateStatus {
    let mut status = std::fs::read_to_string(STATE_FILE)
        .ok()
        .and_then(|text| serde_json::from_str::<UpdateStatus>(&text).ok())
        .unwrap_or_default();
    status.channel = read_channel();
    status
}

fn save_status(status: &UpdateStatus) -> Result<()> {
    let body = format!(
        "{}\n",
        serde_json::to_string_pretty(status).context("序列化更新状态失败")?
    );
    write_file(STATE_FILE, &body, 0o644)
}

fn read_channel() -> String {
    std::fs::read_to_string(CHANNEL_FILE)
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| DEFAULT_CHANNEL.to_string())
}

fn release_version() -> Option<String> {
    std::fs::read_to_string(RELEASE_FILE)
        .ok()?
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("AOS_VERSION=")
                .map(|value| value.trim().trim_matches('"').to_string())
        })
}

fn bootc_report() -> Option<serde_json::Value> {
    let (success, stdout, _) = run_capture("bootc", &["status", "--json"], QUERY_TIMEOUT)?;
    if !success {
        return None;
    }
    serde_json::from_str(&stdout).ok()
}

fn text_at(value: &serde_json::Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_string)
}

/// 暂存部署可能是字符串 id，也可能是与 booted 同形的对象
fn staged_id(value: &serde_json::Value) -> Option<String> {
    if let Some(id) = value.as_str() {
        return Some(id.to_string());
    }
    image_ref(value).or_else(|| text_at(value, &["id"]))
}

fn staged_version(value: &serde_json::Value) -> Option<String> {
    text_at(value, &["image", "version"]).or_else(|| text_at(value, &["version"]))
}

/// bootc v1 的部署对象形如：
/// `{ "image": { "image": { "image": "ref", "transport": "registry" }, "version": "0.1" } }`
/// 兼容旧版本直接给字符串的布局
fn booted_image(report: &serde_json::Value) -> Option<String> {
    report.pointer("/status/booted").and_then(image_ref)
}

fn image_ref(deployment: &serde_json::Value) -> Option<String> {
    text_at(deployment, &["image", "image", "image"])
        .or_else(|| text_at(deployment, &["image", "image"]))
        .or_else(|| text_at(deployment, &["image"]))
}

/// 把镜像引用里的 tag 换成通道名，保留 registry 端口与 digest 处理
fn with_tag(image: &str, tag: &str) -> String {
    let base = image.split('@').next().unwrap_or(image);
    match base.rsplit_once(':') {
        Some((repo, last)) if !last.contains('/') => format!("{repo}:{tag}"),
        _ => format!("{base}:{tag}"),
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn now_rfc3339() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "0")
        .unwrap_or(false)
}

fn require_root() -> Result<()> {
    if is_root() {
        Ok(())
    } else {
        bail!("需要 root：sudo aos-update <子命令>")
    }
}

/// 带超时执行并捕获输出；超时会杀掉进程
fn run_capture(program: &str, args: &[&str], timeout: Duration) -> Option<(bool, String, String)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    Some((status.success(), stdout, stderr))
}

/// 继承标准输入输出执行（升级、固件等长任务保留原生进度）
fn run_inherit(program: &str, args: &[&str]) -> Result<i32> {
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("无法运行 {program}（系统未安装？）"))?;
    Ok(status.code().unwrap_or(1))
}

fn write_file(path: &str, body: &str, mode: u32) -> Result<()> {
    let path = Path::new(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建目录失败：{}", parent.display()))?;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "aos.tmp".into());
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    std::fs::write(&tmp, body).with_context(|| format!("写入失败：{}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("设置权限失败：{}", tmp.display()))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    std::fs::rename(&tmp, path).with_context(|| format!("替换失败：{}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 通道切换保留仓库与端口() {
        assert_eq!(
            with_tag("quay.io/aos/os:stable", "edge"),
            "quay.io/aos/os:edge"
        );
        assert_eq!(with_tag("quay.io/aos/os", "edge"), "quay.io/aos/os:edge");
        assert_eq!(
            with_tag("localhost:5000/aos/os", "edge"),
            "localhost:5000/aos/os:edge"
        );
        assert_eq!(
            with_tag("quay.io/aos/os@sha256:abc", "edge"),
            "quay.io/aos/os:edge"
        );
    }

    #[test]
    fn 读取bootc状态字段() {
        let report: serde_json::Value = serde_json::json!({
            "status": {
                "booted": {
                    "image": {
                        "image": { "image": "quay.io/aos/os:stable", "transport": "registry" },
                        "version": "0.1.2"
                    },
                    "staged": null
                },
                "staged": {
                    "image": {
                        "image": { "image": "quay.io/aos/os:stable", "transport": "registry" },
                        "version": "0.1.3"
                    }
                }
            }
        });
        assert_eq!(
            text_at(&report, &["status", "booted", "image", "version"]).as_deref(),
            Some("0.1.2")
        );
        assert_eq!(
            booted_image(&report).as_deref(),
            Some("quay.io/aos/os:stable")
        );
        let staged = report.pointer("/status/staged").unwrap();
        assert_eq!(staged_version(staged).as_deref(), Some("0.1.3"));
        assert_eq!(staged_id(staged).as_deref(), Some("quay.io/aos/os:stable"));
    }

    #[test]
    fn 状态缓存往返() {
        let status = UpdateStatus {
            channel: "edge".into(),
            version: "0.1.3".into(),
            available: true,
            booted: "quay.io/aos/os:edge".into(),
            staged: None,
            staged_version: None,
            checked_at: Some("2026-11-17T08:00:00+08:00".into()),
            error: None,
        };
        let text = serde_json::to_string(&status).unwrap();
        assert_eq!(serde_json::from_str::<UpdateStatus>(&text).unwrap(), status);
    }
}
