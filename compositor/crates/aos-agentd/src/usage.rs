//! 本地 OpenCode 探测与用量汇总
//!
//! AOS 只集成 OpenCode 一个 Agent CLI：它开源、可审计，并且本地保留了完整的
//! 会话用量。本模块只读本机数据，不调用模型、不访问网络（安装命令本身除外）。
//!
//! 数据来源按优先级：
//! 1. `opencode debug paths db`（或常见位置）找到 SQLite 数据库，用 `sqlite3`
//!    读取 assistant 消息的 tokens / cost
//! 2. 旧版 OpenCode 的 JSON 存储 `~/.local/share/opencode/storage`
//!
//! 产出 `<state>/agents/usage.json`，供 `aos-agent-panel` 直接读取展示。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use chrono::{Local, TimeZone};
use serde::Serialize;
use serde_json::Value;
use tracing::{info, warn};

/// 单次扫描最多处理的文件数
const MAX_FILES: usize = 600;
/// 超过这个大小的文件跳过
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// 旧版 JSON 目录递归深度
const MAX_DEPTH: usize = 5;
/// 旧版 JSON 存储目录（相对 HOME）
const LEGACY_DIR: &str = ".local/share/opencode/storage";

#[derive(Debug, Clone, Copy)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub binary: &'static str,
    pub package: &'static str,
}

pub const PROVIDERS: [Provider; 1] = [Provider {
    id: "opencode",
    name: "OPENCODE",
    binary: "opencode",
    package: "opencode-ai",
}];

/// 单个 Agent 的用量快照
#[derive(Debug, Clone, Serialize)]
pub struct ProviderUsage {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub binary: String,
    pub selected: bool,
    /// 账号标识；OpenCode 用本地 auth.json 判定
    pub account: String,
    /// 套餐/供应商，取不到为 N/A
    pub plan: String,
    /// 有记录的会话数
    pub sessions: usize,
    /// 输入 + 输出 + 推理 + 缓存 token
    pub tokens: u64,
    /// 本地记录的花费（美元）
    pub cost_usd: f64,
    /// 额度；OpenCode 走自带 provider，无统一额度
    pub quota: String,
    /// 额度重置时间
    pub resets_at: String,
    /// 最近一次活动时间
    pub last_active: String,
    /// 数据来源（SQLite 路径或 JSON 目录）
    pub source: String,
    /// 未安装时给出安装入口
    pub note: String,
}

/// `usage.json` 整体
#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    pub updated_at: String,
    /// 首启向导选择的 Agent；`none` 表示未选
    pub selected: String,
    pub agents: Vec<ProviderUsage>,
}

impl UsageReport {
    pub fn find(&self, id: &str) -> Option<&ProviderUsage> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// 面板优先展示的 Agent
    pub fn focus(&self) -> Option<&ProviderUsage> {
        self.find(&self.selected)
            .filter(|agent| agent.id != "none")
            .or_else(|| self.agents.iter().find(|agent| agent.installed))
            .or_else(|| self.agents.first())
    }
}

/// 探测 OpenCode，原子写入 `usage.json`
pub fn refresh(state_dir: &Path) -> Result<UsageReport> {
    let selected = selected_agent().unwrap_or_else(|| "none".to_string());
    let home = home_dir();

    let agents = PROVIDERS
        .iter()
        .map(|provider| probe(*provider, &selected, home.as_deref()))
        .collect();

    let report = UsageReport {
        updated_at: crate::store::now(),
        selected,
        agents,
    };
    write_report(state_dir, &report)?;
    Ok(report)
}

