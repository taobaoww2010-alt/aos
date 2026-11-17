//! AOS 崩溃诊断
//!
//! 从 `coredumpctl` 读取本机崩溃，生成 Markdown 报告，并可把报告交给首启
//! 选择的 Agent CLI 做进一步分析。只调用系统命令，不引入新的采集依赖。
//!
//! 用法：
//! ```text
//! aos-crash list [--json]
//! aos-crash diagnose [PID|序号] [--ai]
//! aos-crash latest [--json]
//! ```

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

/// 报告里最多保留的 `coredumpctl info` 行数
const MAX_INFO_LINES: usize = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CrashEntry {
    /// coredumpctl 的原始时间列
    time: String,
    pid: u32,
    uid: u32,
    gid: u32,
    /// SIGSEGV / 11 等
    signal: String,
    /// present / missing / none
    corefile: String,
    exe: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LatestCrash {
    created_at: String,
    time: String,
    pid: u32,
    signal: String,
    exe: String,
    report: String,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print_usage();
            Ok(())
        }
        Some("list") => list(&args[1..]),
        Some("diagnose") => diagnose_cmd(&args[1..]),
        Some("latest") => latest(&args[1..]),
        Some(other) => bail!("未知命令：{other}（--help 查看用法）"),
    }
}

fn print_usage() {
    println!(
        "aos-crash {}\n\n\
         用法：\n\
         \x20 aos-crash list [--json]            列出最近的崩溃\n\
         \x20 aos-crash diagnose [PID|序号] [--ai]  生成诊断报告（默认最新一条）\n\
         \x20 aos-crash latest [--json]          查看最近一次诊断\n\n\
         \x20 --ai  把报告交给首启选择的 Agent CLI 进一步分析（需要已安装并登录）",
        env!("CARGO_PKG_VERSION")
    );
}

fn list(args: &[String]) -> Result<()> {
    let entries = list_entries()?;
    if args.iter().any(|arg| arg == "--json") {
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }
    if entries.is_empty() {
        println!("没有崩溃记录（coredumpctl 无数据）");
        return Ok(());
    }
    println!(
        "{:<10} {:<6} {:<9} {:<8} EXE",
        "PID", "SIG", "COREFILE", "TIME"
    );
    for entry in entries.iter().rev() {
        println!(
            "{:<10} {:<6} {:<9} {:<8} {}",
            entry.pid,
            short_signal(&entry.signal),
            entry.corefile,
            entry.time,
            entry.exe
        );
    }
    println!("\n共 {} 条；用 aos-crash diagnose 生成报告", entries.len());
    Ok(())
}

fn diagnose_cmd(args: &[String]) -> Result<()> {
    let mut selector = None;
    let mut ai = false;
    for arg in args {
        match arg.as_str() {
            "--ai" => ai = true,
            other if !other.starts_with('-') => selector = Some(other.to_string()),
            other => bail!("未知参数：{other}"),
        }
    }

    let entries = list_entries()?;
    if entries.is_empty() {
        bail!("没有崩溃记录；先确认 systemd-coredump 已启用并复现一次崩溃");
    }
    let entry = match selector {
        Some(selector) => select(&entries, &selector)?,
        None => entries.last().cloned().expect("非空"),
    };
    let path = diagnose(&entry, ai)?;
    println!("报告：{}", path.display());
    println!(
        "摘要：{} {} · {} · {}",
        entry.signal,
        short_signal(&entry.signal),
        entry.exe,
        entry.time
    );
    Ok(())
}

fn latest(args: &[String]) -> Result<()> {
    let path = state_dir()?.join("crash").join("latest.json");
    let text =
        fs::read_to_string(&path).with_context(|| format!("还没有诊断记录：{}", path.display()))?;
    if args.iter().any(|arg| arg == "--json") {
        println!("{}", text.trim());
        return Ok(());
    }
    let latest: LatestCrash = serde_json::from_str(&text)?;
    println!("最近诊断：{}", latest.created_at);
    println!(
        "{} {} · {} (PID {})",
        latest.signal,
        short_signal(&latest.signal),
        latest.exe,
        latest.pid
    );
    println!("报告：{}", latest.report);
    Ok(())
}

