//! 状态模型：真实账本/文件读取（goald / caps / mind / skills）+ 应用状态机 + 状态文件格式。
//!
//! 数据口径以严格链 C 工具实际写出的为准：
//! * `<goal>/notify.jsonl`：`{"ts","id","message","sensor","op","threshold","action","value","channel","delivery_id"}`
//! * `<goal>/rules.jsonl` ：`{"id","sensor","op","threshold","for_s","cooldown_s","action","arg","message",
//!   "notify_channel","actor","priority","enabled"}`（`aos-goald.c` `rule_format`）
//! * `<goal>/caps/leases.jsonl`：TSV `cap\t<name>\trule\t<id>\tactor\t<actor>\tgranted\t<ts>`
//! * `<goal>/caps/grants.jsonl`：`{"seq","ts","op","cap","rule","actor","reason","refcount"}`
//! * `<goal>/caps/manifest.jsonl`：`{"name","kind","source","available","detail"}`
//! * `<state>/mind/experiences.jsonl`：每行一个 Experience JSON（按 `"kind"` 计数）
//! * `<state>/skills-drafts/<name>/SKILL.md`：frontmatter `name: / status: / success: / failure: / gate:`
//!
//! 缺文件/缺字段一律返回空或 `None`，由视图渲染 `N/A` / `:: none`，绝不 panic。

use crate::input::Key;
use crate::theme::{self, Rgb};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ===== JSON 字段解析（容忍空格；扁平 JSON 行，与 TUI json_field_* 同口径但更宽松） =====

/// 找到 `"key"` 后返回冒号之后（跳过空白）的原始值切片
fn json_raw<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = line[search_from..].find(&pat) {
        let start = search_from + rel + pat.len();
        let rest = &line[start..];
        let trimmed = rest.trim_start();
        if let Some(after_colon) = trimmed.strip_prefix(':') {
            return Some(after_colon.trim_start());
        }
        search_from = start;
    }
    None
}

pub fn json_field_str(line: &str, key: &str) -> Option<String> {
    let raw = json_raw(line, key)?;
    let mut chars = raw.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            out.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'u' => '?',
                other => other,
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

pub fn json_field_ll(line: &str, key: &str) -> Option<i64> {
    let raw = json_raw(line, key)?;
    let end = raw
        .find(|c: char| !(c.is_ascii_digit() || c == '-'))
        .unwrap_or(raw.len());
    if end == 0 {
        return None;
    }
    raw[..end].parse::<i64>().ok()
}

pub fn json_field_bool(line: &str, key: &str) -> Option<bool> {
    let raw = json_raw(line, key)?;
    if raw.starts_with("true") {
        Some(true)
    } else if raw.starts_with("false") {
        Some(false)
    } else {
        json_field_ll(line, key).map(|v| v != 0)
    }
}

// ===== 数据模型 =====

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notification {
    pub id: String,
    pub sensor: String,
    pub op: String,
    pub value: Option<i64>,
    pub threshold: Option<i64>,
    pub action: String,
    pub message: String,
    pub channel: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GoalRule {
    pub id: String,
    pub sensor: String,
    pub op: String,
    pub threshold: Option<i64>,
    pub for_s: Option<i64>,
    pub cooldown_s: Option<i64>,
    pub action: String,
    pub notify_channel: String,
    pub message: String,
    pub actor: String,
    pub priority: Option<i64>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lease {
    pub cap: String,
    pub rule: String,
    pub actor: String,
    pub granted: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrantRow {
    pub seq: i64,
    pub ts: i64,
    pub op: String,
    pub cap: String,
    pub rule: String,
    pub actor: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkillDraft {
    pub name: String,
    pub status: String,
    pub gate: String,
    pub success: Option<u32>,
    pub failure: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Data {
    pub goal_dir: String,
    pub state_dir: String,
    pub notifications: Vec<Notification>,
    pub rules: Vec<GoalRule>,
    pub leases: Vec<Lease>,
    pub grants: Vec<GrantRow>,
    pub manifest_total: usize,
    pub manifest_available: usize,
    pub experiences: usize,
    pub skills: Vec<SkillDraft>,
    /// (服务名, 状态词)；不可查询时为 "N/A"
    pub services: Vec<(String, String)>,
    pub disk_free_mb: Option<u64>,
    pub disk_total_mb: Option<u64>,
    pub hostname: String,
    pub uptime_s: Option<u64>,
}

pub const SERVICE_NAMES: [&str; 8] = [
    "aos-core",
    "aos-agent-runtime",
    "aos-inference",
    "aos-goald",
    "aos-notify-d",
    "aos-body",
    "aos-desktop@tty1",
    "dropbear",
];

fn read_opt(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

pub fn parse_notifications(text: &str) -> Vec<Notification> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let id = json_field_str(line, "id").unwrap_or_default();
        let sensor = json_field_str(line, "sensor").unwrap_or_default();
        let message = json_field_str(line, "message").unwrap_or_default();
        if id.is_empty() && sensor.is_empty() && message.is_empty() {
            continue;
        }
        out.push(Notification {
            id,
            sensor,
            op: json_field_str(line, "op").unwrap_or_default(),
            value: json_field_ll(line, "value"),
            threshold: json_field_ll(line, "threshold"),
            action: json_field_str(line, "action").unwrap_or_default(),
            message,
            channel: json_field_str(line, "channel").unwrap_or_default(),
            ts: json_field_ll(line, "ts").unwrap_or(0),
        });
    }
    out
}

pub fn parse_rules(text: &str) -> Vec<GoalRule> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let id = json_field_str(line, "id").unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        out.push(GoalRule {
            id,
            sensor: json_field_str(line, "sensor").unwrap_or_default(),
            op: json_field_str(line, "op").unwrap_or_default(),
            threshold: json_field_ll(line, "threshold"),
            for_s: json_field_ll(line, "for_s"),
            cooldown_s: json_field_ll(line, "cooldown_s"),
            action: json_field_str(line, "action").unwrap_or_default(),
            notify_channel: json_field_str(line, "notify_channel").unwrap_or_default(),
            message: json_field_str(line, "message").unwrap_or_default(),
            actor: json_field_str(line, "actor").unwrap_or_default(),
            priority: json_field_ll(line, "priority"),
            enabled: json_field_bool(line, "enabled"),
        });
    }
    out
}

/// leases.jsonl 是 TSV：`cap\t<name>\trule\t<id>\tactor\t<actor>\tgranted\t<ts>`（aos-caps.c）
pub fn parse_leases(text: &str) -> Vec<Lease> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 8 {
            continue;
        }
        if fields[0] != "cap" || fields[2] != "rule" || fields[4] != "actor" || fields[6] != "granted" {
            continue;
        }
        out.push(Lease {
            cap: fields[1].to_string(),
            rule: fields[3].to_string(),
            actor: fields[5].to_string(),
            granted: fields[7].parse::<i64>().unwrap_or(0),
        });
    }
    out
}

pub fn parse_grants(text: &str) -> Vec<GrantRow> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let cap = json_field_str(line, "cap").unwrap_or_default();
        let rule = json_field_str(line, "rule").unwrap_or_default();
        if cap.is_empty() && rule.is_empty() {
            continue;
        }
        out.push(GrantRow {
            seq: json_field_ll(line, "seq").unwrap_or(0),
            ts: json_field_ll(line, "ts").unwrap_or(0),
            op: json_field_str(line, "op").unwrap_or_default(),
            cap,
            rule,
            actor: json_field_str(line, "actor").unwrap_or_default(),
            reason: json_field_str(line, "reason").unwrap_or_default(),
        });
    }
    out
}

