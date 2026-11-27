//! AOS 安全默认值 CLI
//!
//! 默认状态：SSH 关闭、firewalld 拒绝入站、sudo 需要密码。
//! 本工具只管理这三处的运行时开关，不涉及安装期磁盘加密。
//!
//! 用法：
//! ```text
//! aos-security status [--json]
//! aos-security ssh on|off|status
//! aos-security sudo 15m|1h|1d|permanent|off|status
//! aos-security firewall status
//! ```
//!
//! 需要 root 的子命令在非 root 下自动通过 sudo 重新执行；标准输入不是终端时
//! 使用 `sudo -n`，这样桌面会话里调用失败会立刻返回而不是等待密码。

use std::ffi::OsStr;
use std::io::IsTerminal;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, SecondsFormat};
use serde::{Deserialize, Serialize};

/// 只允许公钥登录 + 连接限速
const SSHD_CONF: &str = "/etc/ssh/sshd_config.d/90-aos.conf";
/// 临时免密 sudo 规则
const SUDOERS_FILE: &str = "/etc/sudoers.d/90-aos-timed";
/// 免密规则的元数据（用户、模式、到期时间）
const GRANT_FILE: &str = "/etc/aos/sudo-grant.json";
/// 到期撤销用的 transient timer
const SUDO_TIMER: &str = "aos-sudo-expire.timer";
/// transient 服务名前缀（systemd-run --unit=aos-sudo-expire）
const SUDO_UNIT: &str = "aos-sudo-expire";

const SSHD_CONF_BODY: &str = "\
# 由 aos-security 生成；关闭 SSH 请执行 sudo aos-security ssh off
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin no
PubkeyAuthentication yes
MaxAuthTries 3
MaxStartups 3:30:10
LoginGraceTime 20
";

/// 供 `status --json` 输出；合成器只取其中需要的字段
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityStatus {
    pub ssh_enabled: bool,
    pub ssh_config: bool,
    pub firewall_available: bool,
    pub firewall_running: bool,
    pub firewall_services: Vec<String>,
    pub firewall_ports: Vec<String>,
    pub sudo_active: bool,
    pub sudo_permanent: bool,
    pub sudo_until: Option<String>,
    pub sudo_user: Option<String>,
}

/// 免密 sudo 的元数据
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SudoGrant {
    user: String,
    /// timed / permanent
    mode: String,
    granted_at: String,
    expires_at: Option<String>,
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

    match positional.first().copied().unwrap_or("status") {
        "status" => print_all(&collect_status(), json),
        "ssh" => match positional.get(1).copied().unwrap_or("status") {
            "on" => ssh_on()?,
            "off" => ssh_off()?,
            "status" => {
                if json {
                    print_json(&collect_status());
                }
                let status = collect_status();
                println!("{}", ssh_line(&status));
            }
            other => bail!("未知 ssh 操作：{other}（on / off / status）"),
        },
        "sudo" => match positional.get(1).copied().unwrap_or("status") {
            "status" => {
                let status = collect_status();
                if json {
                    print_json(&status);
                } else {
                    println!("{}", sudo_line(&status));
                }
            }
            duration @ ("15m" | "1h" | "1d" | "permanent") => sudo_grant(duration)?,
            "off" => sudo_off()?,
            other => bail!("未知 sudo 操作：{other}（15m / 1h / 1d / permanent / off / status）"),
        },
        "firewall" => match positional.get(1).copied().unwrap_or("status") {
            "status" => {
                let status = collect_status();
                if json {
                    print_json(&status);
                } else {
                    println!("{}", firewall_line(&status));
                }
            }
            other => bail!("未知 firewall 操作：{other}（只支持 status）"),
        },
        other => bail!("未知子命令：{other}（--help 查看用法）"),
    }
    Ok(())
}

fn print_usage() {
    println!(
        "aos-security {}\n\n\
         用法：aos-security <子命令> [--json]\n\n\
         \x20 status                                       汇总安全状态\n\
         \x20 ssh on|off|status                            开关 SSH（仅公钥 + 限速）\n\
         \x20 sudo 15m|1h|1d|permanent|off|status          定时 / 永久免密 sudo\n\
         \x20 firewall status                             防火墙默认入站策略",
        env!("CARGO_PKG_VERSION")
    );
}

fn print_json(status: &SecurityStatus) {
    match serde_json::to_string(status) {
        Ok(text) => println!("{text}"),
        Err(_) => println!("{{}}"),
    }
}