/// 读取 `coredumpctl list` 并解析
fn list_entries() -> Result<Vec<CrashEntry>> {
    let output = Command::new("coredumpctl")
        .args(["list", "--no-pager", "--no-legend"])
        .output()
        .context("启动 coredumpctl 失败（需要 systemd）")?;
    if !output.status.success() {
        bail!(
            "coredumpctl list 失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().filter_map(parse_line).collect())
}

/// 解析一行：TIME PID UID GID SIG COREFILE EXE [SIZE]
///
/// TIME 含空格，systemd 259 起末尾还多一列 core 大小；因此先定位 COREFILE，
/// 再按固定偏移取 pid/uid/gid/sig 与 exe，尾部多余列忽略。
fn parse_line(line: &str) -> Option<CrashEntry> {
    const COREFILES: [&str; 6] = [
        "present",
        "missing",
        "none",
        "journal",
        "external",
        "truncated",
    ];
    let parts: Vec<&str> = line.split_whitespace().collect();
    let core = parts
        .iter()
        .position(|part| COREFILES.contains(&part.to_ascii_lowercase().as_str()))?;
    if core < 4 {
        return None;
    }
    let pid = parts.get(core.checked_sub(4)?)?.parse().ok()?;
    let uid = parts.get(core - 3)?.parse().unwrap_or(0);
    let gid = parts.get(core - 2)?.parse().unwrap_or(0);
    let signal = parts.get(core - 1)?.to_string();
    let corefile = parts.get(core)?.to_string();
    let exe = parts.get(core + 1)?.to_string();
    let time = parts[..core - 4].join(" ");
    Some(CrashEntry {
        time,
        pid,
        uid,
        gid,
        signal,
        corefile,
        exe,
    })
}

/// 选择崩溃：先按 PID，再按 1 起序号（从新到旧展示）
fn select(entries: &[CrashEntry], selector: &str) -> Result<CrashEntry> {
    if let Ok(pid) = selector.parse::<u32>() {
        if let Some(entry) = entries.iter().find(|entry| entry.pid == pid) {
            return Ok(entry.clone());
        }
        if pid > 0 {
            let index = pid as usize - 1;
            if let Some(entry) = entries.iter().rev().nth(index) {
                return Ok(entry.clone());
            }
        }
    }
    bail!("找不到崩溃：{selector}（用 aos-crash list 查看）")
}

/// 生成报告并写 `latest.json`
fn diagnose(entry: &CrashEntry, ai: bool) -> Result<PathBuf> {
    let info = command_text(
        "coredumpctl",
        &["info", &entry.pid.to_string(), "--no-pager"],
    )
    .unwrap_or_else(|| "coredumpctl info 无输出".to_string());
    let info: String = info
        .lines()
        .take(MAX_INFO_LINES)
        .collect::<Vec<_>>()
        .join("\n");

    let package = command_text("rpm", &["-qf", &entry.exe]).unwrap_or_else(|| "未知".to_string());
    let kernel = command_text("uname", &["-r"]).unwrap_or_else(|| "未知".to_string());
    let recent = command_text("rpm", &["-qa", "--last"])
        .map(|text| text.lines().take(6).collect::<Vec<_>>().join("\n"))
        .unwrap_or_else(|| "无".to_string());

    let mut report = String::new();
    report.push_str("# AOS 崩溃诊断\n\n");
    report.push_str(&format!("- 时间：{}\n", entry.time));
    report.push_str(&format!("- 进程：{}（PID {}）\n", entry.exe, entry.pid));
    report.push_str(&format!(
        "- 信号：{} — {}\n",
        entry.signal,
        signal_hint(&entry.signal)
    ));
    report.push_str(&format!("- 核心文件：{}\n", entry.corefile));
    report.push_str(&format!("- 软件包：{}\n", package.trim()));
    report.push_str(&format!("- 内核：{}\n\n", kernel.trim()));

    report.push_str("## coredumpctl info\n\n```text\n");
    report.push_str(&info);
    report.push_str("\n```\n\n");

    report.push_str("## 最近安装 / 更新\n\n```text\n");
    report.push_str(&recent);
    report.push_str("\n```\n\n");

    report.push_str("## 建议\n\n");
    for line in advice(entry) {
        report.push_str(&format!("- {line}\n"));
    }

    if ai {
        report.push_str("\n## Agent 诊断\n\n");
        report.push_str(&ai_diagnose(&report));
        report.push('\n');
    }

    let dir = state_dir()?.join("crash");
    fs::create_dir_all(&dir).with_context(|| format!("创建目录失败：{}", dir.display()))?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("crash-{stamp}-{}.md", entry.pid));
    fs::write(&path, &report).with_context(|| format!("写入报告失败：{}", path.display()))?;

    let latest = LatestCrash {
        created_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        time: entry.time.clone(),
        pid: entry.pid,
        signal: entry.signal.clone(),
        exe: entry.exe.clone(),
        report: path.display().to_string(),
    };
    let json = serde_json::to_vec_pretty(&latest)?;
    let tmp = dir.join("latest.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, dir.join("latest.json"))?;

    Ok(path)
}

/// 信号解释与通用的下一步
fn advice(entry: &CrashEntry) -> Vec<String> {
    let mut lines = vec![
        format!(
            "确认是否稳定复现：直接在终端运行 `{}`，记录触发操作",
            entry.exe
        ),
        "查看完整栈：`coredumpctl info <PID>`，关注最上面的非 libc 帧".to_string(),
    ];
    match signal_key(&entry.signal) {
        "SEGV" | "BUS" => {
            lines.push("访问非法内存：优先检查最近更新的驱动、插件或第三方库".to_string());
            lines.push("若有 debuginfo 包，可安装后用 `coredumpctl debug` 查看源码行".to_string());
        }
        "ABRT" => {
            lines
                .push("主动 abort：多为断言失败或未处理异常，查看 stderr 与日志上下文".to_string());
            lines.push("用 `journalctl --since \"2 min ago\"` 对照崩溃前日志".to_string());
        }
        "KILL" => {
            lines.push(
                "SIGKILL 常见于 OOM 或手动结束：检查 `journalctl -k | grep -i oom`".to_string(),
            );
        }
        "TERM" => {
            lines.push("SIGTERM 多为服务停止或超时，检查对应 systemd 单元的退出原因".to_string());
        }
        _ => {
            lines.push(format!(
                "信号 {} 没有专用建议，先按通用流程收集栈与日志",
                entry.signal
            ));
        }
    }
    lines.push("生成汇总：`aos-crash diagnose --ai` 可交给首启选择的 Agent".to_string());
    lines
}

fn signal_key(signal: &str) -> &'static str {
    match signal.to_ascii_uppercase().as_str() {
        "SIGSEGV" | "11" => "SEGV",
        "SIGBUS" | "7" => "BUS",
        "SIGABRT" | "6" => "ABRT",
        "SIGKILL" | "9" => "KILL",
        "SIGTERM" | "15" => "TERM",
        "SIGILL" | "4" => "ILL",
        "SIGFPE" | "8" => "FPE",
        _ => "OTHER",
    }
}

fn signal_hint(signal: &str) -> &'static str {
    match signal_key(signal) {
        "SEGV" => "非法内存访问（空指针、越界、释放后使用）",
        "BUS" => "总线错误（对齐错误或映射文件被截断）",
        "ABRT" => "进程主动 abort（断言、未捕获异常或库检测到不一致）",
        "KILL" => "被强制终止（常见于内存不足或手动 kill）",
        "TERM" => "收到终止请求（服务停止或超时）",
        "ILL" => "非法指令（ABI 不匹配或损坏的二进制）",
        "FPE" => "算术异常（除以零等）",
        _ => "未知信号",
    }
}