fn write_report(state_dir: &Path, report: &UsageReport) -> Result<()> {
    let dir = state_dir.join("agents");
    fs::create_dir_all(&dir).with_context(|| format!("创建状态目录失败：{}", dir.display()))?;
    let body = serde_json::to_vec_pretty(report)?;
    let tmp = dir.join("usage.json.tmp");
    let path = dir.join("usage.json");
    fs::write(&tmp, body).with_context(|| format!("写入用量快照失败：{}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("替换用量快照失败：{}", path.display()))?;
    Ok(())
}

/// 首启向导写入的 Agent 选择
pub fn selected_agent() -> Option<String> {
    selected_agent_in(&config_dir()?)
}

fn selected_agent_in(config_home: &Path) -> Option<String> {
    let text = fs::read_to_string(config_home.join("aos").join("welcome.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get("agent")?.as_str().map(str::to_string)
}

fn probe(provider: Provider, selected: &str, home: Option<&Path>) -> ProviderUsage {
    let binary = which(provider.binary);
    let mut usage = ProviderUsage {
        id: provider.id.to_string(),
        name: provider.name.to_string(),
        installed: binary.is_some(),
        binary: binary
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        selected: selected == provider.id,
        account: "N/A".to_string(),
        plan: "N/A".to_string(),
        sessions: 0,
        tokens: 0,
        cost_usd: 0.0,
        quota: "N/A".to_string(),
        resets_at: "N/A".to_string(),
        last_active: "N/A".to_string(),
        source: String::new(),
        note: String::new(),
    };

    if let Some(home) = home {
        let scan = scan_opencode(home);
        usage.tokens = scan.tokens;
        usage.sessions = scan.sessions;
        usage.cost_usd = scan.cost_usd;
        usage.source = scan.source;
        if !scan.last_active.is_empty() {
            usage.last_active = scan.last_active;
        }
        if home.join(".local/share/opencode/auth.json").is_file() {
            usage.account = "LOCAL AUTH".to_string();
        }
    }

    if !usage.installed {
        usage.note = format!("aos-agentd --install {}", provider.id);
    }

    usage
}

#[derive(Debug, Default)]
struct Scan {
    tokens: u64,
    sessions: usize,
    cost_usd: f64,
    last_active: String,
    source: String,
}

/// 优先 SQLite，失败回退旧版 JSON 存储
fn scan_opencode(home: &Path) -> Scan {
    if let Some(db) = opencode_db(home) {
        if let Some(scan) = scan_sqlite(&db) {
            if scan.sessions > 0 || scan.tokens > 0 {
                return scan;
            }
        }
    }
    scan_json_dir(&home.join(LEGACY_DIR))
}

/// 通过 `opencode debug paths db` 获取数据库路径；否则在数据目录里找
fn opencode_db(home: &Path) -> Option<PathBuf> {
    if let Some(output) = command_text("opencode", &["debug", "paths", "db"]) {
        if let Some(line) = output.lines().map(str::trim).find(|line| !line.is_empty()) {
            let path = PathBuf::from(line);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let dir = home.join(".local/share/opencode");
    find_database(&dir, 0)
}

fn find_database(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth > 2 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_database(&path, depth + 1) {
                return Some(found);
            }
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
        if matches!(extension, "db" | "sqlite" | "sqlite3") {
            return Some(path);
        }
    }
    None
}

/// 读取 OpenCode SQLite：兼容 `session_message`（新）与 `message`（旧）
fn scan_sqlite(db: &Path) -> Option<Scan> {
    let tables = sqlite(db, ".tables")?;
    let tables: Vec<&str> = tables.split_whitespace().collect();

    let (table, session_key, filter) = if tables.contains(&"session_message") {
        ("session_message", "session_id", " WHERE type='assistant'")
    } else if tables.contains(&"message") {
        ("message", "sessionID", "")
    } else {
        return None;
    };

    let rows = sqlite(db, &format!("SELECT data FROM {table}{filter}"))?;
    let mut scan = Scan {
        source: db.display().to_string(),
        ..Scan::default()
    };
    for line in rows.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some((tokens, cost)) = record_usage(&value) {
            scan.tokens += tokens;
            scan.cost_usd += cost;
        }
    }

    if let Some(count) = sqlite(
        db,
        &format!("SELECT COUNT(DISTINCT {session_key}) FROM {table}"),
    ) {
        scan.sessions = count.trim().parse().unwrap_or(0);
    }
    scan.last_active = format_local(modified(db));
    Some(scan)
}

fn sqlite(db: &Path, sql: &str) -> Option<String> {
    let db_arg = db.to_string_lossy().to_string();
    let output = Command::new("sqlite3")
        .args(["-cmd", ".timeout 1000", &db_arg, sql])
        .output()
        .ok()?;
    if !output.status.success() {
        warn!(db = %db.display(), "sqlite3 查询失败");
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// 旧版 JSON 存储扫描
fn scan_json_dir(dir: &Path) -> Scan {
    let mut scan = Scan {
        source: if dir.is_dir() {
            dir.display().to_string()
        } else {
            String::new()
        },
        ..Scan::default()
    };
    if !dir.is_dir() {
        return scan;
    }

    let mut files = Vec::new();
    collect_files(dir, 0, &mut files);
    files.sort_by_key(|path| modified(path));
    if files.len() > MAX_FILES {
        files = files.split_off(files.len() - MAX_FILES);
    }

    for path in files {
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if size == 0 || size > MAX_FILE_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some((tokens, cost)) = file_usage(&path, &text) else {
            continue;
        };
        scan.tokens += tokens;
        scan.cost_usd += cost;
        scan.sessions += 1;
        scan.last_active = format_local(modified(&path));
    }
    scan
}

fn collect_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES * 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, depth + 1, out);
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str());
        if matches!(extension, Some("jsonl" | "json")) {
            out.push(path);
        }
    }
}

fn file_usage(path: &Path, text: &str) -> Option<(u64, f64)> {
    let mut total = (0u64, 0.0f64);
    let mut seen = false;

    if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            if let Some((tokens, cost)) = record_usage(&value) {
                return Some((tokens, cost));
            }
        }
        return None;
    }

    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some((tokens, cost)) = record_usage(&value) {
            total.0 += tokens;
            total.1 += cost;
            seen = true;
        }
    }
    seen.then_some(total)
}