fn print_all(status: &SecurityStatus, json: bool) {
    if json {
        print_json(status);
        return;
    }
    println!("{}", ssh_line(status));
    println!("{}", firewall_line(status));
    println!("{}", sudo_line(status));
}

fn ssh_line(status: &SecurityStatus) -> String {
    if status.ssh_enabled {
        "SSH：已开启（仅公钥 + 连接限速）".to_string()
    } else {
        "SSH：已关闭".to_string()
    }
}

fn firewall_line(status: &SecurityStatus) -> String {
    if !status.firewall_available {
        return "防火墙：firewalld 未安装".to_string();
    }
    if !status.firewall_running {
        return "防火墙：firewalld 未运行".to_string();
    }
    if status.firewall_services.is_empty() && status.firewall_ports.is_empty() {
        return "防火墙：运行中，默认拒绝入站（无开放服务）".to_string();
    }
    format!(
        "防火墙：运行中，放行服务 [{}] 端口 [{}]",
        status.firewall_services.join(","),
        status.firewall_ports.join(",")
    )
}

fn sudo_line(status: &SecurityStatus) -> String {
    if !status.sudo_active {
        return "免密 sudo：关闭（默认需要密码）".to_string();
    }
    let user = status.sudo_user.as_deref().unwrap_or("当前用户");
    if status.sudo_permanent {
        return format!("免密 sudo：永久开启（{user}）");
    }
    match &status.sudo_until {
        Some(until) => format!("免密 sudo：开启至 {until}（{user}）"),
        None => format!("免密 sudo：开启（{user}）"),
    }
}

fn collect_status() -> SecurityStatus {
    let ssh_enabled = command_stdout("systemctl", &["is-active", "sshd"])
        .map(|text| text.trim() == "active")
        .unwrap_or(false);

    let firewall_available = command_stdout("firewall-cmd", &["--version"]).is_some();
    // 普通用户调用 firewall-cmd --state 会走 polkit；会话里没有 agent 时必然
    // 返回 “Authorization failed”，因此用 systemctl 判断运行状态。
    let firewall_running = firewall_available && firewalld_running();
    let mut firewall_services = Vec::new();
    let mut firewall_ports = Vec::new();
    if firewall_running {
        // 有权限时以运行时配置为准，否则退回 public zone 的永久配置
        let (zone_services, zone_ports) = zone_public_entries();
        firewall_services = command_stdout("firewall-cmd", &["--list-services"])
            .map(|text| text.split_whitespace().map(str::to_string).collect())
            .unwrap_or(zone_services);
        firewall_ports = command_stdout("firewall-cmd", &["--list-ports"])
            .map(|text| text.split_whitespace().map(str::to_string).collect())
            .unwrap_or(zone_ports);
    }

    let grant = read_grant();
    let (sudo_active, sudo_permanent, sudo_until) = sudo_state(&grant);
    SecurityStatus {
        ssh_enabled,
        ssh_config: Path::new(SSHD_CONF).exists(),
        firewall_available,
        firewall_running,
        firewall_services,
        firewall_ports,
        sudo_active,
        sudo_permanent,
        sudo_until,
        sudo_user: grant.map(|grant| grant.user),
    }
}

fn sudo_state(grant: &Option<SudoGrant>) -> (bool, bool, Option<String>) {
    if !Path::new(SUDOERS_FILE).exists() {
        return (false, false, None);
    }
    let Some(grant) = grant else {
        // 规则存在但元数据缺失（手工写入或旧版本），按已开启处理
        return (true, false, None);
    };
    grant_state(grant)
}

/// 只看元数据判断免密是否仍有效
fn grant_state(grant: &SudoGrant) -> (bool, bool, Option<String>) {
    if grant.mode == "permanent" {
        return (true, true, None);
    }
    match grant.expires_at.as_deref().and_then(parse_time) {
        Some(until) if until > Local::now() => (
            true,
            false,
            Some(until.to_rfc3339_opts(SecondsFormat::Secs, false)),
        ),
        Some(_) => (false, false, None),
        None => (true, false, None),
    }
}