fn short_signal(signal: &str) -> String {
    signal
        .strip_prefix("SIG")
        .unwrap_or(signal)
        .chars()
        .take(6)
        .collect()
}

/// 调用 OpenCode 分析报告（AOS 只集成 OpenCode）
fn ai_diagnose(report: &str) -> String {
    const PROVIDERS: [(&str, &str); 1] = [("opencode", "OPENCODE")];

    let Some(agent) = selected_agent() else {
        return ":: 首启向导尚未选择 Agent（`~/.config/aos/welcome.json`），跳过 AI 诊断。\n"
            .to_string();
    };
    let Some((id, name)) = PROVIDERS
        .iter()
        .find(|(id, _)| *id == agent.as_str())
        .copied()
    else {
        return format!(":: 首启选择的 Agent `{agent}` 不在支持列表，跳过 AI 诊断。\n");
    };
    if which(id).is_none() {
        return format!(
            ":: 未安装 {name}，先运行 `aos-agentd --install {id}`，或把报告手动贴给已安装的 Agent。\n"
        );
    }

    let prompt = format!(
        "你是 AOS 的崩溃诊断助手。下面是从本机 coredumpctl 生成的报告。\n\
         请用中文输出：1) 最可能的根因假设；2) 立即可执行的 3 条排查命令；\
         3) 如需上报，需要补充哪些信息。\n\n{report}"
    );
    match run_agent(id, &["run", &prompt]) {
        Ok(text) if !text.trim().is_empty() => text,
        Ok(_) => ":: Agent 没有返回内容。\n".to_string(),
        Err(error) => format!(":: 调用 {name} 失败：{error}\n"),
    }
}