pub fn parse_experiences_count(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let t = line.trim();
            t.starts_with('{') && json_field_str(t, "kind").is_some()
        })
        .count()
}

/// 解析 SKILL.md frontmatter（`---` 之间的 `key: value`）；容忍缺失字段
pub fn parse_skill_md(dir_name: &str, text: &str) -> SkillDraft {
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) == Some("---") {
        for line in lines {
            let line = line.trim();
            if line == "---" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                fields.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    let name = fields
        .get("name")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| dir_name.to_string());
    SkillDraft {
        name,
        status: fields.get("status").cloned().unwrap_or_default(),
        gate: fields.get("gate").cloned().unwrap_or_default(),
        success: fields.get("success").and_then(|v| v.parse().ok()),
        failure: fields.get("failure").and_then(|v| v.parse().ok()),
    }
}

/// 读目录下所有 `SKILL.md`（按目录名排序，结果稳定）
pub fn load_skills(state_dir: &Path) -> Vec<SkillDraft> {
    let dir = state_dir.join("skills-drafts");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        if !d.is_dir() {
            continue;
        }
        let md = d.join("SKILL.md");
        if !md.is_file() {
            continue;
        }
        let name = d
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("?")
            .to_string();
        out.push(parse_skill_md(&name, &read_opt(&md)));
    }
    out
}

pub fn load_notifications(goal_dir: &Path) -> Vec<Notification> {
    parse_notifications(&read_opt(&goal_dir.join("notify.jsonl")))
}

pub fn load_rules(goal_dir: &Path) -> Vec<GoalRule> {
    parse_rules(&read_opt(&goal_dir.join("rules.jsonl")))
}

pub fn caps_dir_of(goal_dir: &Path) -> PathBuf {
    if let Ok(custom) = std::env::var("AOS_CAP_STATE_DIR") {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    goal_dir.join("caps")
}

pub fn load_leases(goal_dir: &Path) -> Vec<Lease> {
    parse_leases(&read_opt(&caps_dir_of(goal_dir).join("leases.jsonl")))
}

pub fn load_grants(goal_dir: &Path) -> Vec<GrantRow> {
    parse_grants(&read_opt(&caps_dir_of(goal_dir).join("grants.jsonl")))
}

/// 能力清单条数 (total, available)
pub fn load_manifest_counts(goal_dir: &Path) -> (usize, usize) {
    let text = read_opt(&caps_dir_of(goal_dir).join("manifest.jsonl"));
    let mut total = 0;
    let mut available = 0;
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('{') {
            continue;
        }
        if json_field_str(line, "name").is_none() {
            continue;
        }
        total += 1;
        if json_field_ll(line, "available").unwrap_or(0) != 0 {
            available += 1;
        }
    }
    (total, available)
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let s = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    std::env::var("HOSTNAME").unwrap_or_else(|_| "aos".to_string())
}