fn ssh_on() -> Result<()> {
    ensure_root()?;
    if !Path::new("/etc/ssh").exists() {
        bail!("系统未安装 openssh-server");
    }
    write_file(SSHD_CONF, SSHD_CONF_BODY, 0o644)?;
    if !run_success("sshd", &["-t"]) {
        let _ = std::fs::remove_file(SSHD_CONF);
        bail!("sshd 配置校验失败，已回滚");
    }
    if !run_success("systemctl", &["enable", "--now", "sshd"]) {
        let _ = std::fs::remove_file(SSHD_CONF);
        bail!("启动 sshd 失败（journalctl -u sshd 查看原因）");
    }
    if firewalld_running() {
        let _ = run_success("firewall-cmd", &["--add-service=ssh"]);
        let _ = run_success("firewall-cmd", &["--permanent", "--add-service=ssh"]);
    }
    println!("SSH 已开启：仅公钥登录，连接限速 3:30:10");
    println!("把公钥追加到 ~/.ssh/authorized_keys 后即可登录");
    Ok(())
}

fn ssh_off() -> Result<()> {
    ensure_root()?;
    let _ = run_success("systemctl", &["disable", "--now", "sshd"]);
    if firewalld_running() {
        let _ = run_success("firewall-cmd", &["--remove-service=ssh"]);
        let _ = run_success("firewall-cmd", &["--permanent", "--remove-service=ssh"]);
    }
    println!("SSH 已关闭");
    Ok(())
}

fn sudo_grant(duration: &str) -> Result<()> {
    ensure_root()?;
    let user = grant_user()?;
    let now = Local::now();
    let (mode, until) = match duration {
        "permanent" => ("permanent", None),
        other => {
            let span = match other {
                "15m" => chrono::Duration::minutes(15),
                "1h" => chrono::Duration::hours(1),
                "1d" => chrono::Duration::days(1),
                _ => unreachable!("时长已在参数解析时校验"),
            };
            ("timed", Some(now + span))
        }
    };

    let body = format!(
        "# aos-security 管理的免密规则；撤销：sudo aos-security sudo off\n\
         {user} ALL=(ALL) NOPASSWD: ALL\n"
    );
    write_sudoers(&body)?;
    let grant = SudoGrant {
        user: user.clone(),
        mode: mode.to_string(),
        granted_at: now.to_rfc3339_opts(SecondsFormat::Secs, false),
        expires_at: until.map(|value| value.to_rfc3339_opts(SecondsFormat::Secs, false)),
    };
    write_grant(&grant)?;

    stop_sudo_timer();
    if duration != "permanent" {
        let exe = std::env::current_exe().context("定位自身可执行文件失败")?;
        let arguments = vec![
            "--quiet".to_string(),
            "--collect".to_string(),
            format!("--unit={SUDO_UNIT}"),
            format!("--on-active={duration}"),
            exe.to_string_lossy().into_owned(),
            "sudo".to_string(),
            "off".to_string(),
        ];
        let scheduled = run_success("systemd-run", &arguments);
        if !scheduled {
            println!("警告：定时撤销未排程，请手动执行 sudo aos-security sudo off");
        }
    }

    if duration == "permanent" {
        println!("免密 sudo 已永久开启：{user}");
        println!("撤销：sudo aos-security sudo off");
    } else {
        println!("免密 sudo 已开启：{user}（{duration} 后自动撤销）");
    }
    Ok(())
}

fn sudo_off() -> Result<()> {
    ensure_root()?;
    let _ = std::fs::remove_file(SUDOERS_FILE);
    let _ = std::fs::remove_file(GRANT_FILE);
    stop_sudo_timer();
    println!("免密 sudo 已关闭");
    Ok(())
}

fn write_sudoers(body: &str) -> Result<()> {
    let tmp = "/etc/sudoers.d/.aos-security-tmp";
    write_file(tmp, body, 0o440)?;
    if !run_success("visudo", &["-cf", tmp]) {
        let _ = std::fs::remove_file(tmp);
        bail!("sudoers 语法校验失败，未写入");
    }
    std::fs::rename(tmp, SUDOERS_FILE).context("安装 sudoers 规则失败")?;
    Ok(())
}