/// 从一条消息里取 token 与花费；没有任何用量时返回 None
fn record_usage(value: &Value) -> Option<(u64, f64)> {
    let tokens = value.get("tokens")?;
    let number = |key: &str| tokens.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cache = tokens.get("cache");
    let cache_total = cache
        .map(|cache| {
            cache.get("read").and_then(Value::as_u64).unwrap_or(0)
                + cache.get("write").and_then(Value::as_u64).unwrap_or(0)
        })
        .unwrap_or(0);
    let total = number("input") + number("output") + number("reasoning") + cache_total;
    let cost = value.get("cost").and_then(Value::as_f64).unwrap_or(0.0);

    if total == 0 && cost <= 0.0 {
        return None;
    }
    Some((total, cost))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    home_dir().map(|home| home.join(".config"))
}

/// 在 PATH 中查找可执行文件
pub fn which(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

fn modified(path: impl AsRef<Path>) -> u64 {
    path.as_ref()
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn format_local(seconds: u64) -> String {
    if seconds == 0 {
        return "N/A".to_string();
    }
    match Local.timestamp_opt(seconds as i64, 0).single() {
        Some(time) => time.format("%Y-%m-%d %H:%M").to_string(),
        None => "N/A".to_string(),
    }
}

fn command_text(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Some(text.trim_end().to_string())
}

/// 懒安装：只在用户显式运行时联网
pub fn install(id: &str) -> Result<()> {
    let provider = PROVIDERS
        .iter()
        .find(|provider| provider.id == id)
        .with_context(|| {
            format!(
                "未知 Agent：{id}（当前只集成：{}）",
                PROVIDERS
                    .iter()
                    .map(|provider| provider.id)
                    .collect::<Vec<_>>()
                    .join(" / ")
            )
        })?;

    if let Some(path) = which(provider.binary) {
        println!("{} 已安装：{}", provider.name, path.display());
        return Ok(());
    }

    if which("npm").is_none() {
        if which("mise").is_none() {
            bail!(
                "未找到 npm / mise，离线环境无法安装 {}。\n\
                 联网后重试，或手动执行：npm install -g {}",
                provider.name,
                provider.package
            );
        }
        println!("未找到 npm，先通过 mise 安装 Node LTS …");
        run("mise", &["use", "-g", "node@lts"])?;
    }

    println!("安装 {}（{}）…", provider.name, provider.package);
    if let Err(error) = run("npm", &["install", "-g", provider.package]) {
        warn!(%error, "全局安装失败，尝试用户前缀 ~/.local");
        let prefix = home_dir()
            .context("HOME 未设置，无法定位安装前缀")?
            .join(".local");
        let prefix = prefix.display().to_string();
        run(
            "npm",
            &["install", "-g", "--prefix", &prefix, provider.package],
        )?;
    }

    match which(provider.binary) {
        Some(path) => {
            println!("安装完成：{} → {}", provider.name, path.display());
            info!(agent = provider.id, binary = %path.display(), "Agent CLI 安装完成");
            Ok(())
        }
        None => bail!(
            "安装命令已执行，但 PATH 中仍找不到 {}。请确认 ~/.local/bin 在 PATH 中",
            provider.binary
        ),
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("启动 {program} 失败"))?;
    if !status.success() {
        bail!("{program} {:?} 退出码 {:?}", args, status.code());
    }
    Ok(())
}

/// 命令行用法说明
pub fn provider_help() -> String {
    PROVIDERS
        .iter()
        .map(|provider| format!("{}（{}）", provider.id, provider.name))
        .collect::<Vec<_>>()
        .join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aos-usage-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 统计_token_与花费() {
        let line = r#"{"role":"assistant","cost":0.0042,"tokens":{"input":10,"output":20,"reasoning":5,"cache":{"read":100,"write":0}}}"#;
        let value: Value = serde_json::from_str(line).unwrap();
        assert_eq!(record_usage(&value), Some((135, 0.0042)));

        let idle: Value = serde_json::from_str(r#"{"role":"user","tokens":{}}"#).unwrap();
        assert_eq!(record_usage(&idle), None);
    }

    #[test]
    fn 旧版_json_目录扫描() {
        let dir = temp_dir("scan");
        let nested = dir.join("project");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            nested.join("session.jsonl"),
            r#"{"cost":0.01,"tokens":{"input":3,"output":4}}"#,
        )
        .unwrap();
        fs::write(dir.join("empty.jsonl"), "").unwrap();

        let scan = scan_json_dir(&dir);
        assert_eq!(scan.tokens, 7);
        assert_eq!(scan.sessions, 1);
        assert!((scan.cost_usd - 0.01).abs() < 1e-9);
        assert_ne!(scan.last_active, "N/A");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 读取首启向导的_agent_选择() {
        let dir = temp_dir("welcome");
        std::fs::create_dir_all(dir.join("aos")).unwrap();
        assert_eq!(selected_agent_in(&dir), None);

        std::fs::write(
            dir.join("aos/welcome.json"),
            r#"{"completed":true,"theme":"dark","agent":"opencode"}"#,
        )
        .unwrap();
        assert_eq!(selected_agent_in(&dir).as_deref(), Some("opencode"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 面板聚焦首选_agent() {
        let report = UsageReport {
            updated_at: "x".into(),
            selected: "opencode".into(),
            agents: vec![ProviderUsage {
                id: "opencode".into(),
                name: "OPENCODE".into(),
                installed: true,
                binary: "/usr/bin/opencode".into(),
                selected: true,
                account: "LOCAL AUTH".into(),
                plan: "N/A".into(),
                sessions: 2,
                tokens: 1234,
                cost_usd: 0.12,
                quota: "N/A".into(),
                resets_at: "N/A".into(),
                last_active: "N/A".into(),
                source: String::new(),
                note: String::new(),
            }],
        };
        assert_eq!(
            report.focus().map(|agent| agent.id.as_str()),
            Some("opencode")
        );
    }
}