pub fn uptime_seconds() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    let first = text.split_whitespace().next()?;
    first.parse::<f64>().ok().map(|v| v as u64)
}

pub fn format_uptime(secs: Option<u64>) -> String {
    match secs {
        None => "N/A".to_string(),
        Some(s) => {
            let h = s / 3600;
            let m = (s % 3600) / 60;
            format!("up {h}h {m:02}m")
        }
    }
}

/// `/var/lib/aos` 所在文件系统余量 (free_mb, total_mb)（statvfs；失败返回 None）
pub fn disk_space_mb(path: &str) -> Option<(u64, u64)> {
    let c_path = std::ffi::CString::new(path).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if r != 0 {
        return None;
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    let free = (stat.f_bavail as u64).saturating_mul(frsize) / (1024 * 1024);
    let total = (stat.f_blocks as u64).saturating_mul(frsize) / (1024 * 1024);
    Some((free, total))
}

/// 查询 systemd 服务状态（`systemctl is-active <svc>`）；无 systemctl 时返回 "N/A"
pub fn load_services() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let have_systemd = Path::new("/run/systemd/system").is_dir();
    for svc in SERVICE_NAMES {
        let state = if have_systemd {
            match std::process::Command::new("systemctl")
                .args(["is-active", svc])
                .output()
            {
                Ok(o) => {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if s.is_empty() {
                        "inactive".to_string()
                    } else {
                        s
                    }
                }
                Err(_) => "N/A".to_string(),
            }
        } else {
            "N/A".to_string()
        };
        out.push((svc.to_string(), state));
    }
    out
}

/// 读取真实数据（不含 systemd 服务，services 单独低频刷新）
pub fn load_data(goal_dir: &Path, state_dir: &Path) -> Data {
    let (manifest_total, manifest_available) = load_manifest_counts(goal_dir);
    let experiences = parse_experiences_count(&read_opt(&state_dir.join("mind/experiences.jsonl")));
    let (disk_free_mb, disk_total_mb) = match disk_space_mb("/var/lib/aos") {
        Some((free, total)) => (Some(free), Some(total)),
        None => (None, None),
    };
    Data {
        goal_dir: goal_dir.display().to_string(),
        state_dir: state_dir.display().to_string(),
        notifications: load_notifications(goal_dir),
        rules: load_rules(goal_dir),
        leases: load_leases(goal_dir),
        grants: load_grants(goal_dir),
        manifest_total,
        manifest_available,
        experiences,
        skills: load_skills(state_dir),
        services: Vec::new(),
        disk_free_mb,
        disk_total_mb,
        hostname: hostname(),
        uptime_s: uptime_seconds(),
    }
}

/// 轻量指纹：用于判断刷新后是否需要重绘
pub fn data_fingerprint(d: &Data) -> u64 {
    let mut h: u64 = 1469598103934665603;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(1099511628211);
    };
    mix(d.notifications.len() as u64);
    if let Some(last) = d.notifications.last() {
        mix(last.ts as u64);
        mix(last.value.unwrap_or(-1) as u64);
    }
    mix(d.rules.len() as u64);
    mix(d.leases.len() as u64);
    mix(d.grants.len() as u64);
    mix(d.experiences as u64);
    mix(d.skills.len() as u64);
    mix(d.manifest_total as u64);
    mix(d.manifest_available as u64);
    mix(d.disk_free_mb.unwrap_or(0));
    mix(d.uptime_s.unwrap_or(0));
    for (_, s) in &d.services {
        for b in s.bytes() {
            mix(b as u64);
        }
    }
    h
}

// ===== 视图 / 代理状态 =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Chat,
    Alerts,
    Goals,
    Caps,
    Mind,
    System,
}

pub const VIEW_COUNT: usize = 6;

impl View {
    pub const ALL: [View; VIEW_COUNT] = [
        View::Chat,
        View::Alerts,
        View::Goals,
        View::Caps,
        View::Mind,
        View::System,
    ];

    pub fn index(self) -> usize {
        match self {
            View::Chat => 0,
            View::Alerts => 1,
            View::Goals => 2,
            View::Caps => 3,
            View::Mind => 4,
            View::System => 5,
        }
    }