fn read_grant() -> Option<SudoGrant> {
    let text = std::fs::read_to_string(GRANT_FILE).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_grant(grant: &SudoGrant) -> Result<()> {
    let body = format!(
        "{}\n",
        serde_json::to_string_pretty(grant).context("序列化免密规则失败")?
    );
    write_file(GRANT_FILE, &body, 0o644)
}

fn stop_sudo_timer() {
    let _ = run_success("systemctl", &["stop", SUDO_TIMER]);
    let _ = run_success("systemctl", &["reset-failed", SUDO_UNIT]);
    let _ = run_success("systemctl", &["reset-failed", SUDO_TIMER]);
}

fn grant_user() -> Result<String> {
    let user = std::env::var("SUDO_USER")
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(|| command_stdout("id", &["-un"]).map(|text| text.trim().to_string()))
        .unwrap_or_default();
    let valid = !user.is_empty()
        && !user
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_digit())
        && user
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
    if !valid {
        bail!("无法确定要授权的用户名（可用 SUDO_USER 指定）");
    }
    Ok(user)
}

fn parse_time(text: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|value| value.with_timezone(&Local))
}

fn firewalld_running() -> bool {
    command_stdout("systemctl", &["is-active", "firewalld"])
        .map(|text| text.trim() == "active")
        .unwrap_or(false)
}

/// 从 public zone 的永久配置里读取放行服务与端口
///
/// 无 polkit agent 的普通用户会话里 `firewall-cmd` 不可用，只能读文件。
fn zone_public_entries() -> (Vec<String>, Vec<String>) {
    let Ok(text) = std::fs::read_to_string("/etc/firewalld/zones/public.xml") else {
        return (Vec::new(), Vec::new());
    };
    let mut services = Vec::new();
    let mut ports = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("<service name=\"") {
            if let Some(name) = rest.split('"').next() {
                services.push(name.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("<port port=\"") {
            let mut parts = rest.split('"');
            if let (Some(port), Some(_), Some(protocol)) =
                (parts.next(), parts.next(), parts.next())
            {
                ports.push(format!("{port}/{protocol}"));
            }
        }
    }
    (services, ports)
}

fn is_root() -> bool {
    command_stdout("id", &["-u"])
        .map(|text| text.trim() == "0")
        .unwrap_or(false)
}

fn ensure_root() -> Result<()> {
    if is_root() {
        return Ok(());
    }
    escalate();
}

/// 用 sudo 重新执行自己；成功则原进程以 0 退出
fn escalate() -> ! {
    let mut command = Command::new("sudo");
    if !std::io::stdin().is_terminal() {
        command.arg("-n");
    }
    match std::env::current_exe() {
        Ok(exe) => {
            command.arg(exe);
        }
        Err(_) => {
            command.arg("aos-security");
        }
    }
    command.args(std::env::args().skip(1));
    let hint = std::env::args().skip(1).collect::<Vec<_>>().join(" ");

    match command.status() {
        Ok(status) if status.success() => std::process::exit(0),
        Ok(_) => {
            eprintln!("需要管理员权限：sudo aos-security {hint}");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("需要管理员权限（sudo 不可用：{error}）");
            std::process::exit(1);
        }
    }
}

fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn run_success<S: AsRef<OsStr>>(program: &str, args: &[S]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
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

    fn grant(mode: &str, expires_at: Option<String>) -> SudoGrant {
        SudoGrant {
            user: "aos".into(),
            mode: mode.into(),
            granted_at: "2026-11-17T08:00:00+08:00".into(),
            expires_at,
        }
    }

    #[test]
    fn 到期时间决定免密是否生效() {
        let future = (Local::now() + chrono::Duration::minutes(15))
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        let past = (Local::now() - chrono::Duration::minutes(1))
            .to_rfc3339_opts(SecondsFormat::Secs, false);

        assert!(grant_state(&grant("timed", Some(future))).0);
        assert!(!grant_state(&grant("timed", Some(past))).0);
        let permanent = grant_state(&grant("permanent", None));
        assert!(permanent.0 && permanent.1);
    }

    #[test]
    fn 状态结构可序列化() {
        let status = SecurityStatus {
            ssh_enabled: true,
            ssh_config: true,
            firewall_available: true,
            firewall_running: true,
            firewall_services: vec!["ssh".into()],
            firewall_ports: vec!["6000-6001/udp".into()],
            sudo_active: true,
            sudo_permanent: false,
            sudo_until: Some("2026-11-17T09:00:00+08:00".into()),
            sudo_user: Some("aos".into()),
        };
        let text = serde_json::to_string(&status).unwrap();
        let back: SecurityStatus = serde_json::from_str(&text).unwrap();
        assert_eq!(back.firewall_services, vec!["ssh".to_string()]);
        assert!(back.ssh_enabled);
    }
}