fn run_agent(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("启动 {program} 失败"))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "退出码 {:?}：{}",
            output.status.code(),
            stderr.trim().chars().take(400).collect::<String>()
        );
    }
    Ok(text)
}

fn command_text(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Some(text.trim_end().to_string())
}

fn selected_agent() -> Option<String> {
    let dir = config_dir()?;
    let text = fs::read_to_string(dir.join("aos").join("welcome.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("agent")?.as_str().map(str::to_string)
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    home_dir().map(|home| home.join(".config"))
}

fn state_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir).join("aos"));
        }
    }
    let home = std::env::var_os("HOME").context("HOME 未设置，无法定位状态目录")?;
    Ok(PathBuf::from(home).join(".local/state/aos"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

fn which(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析_coredumpctl_行() {
        let line = "Sun 2026-11-17 05:31:00 UTC   1234  1000  1000 SIGSEGV present /usr/bin/foo";
        let entry = parse_line(line).unwrap();
        assert_eq!(entry.pid, 1234);
        assert_eq!(entry.uid, 1000);
        assert_eq!(entry.signal, "SIGSEGV");
        assert_eq!(entry.corefile, "present");
        assert_eq!(entry.exe, "/usr/bin/foo");
        assert_eq!(entry.time, "Sun 2026-11-17 05:31:00 UTC");

        // systemd 259：末尾多一列 core 大小，且信号可能是数字
        let sized = "Tue 2026-11-17 05:44:35 UTC 298815 1000 1000 11 present /usr/bin/bash 39.2K";
        let entry = parse_line(sized).unwrap();
        assert_eq!(entry.pid, 298815);
        assert_eq!(entry.signal, "11");
        assert_eq!(entry.exe, "/usr/bin/bash");
        assert_eq!(entry.time, "Tue 2026-11-17 05:44:35 UTC");
    }

    #[test]
    fn 忽略表头与残缺行() {
        assert!(parse_line("TIME PID UID GID SIG COREFILE EXE").is_none());
        assert!(parse_line("too short").is_none());
        assert!(parse_line("Sun 2026-11-17 05:31:00 1 2 3 SIGSEGV").is_none());
    }

    #[test]
    fn 信号解释覆盖常见崩溃() {
        assert_eq!(signal_key("SIGSEGV"), "SEGV");
        assert_eq!(signal_key("11"), "SEGV");
        assert_eq!(signal_key("SIGABRT"), "ABRT");
        assert_eq!(signal_key("9"), "KILL");
        assert!(signal_hint("SIGSEGV").contains("内存"));
        assert_eq!(short_signal("SIGSEGV"), "SEGV");
    }

    #[test]
    fn 建议包含可执行命令() {
        let entry = CrashEntry {
            time: "now".into(),
            pid: 7,
            uid: 1000,
            gid: 1000,
            signal: "SIGSEGV".into(),
            corefile: "present".into(),
            exe: "/usr/bin/foo".into(),
        };
        let advice = advice(&entry).join("\n");
        assert!(advice.contains("/usr/bin/foo"));
        assert!(advice.contains("coredumpctl info"));
    }

    #[test]
    fn 按_pid_或序号选择() {
        let entries = vec![
            CrashEntry {
                time: "a".into(),
                pid: 10,
                uid: 1000,
                gid: 1000,
                signal: "SIGSEGV".into(),
                corefile: "present".into(),
                exe: "/a".into(),
            },
            CrashEntry {
                time: "b".into(),
                pid: 20,
                uid: 1000,
                gid: 1000,
                signal: "SIGABRT".into(),
                corefile: "present".into(),
                exe: "/b".into(),
            },
        ];
        assert_eq!(select(&entries, "10").unwrap().exe, "/a");
        // 序号 1 表示最新一条
        assert_eq!(select(&entries, "1").unwrap().exe, "/b");
        assert!(select(&entries, "99").is_err());
    }
}