    /// 状态文件里的 view 名（小写）
    pub fn name(self) -> &'static str {
        match self {
            View::Chat => "chat",
            View::Alerts => "alerts",
            View::Goals => "goals",
            View::Caps => "caps",
            View::Mind => "mind",
            View::System => "system",
        }
    }

    /// 顶栏/标题标签（英文大写 ASCII）
    pub fn label(self) -> &'static str {
        match self {
            View::Chat => "AGENT",
            View::Alerts => "ALERTS",
            View::Goals => "GOALS",
            View::Caps => "CAPS",
            View::Mind => "MIND",
            View::System => "SYSTEM",
        }
    }

    #[allow(dead_code)]
    pub fn from_name(s: &str) -> Option<View> {
        View::ALL.into_iter().find(|v| v.name() == s)
    }

    /// F1..F6 → 视图
    pub fn from_fkey(n: u8) -> Option<View> {
        match n {
            1 => Some(View::Chat),
            2 => Some(View::Alerts),
            3 => Some(View::Goals),
            4 => Some(View::Caps),
            5 => Some(View::Mind),
            6 => Some(View::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    Idle,
    Thinking,
    Ready,
    Offline,
}

impl AgentState {
    pub fn name(self) -> &'static str {
        match self {
            AgentState::Idle => "idle",
            AgentState::Thinking => "thinking",
            AgentState::Ready => "ready",
            AgentState::Offline => "offline",
        }
    }

    pub fn color(self) -> Rgb {
        theme::state_color(self.name())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelIdentity {
    pub provider: String,
    pub model: String,
    pub state: String,
}

impl ModelIdentity {
    /// `provider/model [state]`
    pub fn label(&self) -> String {
        format!("{}/{} [{}]", self.provider, self.model, self.state)
    }

    /// `provider/model`（状态文件 model 字段）
    pub fn short(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    You,
    Aos,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMsg {
    pub role: ChatRole,
    pub text: String,
    pub time: String,
}

/// 输入行提交后的动作（由 main.rs 执行 IPC / 退出）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Send(String),
    Quit,
}

/// 回执 ASCII 化：与 aos-tui `ascii_reply` 同口径（同源逻辑，显示层转写，不改数据）。
/// 已知离线回执短语按语义映射；其余非 ASCII 字符折叠为单个 `.`，连续折叠为一个。
pub fn ascii_reply(text: &str) -> String {
    const RULES: &[(&str, &str)] = &[
        ("我是「", "I am "),
        ("」（", " ("),
        (
            "），引擎未运行，请检查 aos-opencode 服务。",
            "): engine not running, check aos-opencode service.",
        ),
        (
            "（离线状态下无法推理新问题；配置与知识仍可查询。）",
            "(offline: no inference; config and knowledge still queryable.)",
        ),
        ("引擎未运行", "engine not running"),
        ("离线", "offline"),
        ("磁盘剩余低于 200MB，请清理", "disk free below 200MB - clean up"),
        ("aos-goald 真机自检：主动感知触发", "aos-goald self-check fired"),
    ];
    let mut out = text.to_string();
    for (from, to) in RULES {
        out = out.replace(from, to);
    }
    let mut folded = String::with_capacity(out.len());
    let mut last_was_dot = false;
    for ch in out.chars() {
        if ch.is_ascii() {
            if ch == '\n' || ch == '\t' {
                folded.push(ch);
                last_was_dot = false;
            } else if ch.is_ascii_control() {
                folded.push(' ');
                last_was_dot = false;
            } else {
                folded.push(ch);
                last_was_dot = false;
            }
        } else if !last_was_dot {
            folded.push('.');
            last_was_dot = true;
        }
    }
    folded
}

/// 本地时间 HH:MM:SS（用 libc::localtime_r；失败回退 UTC 纯算法）
pub fn fmt_hms(epoch: i64) -> String {
    let t = epoch as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::localtime_r(&t, &mut tm) };
    if !r.is_null() {
        return format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
    }
    fmt_hms_utc(epoch)
}

/// 纯函数 UTC 格式化（测试/回退用）
pub fn fmt_hms_utc(epoch: i64) -> String {
    let secs = epoch.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

pub fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ===== 应用状态 =====

pub struct UiState {
    pub w: usize,
    pub h: usize,
    pub view: View,
    pub msgs: u32,
    pub input: String,
    pub history: Vec<String>,
    pub history_idx: Option<usize>,
    pub agent_state: AgentState,
    pub model: Option<ModelIdentity>,
    pub chat: Vec<ChatMsg>,
    pub data: Data,
    pub help_open: bool,
    /// 各视图滚动量：列表 = 顶部偏移行数；chat = 距底部的行数
    pub scroll: [usize; VIEW_COUNT],
    pub now: i64,
    pub snap: bool,
    pub frame: crate::canvas::FrameStats,
    pub ipc_connected: bool,
    /// 最近一次本地命令/错误提示（显示在输入行上方或系统行）
    pub note: Option<String>,
}

impl UiState {
    pub fn new(w: usize, h: usize, data: Data, now: i64) -> Self {
        let mut chat = Vec::new();
        chat.push(ChatMsg {
            role: ChatRole::System,
            text: "AOS DESKTOP READY. TYPE A PROMPT, OR :help FOR COMMANDS.".to_string(),
            time: fmt_hms(now),
        });
        UiState {
            w,
            h,
            view: View::Chat,
            msgs: 0,
            input: String::new(),
            history: Vec::new(),
            history_idx: None,
            agent_state: AgentState::Offline,
            model: None,
            chat,
            data,
            help_open: false,
            scroll: [0; VIEW_COUNT],
            now,
            snap: false,
            frame: crate::canvas::FrameStats::default(),
            ipc_connected: false,
            note: None,
        }
    }

    pub fn status_line(&self) -> String {
        let model = self
            .model
            .as_ref()
            .map(|m| m.short())
            .unwrap_or_else(|| "none".to_string());
        format!(
            "DESKTOP_STATUS view={} msgs={} input_len={} model={} state={} w={} h={} nonblack_pct={} amber_px={} snap={} t={}",
            self.view.name(),
            self.msgs,
            self.input.chars().count(),
            model,
            self.agent_state.name(),
            self.w,
            self.h,
            self.frame.nonblack_pct,
            self.frame.amber_px,
            if self.snap { 1 } else { 0 },
            self.now
        )
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.help_open = false;
        self.note = None;
    }

    fn push_system(&mut self, text: &str) {
        self.chat.push(ChatMsg {
            role: ChatRole::System,
            text: ascii_reply(text),
            time: fmt_hms(self.now),
        });
    }

    pub fn on_reply(&mut self, text: &str, now: i64) {
        self.now = now;
        self.chat.push(ChatMsg {
            role: ChatRole::Aos,
            text: ascii_reply(text.trim()),
            time: fmt_hms(now),
        });
        self.msgs = self.msgs.saturating_add(1);
        self.agent_state = AgentState::Ready;
        // 新回执自动滚到底
        self.scroll[View::Chat.index()] = 0;
    }

    pub fn on_model(&mut self, provider: &str, model: &str, state: &str) {
        self.model = Some(ModelIdentity {
            provider: provider.to_string(),
            model: model.to_string(),
            state: state.to_string(),
        });
        if self.agent_state != AgentState::Thinking {
            self.agent_state = AgentState::Ready;
        }
    }

    pub fn on_status(&mut self, state: &str) {
        let lower = state.to_lowercase();
        if lower.contains("error") || lower.contains("fail") {
            if self.agent_state == AgentState::Thinking {
                self.agent_state = AgentState::Ready;
            }
        }
    }

    pub fn on_ipc_connected(&mut self) {
        self.ipc_connected = true;
        if self.agent_state == AgentState::Offline {
            self.agent_state = if self.model.is_some() || self.msgs > 0 {
                AgentState::Ready
            } else {
                AgentState::Idle
            };
        }
    }

    pub fn on_ipc_disconnected(&mut self) {
        self.ipc_connected = false;
        if self.agent_state != AgentState::Thinking {
            self.agent_state = AgentState::Offline;
        }
    }

    pub fn on_prompt_sent(&mut self) {
        self.agent_state = AgentState::Thinking;
    }

    pub fn on_prompt_failed(&mut self, reason: &str) {
        self.push_system(&format!("offline: {reason}"));
        if !self.ipc_connected {
            self.agent_state = AgentState::Offline;
        } else {
            self.agent_state = AgentState::Ready;
        }
    }

    /// 输入行回车提交：本地命令直接处理；其余文本返回 `Action::Send`
    pub fn submit_input(&mut self) -> Action {
        let text = self.input.trim().to_string();
        self.input.clear();
        self.history_idx = None;
        if text.is_empty() {
            return Action::None;
        }
        if self.history.last().map(String::as_str) != Some(text.as_str()) {
            self.history.push(text.clone());
            if self.history.len() > 64 {
                self.history.remove(0);
            }
        }
        if let Some(cmd) = text.strip_prefix(':') {
            let name = cmd.split_whitespace().next().unwrap_or("").to_lowercase();
            match name.as_str() {
                "help" | "h" | "?" => {
                    self.help_open = true;
                }
                "alerts" | "notify" => self.set_view(View::Alerts),
                "goals" => self.set_view(View::Goals),
                "caps" => self.set_view(View::Caps),
                "mind" => self.set_view(View::Mind),
                "system" | "sys" => self.set_view(View::System),
                "chat" => self.set_view(View::Chat),
                "quit" | "q" => return Action::Quit,
                _ => {
                    let msg = format!("UNKNOWN COMMAND :{name} - TRY :help");
                    self.push_system(&msg);
                }
            }
            return Action::None;
        }
        // 普通文本 → 聊天记录 + 经 IPC 发 AgentPrompt
        self.chat.push(ChatMsg {
            role: ChatRole::You,
            text: ascii_reply(&text),
            time: fmt_hms(self.now),
        });
        self.scroll[View::Chat.index()] = 0;
        Action::Send(text)
    }

    /// 处理一个按键；返回需要 main.rs 执行的动作
    pub fn handle_key(&mut self, key: Key) -> Action {
        let page: usize = 8;
        match key {
            Key::Char(ch) => {
                if self.input.chars().count() < 240 {
                    self.input.push(ch);
                }
                Action::None
            }
            Key::Backspace => {
                self.input.pop();
                Action::None
            }
            Key::Enter => {
                if self.help_open {
                    self.help_open = false;
                    return Action::None;
                }
                self.submit_input()
            }
            Key::Esc => {
                if self.help_open {
                    self.help_open = false;
                } else {
                    self.input.clear();
                }
                Action::None
            }
            Key::F(n) => {
                if let Some(view) = View::from_fkey(n) {
                    self.set_view(view);
                } else if n == 10 {
                    return Action::Quit;
                }
                Action::None
            }
            Key::CtrlC => Action::Quit,
            Key::PgUp => {
                let v = self.view.index();
                if self.view == View::Chat {
                    self.scroll[v] = self.scroll[v].saturating_add(page);
                } else {
                    self.scroll[v] = self.scroll[v].saturating_sub(page);
                }
                Action::None
            }
            Key::PgDn => {
                let v = self.view.index();
                if self.view == View::Chat {
                    self.scroll[v] = self.scroll[v].saturating_sub(page);
                } else {
                    self.scroll[v] = self.scroll[v].saturating_add(page);
                }
                Action::None
            }
            Key::Up => {
                if !self.history.is_empty() {
                    let idx = match self.history_idx {
                        None => self.history.len() - 1,
                        Some(i) => i.saturating_sub(1),
                    };
                    self.history_idx = Some(idx);
                    self.input = self.history[idx].clone();
                }
                Action::None
            }
            Key::Down => {
                match self.history_idx {
                    Some(i) if i + 1 < self.history.len() => {
                        let idx = i + 1;
                        self.history_idx = Some(idx);
                        self.input = self.history[idx].clone();
                    }
                    Some(_) => {
                        self.history_idx = None;
                        self.input.clear();
                    }
                    None => {}
                }
                Action::None
            }
            Key::Tab | Key::Left | Key::Right | Key::Home | Key::End => Action::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Key;

    #[test]
    fn json_fields_tolerate_spaces_and_missing() {
        let line = r#"{"id":"goal-x","threshold": 100,"enabled":false,"message":"a \"q\" b","value":-3}"#;
        assert_eq!(json_field_str(line, "id").as_deref(), Some("goal-x"));
        assert_eq!(json_field_ll(line, "threshold"), Some(100));
        assert_eq!(json_field_bool(line, "enabled"), Some(false));
        assert_eq!(json_field_str(line, "message").as_deref(), Some("a \"q\" b"));
        assert_eq!(json_field_ll(line, "value"), Some(-3));
        assert_eq!(json_field_str(line, "nope"), None);
        assert_eq!(json_field_ll(line, "nope"), None);
        // 字段名包含关系不串扰（"id" 不应匹配 "delivery_id" 的错位）
        let n = r#"{"ts":1,"id":"a","delivery_id":"dlv-9"}"#;
        assert_eq!(json_field_str(n, "id").as_deref(), Some("a"));
        assert_eq!(json_field_str(n, "delivery_id").as_deref(), Some("dlv-9"));
    }

    #[test]
    fn notify_jsonl_parse_real_goald_format() {
        let text = "{\"ts\":1700000001,\"id\":\"goal-body-temp-gt-35\",\"message\":\"hot\",\"sensor\":\"body_temp_c\",\"op\":\">\",\"threshold\":35,\"action\":\"notify\",\"value\":36,\"channel\":\"phone-lan\",\"delivery_id\":\"dlv-0001\"}\n\n{\"ts\":1700000002,\"id\":\"goal-x\",\"sensor\":\"disk_free_mb\",\"op\":\"<\",\"threshold\":200,\"action\":\"notify\",\"value\":180}\n";
        let n = parse_notifications(text);
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].id, "goal-body-temp-gt-35");
        assert_eq!(n[0].sensor, "body_temp_c");
        assert_eq!(n[0].op, ">");
        assert_eq!(n[0].value, Some(36));
        assert_eq!(n[0].threshold, Some(35));
        assert_eq!(n[0].action, "notify");
        assert_eq!(n[0].channel, "phone-lan");
        assert_eq!(n[0].ts, 1700000001);
        // 缺 message/channel 的行也容忍
        assert_eq!(n[1].message, "");
        assert_eq!(n[1].channel, "");
        assert_eq!(n[1].value, Some(180));
    }

    #[test]
    fn rules_jsonl_parse_real_goald_format() {
        let line = "{\"id\":\"goal-mem-avail-lt-100\",\"sensor\":\"mem_avail_mb\",\"op\":\"<\",\"threshold\":100,\"for_s\":0,\"cooldown_s\":1800,\"action\":\"notify\",\"arg\":\"\",\"message\":\"mem low\",\"notify_channel\":\"phone-lan\",\"actor\":\"agent\",\"priority\":5,\"enabled\":true}";
        let r = parse_rules(line);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "goal-mem-avail-lt-100");
        assert_eq!(r[0].sensor, "mem_avail_mb");
        assert_eq!(r[0].op, "<");
        assert_eq!(r[0].threshold, Some(100));
        assert_eq!(r[0].cooldown_s, Some(1800));
        assert_eq!(r[0].notify_channel, "phone-lan");
        assert_eq!(r[0].actor, "agent");
        assert_eq!(r[0].priority, Some(5));
        assert_eq!(r[0].enabled, Some(true));
        // 非 JSON/缺 id 行被跳过
        assert!(parse_rules("garbage\n{\"sensor\":\"x\"}").is_empty());
    }

    #[test]
    fn leases_tsv_and_grants_jsonl_parse_real_caps_format() {
        let leases = "cap\tdisk_free_mb\trule\tgoal-disk-free-lt-200\tactor\tagent\tgranted\t1700000100\ncap\tbody_temp_c\trule\tgoal-body-temp-gt-35\tactor\troot\tgranted\t1700000200\nbadline\n";
        let l = parse_leases(leases);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].cap, "disk_free_mb");
        assert_eq!(l[0].rule, "goal-disk-free-lt-200");
        assert_eq!(l[0].actor, "agent");
        assert_eq!(l[0].granted, 1700000100);
        assert_eq!(l[1].cap, "body_temp_c");

        let grants = "{\"seq\":1,\"ts\":1700000100,\"op\":\"grant\",\"cap\":\"disk_free_mb\",\"rule\":\"goal-x\",\"actor\":\"agent\",\"reason\":\"nl-cap-grant\",\"refcount\":1}\n{\"seq\":2,\"ts\":1700000101,\"op\":\"release\",\"cap\":\"disk_free_mb\",\"rule\":\"goal-x\",\"actor\":\"system\",\"reason\":\"caps:release\",\"refcount\":0}\n";
        let g = parse_grants(grants);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].seq, 1);
        assert_eq!(g[0].op, "grant");
        assert_eq!(g[0].reason, "nl-cap-grant");
        assert_eq!(g[1].op, "release");
        assert_eq!(g[1].actor, "system");
        assert_eq!(g[1].reason, "caps:release");
    }

    #[test]
    fn skill_md_frontmatter_parse() {
        let body = "---\nname: aos-fix-goal-exec-qemu-fix\ndescription: 修复目标规则 qemu-fix 的 exec 动作失败\norigin: distilled\nrisk: low\nstatus: retired\nsuccess: 3\nfailure: 2\ngate: hold:attribution\n---\n# 步骤\n";
        let s = parse_skill_md("dir-name", body);
        assert_eq!(s.name, "aos-fix-goal-exec-qemu-fix");
        assert_eq!(s.status, "retired");
        assert_eq!(s.success, Some(3));
        assert_eq!(s.failure, Some(2));
        assert_eq!(s.gate, "hold:attribution");
        // 缺 gate/status 时不 panic
        let s2 = parse_skill_md("fallback-name", "no frontmatter");
        assert_eq!(s2.name, "fallback-name");
        assert_eq!(s2.status, "");
        assert_eq!(s2.success, None);
    }

    #[test]
    fn experiences_count_counts_kind_lines() {
        let text = "{\"id\":\"a\",\"kind\":\"pitfall\",\"subject\":\"x\"}\n\nnot-json\n{\"id\":\"b\",\"kind\":\"success\"}\n";
        assert_eq!(parse_experiences_count(text), 2);
    }

    #[test]
    fn ascii_reply_folds_cjk_and_keeps_ascii_lines() {
        let out = ascii_reply("能力与授权状态：\nCAP_STATUS caps_dir=/var/lib/aos/goal/caps leases=0");
        assert!(out.contains("CAP_STATUS caps_dir=/var/lib/aos/goal/caps leases=0"));
        assert!(!out.chars().any(|c| !c.is_ascii()), "不应残留非 ASCII: {out}");
        let folded = ascii_reply("已授权长期目标「f-rule」使用能力 disk_free_mb。");
        assert!(folded.contains("f-rule"));
        assert!(folded.contains("disk_free_mb"));
        assert!(folded.starts_with('.'));
    }

    #[test]
    fn status_line_matches_contract_format() {
        let mut data = Data::default();
        data.goal_dir = "/var/lib/aos/goal".into();
        let mut ui = UiState::new(1024, 768, data, 1700000000);
        ui.frame.nonblack_pct = 42;
        ui.frame.amber_px = 1234;
        ui.agent_state = AgentState::Ready;
        ui.model = Some(ModelIdentity {
            provider: "aos-local".into(),
            model: "Bonsai".into(),
            state: "ready".into(),
        });
        ui.msgs = 3;
        ui.input = "hello".into();
        ui.snap = true;
        let line = ui.status_line();
        assert_eq!(
            line,
            "DESKTOP_STATUS view=chat msgs=3 input_len=5 model=aos-local/Bonsai state=ready w=1024 h=768 nonblack_pct=42 amber_px=1234 snap=1 t=1700000000"
        );
        let mut offline = UiState::new(2560, 1600, Data::default(), 1700000001);
        offline.agent_state = AgentState::Offline;
        assert!(offline.status_line().contains("model=none state=offline"));
        assert!(offline.status_line().contains("snap=0"));
        assert!(offline.status_line().contains("w=2560 h=1600"));
    }

    #[test]
    fn function_keys_switch_views_and_f10_quits() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert_eq!(ui.view, View::Chat);
        for (n, expected) in [
            (2, View::Alerts),
            (3, View::Goals),
            (4, View::Caps),
            (5, View::Mind),
            (6, View::System),
            (1, View::Chat),
        ] {
            assert_eq!(ui.handle_key(Key::F(n)), Action::None);
            assert_eq!(ui.view, expected);
        }
        assert_eq!(ui.handle_key(Key::F(10)), Action::Quit);
    }

    #[test]
    fn typing_local_command_caps_switches_view_without_ipc() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        for ch in ":caps".chars() {
            assert_eq!(ui.handle_key(Key::Char(ch)), Action::None);
        }
        assert_eq!(ui.input, ":caps");
        assert_eq!(ui.handle_key(Key::Enter), Action::None);
        assert_eq!(ui.view, View::Caps);
        assert_eq!(ui.input, "");
        // :notify / :alerts 别名
        for ch in ":notify".chars() {
            ui.handle_key(Key::Char(ch));
        }
        assert_eq!(ui.handle_key(Key::Enter), Action::None);
        assert_eq!(ui.view, View::Alerts);
        // :quit 返回 Quit
        for ch in ":quit".chars() {
            ui.handle_key(Key::Char(ch));
        }
        assert_eq!(ui.handle_key(Key::Enter), Action::Quit);
    }

    #[test]
    fn free_text_submits_send_action_and_reply_updates_msgs() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.on_ipc_connected();
        assert_eq!(ui.agent_state, AgentState::Idle);
        for ch in "hello".chars() {
            ui.handle_key(Key::Char(ch));
        }
        assert_eq!(ui.handle_key(Key::Enter), Action::Send("hello".into()));
        ui.on_prompt_sent();
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_reply(":: hi from atlas", 1700000002);
        assert_eq!(ui.msgs, 1);
        assert_eq!(ui.agent_state, AgentState::Ready);
        assert_eq!(ui.chat.last().unwrap().role, ChatRole::Aos);
        assert!(ui.chat.last().unwrap().text.contains("hi from atlas"));
    }

    #[test]
    fn esc_clears_input_and_closes_help_first() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        for ch in "abc".chars() {
            ui.handle_key(Key::Char(ch));
        }
        ui.help_open = true;
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert!(!ui.help_open);
        assert_eq!(ui.input, "abc", "关闭浮层时不清输入");
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert_eq!(ui.input, "");
    }

    #[test]
    fn history_up_down_navigation() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        for cmd in [":caps", "hello"] {
            for ch in cmd.chars() {
                ui.handle_key(Key::Char(ch));
            }
            let _ = ui.handle_key(Key::Enter);
        }
        assert_eq!(ui.handle_key(Key::Up), Action::None);
        assert_eq!(ui.input, "hello");
        assert_eq!(ui.handle_key(Key::Up), Action::None);
        assert_eq!(ui.input, ":caps");
        assert_eq!(ui.handle_key(Key::Down), Action::None);
        assert_eq!(ui.input, "hello");
        assert_eq!(ui.handle_key(Key::Down), Action::None);
        assert_eq!(ui.input, "");
    }

    #[test]
    fn model_event_sets_ready_and_status_errors_release_thinking() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.on_ipc_connected();
        ui.on_model("aos-local", "Bonsai-2-27B", "ready");
        assert_eq!(ui.agent_state, AgentState::Ready);
        assert_eq!(ui.model.as_ref().unwrap().label(), "aos-local/Bonsai-2-27B [ready]");
        ui.on_prompt_sent();
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_status("BUSY");
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_status("error");
        assert_eq!(ui.agent_state, AgentState::Ready);
        ui.on_ipc_disconnected();
        assert_eq!(ui.agent_state, AgentState::Offline);
    }

    #[test]
    fn fmt_hms_utc_format() {
        assert_eq!(fmt_hms_utc(0), "00:00:00");
        assert_eq!(fmt_hms_utc(3661), "01:01:01");
        assert_eq!(fmt_hms_utc(86399), "23:59:59");
        assert_eq!(fmt_hms(1700000000).len(), 8);
    }

    #[test]
    fn missing_state_dirs_yield_empty_data_without_panic() {
        let d = load_data(
            Path::new("/nonexistent-aos-goal-dir-xyz"),
            Path::new("/nonexistent-aos-state-dir-xyz"),
        );
        assert!(d.notifications.is_empty());
        assert!(d.rules.is_empty());
        assert!(d.leases.is_empty());
        assert!(d.grants.is_empty());
        assert_eq!(d.experiences, 0);
        assert!(d.skills.is_empty());
        assert_eq!(d.manifest_total, 0);
    }
}
