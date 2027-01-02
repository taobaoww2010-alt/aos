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
//! * `<state>/will.jsonl`：长期目标/记忆流水（只数非空行 → `ledger_rows`）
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

/// 能力清单条目（`caps/manifest.jsonl` 一行）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManifestCap {
    pub name: String,
    pub available: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Data {
    #[allow(dead_code)]
    pub goal_dir: String,
    #[allow(dead_code)]
    pub state_dir: String,
    pub notifications: Vec<Notification>,
    pub rules: Vec<GoalRule>,
    pub leases: Vec<Lease>,
    pub grants: Vec<GrantRow>,
    pub manifest_total: usize,
    pub manifest_available: usize,
    /// 能力清单明细（`caps/manifest.jsonl`，按文件顺序）
    pub manifest: Vec<ManifestCap>,
    pub experiences: usize,
    pub skills: Vec<SkillDraft>,
    /// `skills` 中 `status == "active"` 的条数（approved 口径：aos-distill 审批通过并转为 active 的技能）
    pub skills_approved: usize,
    /// `<state>/will.jsonl` 非空行数（长期目标/记忆流水）
    pub ledger_rows: usize,
    /// G5 多步计划摘要（`<state>/plan/*.plan`；由 `aos_ipc::mind` 解析，缺目录为空）
    pub plans: Vec<aos_ipc::mind::PlanSummary>,
}

impl Data {
    /// 知识总量 = experiences + skills 总数（KNOWLEDGE 大数字）
    pub fn knowledge_total(&self) -> usize {
        self.experiences + self.skills.len()
    }
}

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

/// 解析 `caps/manifest.jsonl`：每行 `{"name","kind","source","available","detail"}`；
/// `available` 兼容 0/1 与 true/false。缺 name 的行跳过。
pub fn parse_manifest(text: &str) -> Vec<ManifestCap> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('{') {
            continue;
        }
        let Some(name) = json_field_str(line, "name") else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let available = json_field_bool(line, "available").unwrap_or(false);
        out.push(ManifestCap { name, available });
    }
    out
}

pub fn load_manifest(goal_dir: &Path) -> Vec<ManifestCap> {
    parse_manifest(&read_opt(&caps_dir_of(goal_dir).join("manifest.jsonl")))
}

/// 能力清单条数 (total, available)，由 [`parse_manifest`] 统计
#[allow(dead_code)]
pub fn load_manifest_counts(goal_dir: &Path) -> (usize, usize) {
    let manifest = load_manifest(goal_dir);
    (manifest.len(), manifest.iter().filter(|m| m.available).count())
}

/// `<state>/will.jsonl` 非空行数（长期目标/记忆流水；文件缺失返回 0）
pub fn load_ledger_rows(state_dir: &Path) -> usize {
    read_opt(&state_dir.join("will.jsonl"))
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
}

/// 读取真实数据（不含 systemd 服务，services 单独低频刷新）
pub fn load_data(goal_dir: &Path, state_dir: &Path) -> Data {
    let manifest = load_manifest(goal_dir);
    let manifest_total = manifest.len();
    let manifest_available = manifest.iter().filter(|m| m.available).count();
    let experiences = parse_experiences_count(&read_opt(&state_dir.join("mind/experiences.jsonl")));
    let skills = load_skills(state_dir);
    let skills_approved = skills.iter().filter(|s| s.status == "active").count();
    Data {
        goal_dir: goal_dir.display().to_string(),
        state_dir: state_dir.display().to_string(),
        notifications: load_notifications(goal_dir),
        rules: load_rules(goal_dir),
        leases: load_leases(goal_dir),
        grants: load_grants(goal_dir),
        manifest_total,
        manifest_available,
        manifest,
        experiences,
        skills,
        skills_approved,
        ledger_rows: load_ledger_rows(state_dir),
        plans: aos_ipc::mind::load_plan_summaries(state_dir),
    }
}

/// 轻量指纹：用于判断刷新后是否需要重绘
pub fn data_fingerprint(d: &Data) -> u64 {
    let mut h: u64 = 1469598103934665603;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(1099511628211);
    };
    for b in d.manifest.iter().flat_map(|m| m.name.bytes()) {
        mix(b as u64);
    }
    mix(d.notifications.len() as u64);
    if let Some(last) = d.notifications.last() {
        mix(last.ts as u64);
        mix(last.value.unwrap_or(-1) as u64);
        for b in last.id.bytes() {
            mix(b as u64);
        }
    }
    mix(d.rules.len() as u64);
    mix(d.leases.len() as u64);
    if let Some(last) = d.leases.last() {
        mix(last.granted as u64);
        for b in last.cap.bytes() {
            mix(b as u64);
        }
    }
    mix(d.grants.len() as u64);
    mix(d.experiences as u64);
    mix(d.skills.len() as u64);
    mix(d.skills_approved as u64);
    for s in &d.skills {
        for b in s.name.bytes().chain(s.status.bytes()) {
            mix(b as u64);
        }
    }
    for m in &d.manifest {
        mix(m.available as u64);
    }
    mix(d.manifest_total as u64);
    mix(d.manifest_available as u64);
    mix(d.ledger_rows as u64);
    // G5 计划推进（状态/步数变化）必须触发重绘
    mix(d.plans.len() as u64);
    for p in &d.plans {
        for b in p.id.bytes().chain(p.status.bytes()) {
            mix(b as u64);
        }
        mix(p.steps_ok as u64);
        mix(p.steps_fail as u64);
        mix(p.steps_total as u64);
    }
    h
}

// ===== 视图 / 代理状态 =====

/// 三个面向用户的视图：结果（Result）、知识能力（Knowledge）与阅读（Reader，包 H1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Result,
    Knowledge,
    Reader,
}

pub const VIEW_COUNT: usize = 3;

impl View {
    #[allow(dead_code)]
    pub const ALL: [View; VIEW_COUNT] = [View::Result, View::Knowledge, View::Reader];

    pub fn index(self) -> usize {
        match self {
            View::Result => 0,
            View::Knowledge => 1,
            View::Reader => 2,
        }
    }

    /// 状态文件里的 view 名（小写，固定供门禁解析）
    pub fn name(self) -> &'static str {
        match self {
            View::Result => "result",
            View::Knowledge => "knowledge",
            View::Reader => "reader",
        }
    }

    /// 界面标签（英文大写 ASCII）
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            View::Result => "RESULT",
            View::Knowledge => "KNOWLEDGE",
            View::Reader => "READER",
        }
    }

    /// 兼容旧名：result/chat/home → Result；knowledge/caps/mind → Knowledge；reader/read → Reader
    #[allow(dead_code)]
    pub fn from_name(s: &str) -> Option<View> {
        match s {
            "result" | "chat" | "home" => Some(View::Result),
            "knowledge" | "caps" | "mind" => Some(View::Knowledge),
            "reader" | "read" => Some(View::Reader),
            _ => None,
        }
    }

    /// F1 → Result，F2 → Knowledge，F3 → Reader
    pub fn from_fkey(n: u8) -> Option<View> {
        match n {
            1 => Some(View::Result),
            2 => Some(View::Knowledge),
            3 => Some(View::Reader),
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

    #[allow(dead_code)]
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
    #[allow(dead_code)]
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

/// 输入行提交后的动作（由 main.rs 执行 IPC / 子进程 / 退出）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Send(String),
    Quit,
    /// `:read <url>` → main.rs 异步执行 `aos-net read`
    Read(String),
    /// `:grant <rule> <cap>` / `:grant web.read` → main.rs 异步执行 `aos-caps grant`
    Grant { rule: String, cap: String },
    /// `:release <rule>` → main.rs 异步执行 `aos-caps release`
    Release(String),
    /// `:ask <query>`（包 H15）→ main.rs 异步执行 `aos-net read --query`（NL → 搜索 URL → 取数）
    Ask(String),
    /// `:follow <n>`（包 H15）→ main.rs 用最近一次 read 的 links 表第 n 条（1-based）调 `aos-net read --url`
    Follow(usize),
}

/// 显示层文本清洗（包 H1 起放开 UTF-8）：保留全部可打印字符（含中文），
/// 换行/回车/制表折成空格，其余控制字符（NUL/ESC/DEL/C1…）剔除。只做显示层处理，不改数据。
pub fn display_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            out.push(' ');
        } else if ch.is_control() || ch == '\u{FEFF}' {
            // 控制字符 / BOM 剔除
        } else {
            out.push(ch);
        }
    }
    out
}

/// 兼容旧名：桌面端已内嵌 CJK 字模，不再把中文折叠为 `.`，直接转 `display_text`
pub fn ascii_reply(text: &str) -> String {
    display_text(text)
}

fn field_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// 从 `aos-net` 失败行里取 `detail=verify=<N>` 的 N（N 为 OpenSSL `X509_V_ERR_*`：
/// 20 不可信/缺 CA、10 过期、62 DNS 主机名不符、64 IP 字面量不符）
fn verify_code(line: &str) -> Option<u32> {
    let d = field_value(line, "detail")?;
    d.strip_prefix("verify=")?.parse::<u32>().ok()
}

/// `aos-net` 取数失败 → 桌面 note 文案（失败 stderr 首行 + 退出码）；`prefix` 为命令前缀
/// （`:read` → `READ`、`:ask` → `ASK`、`:follow` → `FOLLOW`）
///
///   * rc=3 / `NET_DENY reason=no-lease` → `<P> DENIED - NO LEASE - TYPE :grant web.read`
///   * `NET_ERR reason=tls-verify-failed detail=verify=<N>`（包 H2；无 `--insecure`，fail-closed）：
///       - 20（证书不可信/缺 CA）  → `<P> FAILED - TLS CERT UNTRUSTED`
///       - 10（证书过期）          → `<P> FAILED - TLS CERT EXPIRED`
///       - 62 / 64（主机名不符：62 = DNS 名、64 = IP 字面量）→ `<P> FAILED - TLS HOSTNAME MISMATCH`
///       - 其它 / 无 detail        → `<P> FAILED - TLS VERIFY FAILED`
///   * `NET_ERR reason=tls-handshake-failed` → `<P> FAILED - TLS HANDSHAKE FAILED`
///   * `NET_ERR reason=tls-downgrade`        → `<P> FAILED - TLS DOWNGRADE BLOCKED`
///   * `NET_ERR reason=no-search-endpoint`   → `<P> FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)`
///   * `NET_ERR reason=tls-unsupported`      → `<P> FAILED - TLS UNSUPPORTED (HTTP ONLY)`（旧 slug 保留）
///   * 其它 `NET_ERR reason=<slug>`          → `<P> FAILED - <slug>`
///   * 无 reason（崩溃/找不到二进制）         → `<P> FAILED - exit-<n>` / `<P> FAILED - aos-net-missing`
pub fn failure_note_for(prefix: &str, exit: Option<i32>, stderr_first_line: &str) -> String {
    let line = stderr_first_line.trim();
    let reason = field_value(line, "reason");
    if exit == Some(3) || reason == Some("no-lease") || line.starts_with("NET_DENY") {
        return format!("{prefix} DENIED - NO LEASE - TYPE :grant web.read");
    }
    match reason {
        Some("tls-verify-failed") => match verify_code(line) {
            Some(20) => format!("{prefix} FAILED - TLS CERT UNTRUSTED"),
            Some(10) => format!("{prefix} FAILED - TLS CERT EXPIRED"),
            Some(62) | Some(64) => format!("{prefix} FAILED - TLS HOSTNAME MISMATCH"),
            _ => format!("{prefix} FAILED - TLS VERIFY FAILED"),
        },
        Some("tls-handshake-failed") => format!("{prefix} FAILED - TLS HANDSHAKE FAILED"),
        Some("tls-downgrade") => format!("{prefix} FAILED - TLS DOWNGRADE BLOCKED"),
        Some("no-search-endpoint") => format!(
            "{prefix} FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)"
        ),
        Some("tls-unsupported") => format!("{prefix} FAILED - TLS UNSUPPORTED (HTTP ONLY)"),
        Some(r) if !r.is_empty() => format!("{prefix} FAILED - {r}"),
        _ => match exit {
            Some(code) => format!("{prefix} FAILED - exit-{code}"),
            None => format!("{prefix} FAILED - aos-net-missing"),
        },
    }
}

/// 兼容旧名（`:read` 前缀）
pub fn read_failure_note(exit: Option<i32>, stderr_first_line: &str) -> String {
    failure_note_for("READ", exit, stderr_first_line)
}

/// `aos-caps grant/release` 输出 → 桌面 note 摘要（取 stdout 首条非空行；否则 stderr 首行；否则退出码）
pub fn caps_note(stdout: &str, stderr: &str, exit: Option<i32>) -> String {
    let first_line = |s: &str| -> Option<String> {
        s.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.chars().take(160).collect::<String>())
    };
    if let Some(l) = first_line(stdout) {
        return l;
    }
    if let Some(l) = first_line(stderr) {
        return l;
    }
    match exit {
        Some(code) => format!("CAPS FAILED - EXIT {code}"),
        None => "CAPS FAILED - AOS-CAPS UNAVAILABLE".to_string(),
    }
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

/// 结果流里的通知去重键：优先 `(ts,id)`，无 id 时用 `(ts,message)`
fn notify_key(n: &Notification) -> String {
    if !n.id.is_empty() {
        format!("{}|{}", n.ts, n.id)
    } else {
        format!("{}|{}", n.ts, n.message)
    }
}

/// 主动通知 → 一条 Aos 结果文本（前缀 `NOTIFY: `）
pub fn notify_result_text(n: &Notification) -> String {
    let id = if n.id.is_empty() { "N/A" } else { n.id.as_str() };
    let mut out = format!("NOTIFY: {}", if n.message.is_empty() { id } else { n.message.as_str() });
    if !n.sensor.is_empty() {
        let val = n.value.map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
        let thr = n.threshold.map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
        let op = if n.op.is_empty() { "?" } else { n.op.as_str() };
        out.push_str(&format!(" [{sensor}={val} {op} {thr}]", sensor = n.sensor));
    }
    out
}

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
    /// 对话记录（You / Aos / System）；System 不进结果流，只作 note 短提示
    pub chat: Vec<ChatMsg>,
    pub data: Data,
    pub help_open: bool,
    /// 居中面板（Result / Knowledge）是否展开：G4 起默认收起（`false`），平时只显示世界地图 +
    /// 粒子环 + 知识粒子流；`Tab` 切换，`set_view`（F1/F2/`:result`/`:knowledge`…）、提交提问、
    /// 收到回复时自动展开，`Esc` 收起（优先关 help）；系统通知不强制弹出
    pub panel_open: bool,
    /// 各视图滚动量：Result = 结果流距底部的行数；Knowledge = 列表顶部偏移行数
    pub scroll: [usize; VIEW_COUNT],
    pub now: i64,
    pub snap: bool,
    pub frame: crate::canvas::FrameStats,
    pub ipc_connected: bool,
    /// 最近一次本地命令/错误提示（显示在输入行上方，下次输入或切换视图后消失）
    pub note: Option<String>,
    /// 莫比斯环当前自转角（弧度，连续值；视图直接用 `rot_yaw` 绘制，避免 1° 量化造成的跳帧）
    pub rot_yaw: f32,
    /// 动画时间（秒）：知识粒子流的发射相位/飞行/到达微光与地图点阵呼吸都由它驱动；
    /// `run_desktop` 每帧写 elapsed，`--dump --t SEC` 可指定（默认 0.0，保证可复现）
    pub anim_t: f64,
    /// notify.jsonl 已消费到的游标（前 `notify_cursor` 条计入基线，不重放）
    pub notify_cursor: usize,
    /// 已展示过的通知去重键
    pub notify_seen: std::collections::BTreeSet<String>,
    /// READER 文档（`aos-net read` 成功输出 → 标题/正文/分页；包 H1）
    pub reader: crate::reader::ReaderDoc,
    /// 最近一帧 `canvas.cjk_glyphs`（本帧栅格化的 CJK 字形数；状态行 `reader_cjk` 取自它）
    pub reader_cjk: u32,
    /// 最近一次 `:read <url>` / `:ask <query>` 的 URL 或查询（供调试/重试）
    pub reader_url: String,
    /// 最近一次成功 read 的链接数（包 H15；`reader_loaded` 由 main 传入，默认 0）
    pub reader_links: usize,
}

impl UiState {
    pub fn new(w: usize, h: usize, data: Data, now: i64) -> Self {
        let mut notify_seen = std::collections::BTreeSet::new();
        for n in &data.notifications {
            notify_seen.insert(notify_key(n));
        }
        let notify_cursor = data.notifications.len();
        UiState {
            w,
            h,
            view: View::Result,
            msgs: 0,
            input: String::new(),
            history: Vec::new(),
            history_idx: None,
            agent_state: AgentState::Offline,
            model: None,
            chat: Vec::new(),
            data,
            help_open: false,
            panel_open: false,
            scroll: [0; VIEW_COUNT],
            now,
            snap: false,
            frame: crate::canvas::FrameStats::default(),
            ipc_connected: false,
            note: None,
            rot_yaw: 0.0,
            anim_t: 0.0,
            notify_cursor,
            notify_seen,
            reader: crate::reader::ReaderDoc::empty(),
            reader_cjk: 0,
            reader_url: String::new(),
            reader_links: 0,
        }
    }

    /// 状态文件里的自转角整数度（0..360，四舍五入；`--dump` 默认 0，主循环按时间连续推进）
    pub fn rot_deg(&self) -> i32 {
        let d = self.rot_yaw.to_degrees().round() as i64;
        ((d % 360 + 360) % 360) as i32
    }

    /// 状态文件单行格式（字段名固定，供门禁解析）
    pub fn status_line(&self) -> String {
        let model = self
            .model
            .as_ref()
            .map(|m| m.short())
            .unwrap_or_else(|| "none".to_string());
        // 包 H1：既有 20 个 key=value 键序不变，末尾追加 READER 四字段；
        // 包 H15：再在末尾追加 reader_links / reader_missing（旧 25 键顺序不动，共 27 键）
        let reader_cjk = if self.view == View::Reader { self.reader_cjk } else { 0 };
        let reader_links = if self.view == View::Reader { self.reader_links } else { 0 };
        let reader_missing = if self.view == View::Reader { self.reader.missing } else { 0 };
        format!(
            "DESKTOP_STATUS view={} msgs={} input_len={} model={} state={} w={} h={} nonblack_pct={} amber_px={} snap={} know_exp={} know_skills={} know_skills_ok={} caps_total={} caps_avail={} caps_leases={} goals={} ledger={} rot_deg={} t={} reader_page={} reader_pages={} reader_chars={} reader_cjk={} reader_links={} reader_missing={}",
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
            self.data.experiences,
            self.data.skills.len(),
            self.data.skills_approved,
            self.data.manifest_total,
            self.data.manifest_available,
            self.data.leases.len(),
            self.data.rules.len(),
            self.data.ledger_rows,
            self.rot_deg(),
            self.now,
            self.reader.page,
            self.reader.pages,
            self.reader.chars,
            reader_cjk,
            reader_links,
            reader_missing
        )
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.help_open = false;
        self.note = None;
        // 显式切换视图（F1/F2 或 :result/:chat/:home/:knowledge/:caps/:mind）总是展开居中面板
        self.panel_open = true;
    }

    /// 系统提示：不进结果流，只在输入行上方 note 短暂显示（同时保留在 chat 里供调试，渲染层过滤 System）
    fn push_system(&mut self, text: &str) {
        let folded = display_text(text);
        self.chat.push(ChatMsg {
            role: ChatRole::System,
            text: folded.clone(),
            time: fmt_hms(self.now),
        });
        self.note = Some(folded);
    }

    /// main.rs 用：设置一条系统 note（同样不进结果流）
    pub fn system_note(&mut self, text: &str) {
        self.push_system(text);
    }

    /// `:read <url>` 已发出：记下 URL，note 提示进行中（成功前保留上一份 READER 文档）
    pub fn reader_begin(&mut self, url: &str) {
        self.reader_begin_with("READING", url);
    }

    /// 取数类命令（`:read` / `:ask` / `:follow`）已发出：`prefix` 为 note 前缀（READING / ASKING / OPENING）
    pub fn reader_begin_with(&mut self, prefix: &str, what: &str) {
        self.reader_url = what.to_string();
        let mut shown: String = what.chars().take(96).collect();
        if what.chars().count() > 96 {
            shown.push_str("...");
        }
        self.push_system(&format!("{prefix} {shown}"));
    }

    /// `aos-net read` 成功：从输出（`<title>\n\n<body>` 或仅正文）构造 READER 文档并切到 Reader 视图；
    /// `links` 为该页链接数（包 H15，缺省由调用方传 0）
    pub fn reader_loaded(&mut self, raw: &str, host: &str, links: usize, font: &crate::font::FontSet) {
        self.reader = crate::reader::ReaderDoc::from_raw(raw, host, self.w, self.h, font);
        self.reader_links = links;
        self.view = View::Reader;
        self.help_open = false;
        self.note = None;
    }

    /// `aos-net read` 失败：保持当前视图，note 显示失败原因（如 `READ DENIED - NO LEASE - TYPE :grant web.read`）
    pub fn reader_failed(&mut self, note: &str) {
        self.push_system(note);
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
        // 收到 AI 回复/结果：展开面板，让用户看到新结果
        self.panel_open = true;
        // 新回执自动滚到底
        self.scroll[View::Result.index()] = 0;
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
        if (lower.contains("error") || lower.contains("fail")) && self.agent_state == AgentState::Thinking {
            self.agent_state = AgentState::Ready;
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

    /// 数据刷新后调用：把 `data.notifications` 中新增的条目各作为一条 Aos 结果（`NOTIFY: …`）追加，
    /// 按 `(ts,id)` 去重；返回是否有新增。文件截断（长度变短）时游标回退但去重键阻止重复展示。
    pub fn sync_notifications(&mut self) -> bool {
        let list = &self.data.notifications;
        if list.len() < self.notify_cursor {
            self.notify_cursor = 0;
        }
        let start = self.notify_cursor.min(list.len());
        let mut new_texts: Vec<(String, i64)> = Vec::new();
        for n in &list[start..] {
            let key = notify_key(n);
            if self.notify_seen.contains(&key) {
                continue;
            }
            self.notify_seen.insert(key);
            new_texts.push((ascii_reply(&notify_result_text(n)), n.ts));
        }
        self.notify_cursor = list.len();
        if new_texts.is_empty() {
            return false;
        }
        for (text, ts) in new_texts {
            let t = if ts > 0 { ts } else { self.now };
            self.chat.push(ChatMsg {
                role: ChatRole::Aos,
                text,
                time: fmt_hms(t),
            });
        }
        self.scroll[View::Result.index()] = 0;
        true
    }

    /// 输入行回车提交：本地命令直接处理；其余文本返回 `Action::Send`
    pub fn submit_input(&mut self) -> Action {
        let text = self.input.trim().to_string();
        self.input.clear();
        self.history_idx = None;
        self.note = None;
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
            let mut it = cmd.splitn(2, char::is_whitespace);
            let name = it.next().unwrap_or("").to_lowercase();
            let rest = it.next().unwrap_or("").trim();
            match name.as_str() {
                "help" | "h" | "?" => {
                    self.help_open = true;
                }
                "result" | "chat" | "home" => self.set_view(View::Result),
                "knowledge" | "caps" | "mind" => self.set_view(View::Knowledge),
                "quit" | "q" => return Action::Quit,
                "read" => {
                    // `:read <http://url>`：异步交给 main.rs 跑 `aos-net read`
                    if rest.is_empty() || rest.split_whitespace().count() != 1 {
                        self.push_system("USAGE: :read <http://url>");
                    } else {
                        self.reader_begin(rest);
                        return Action::Read(rest.to_string());
                    }
                }
                "ask" => {
                    // `:ask <query>`（包 H15）：异步交给 main.rs 跑 `aos-net read --query`（NL → 搜索 URL → 取数）
                    let q = rest.trim();
                    if q.is_empty() {
                        self.push_system("USAGE: :ask <query>");
                    } else {
                        self.reader_begin_with("ASKING", q);
                        return Action::Ask(q.to_string());
                    }
                }
                "follow" => {
                    // `:follow <n>`（包 H15）：打开最近一次 read 的 links 表第 n 条（1-based，纯数字且 >0）
                    let toks: Vec<&str> = rest.split_whitespace().collect();
                    match toks.as_slice() {
                        [one] => {
                            let digits = !one.is_empty() && one.bytes().all(|b| b.is_ascii_digit());
                            if !digits {
                                self.push_system("FOLLOW FAILED - BAD INDEX");
                            } else {
                                match one.parse::<usize>() {
                                    Ok(n) if n > 0 => return Action::Follow(n),
                                    _ => self.push_system("FOLLOW FAILED - BAD INDEX"),
                                }
                            }
                        }
                        _ => self.push_system("USAGE: :follow <n>"),
                    }
                }
                "find" => {
                    // `:find <text>`（包 H15）：纯本地原地处理（不产生 Action），从当前页向后以 ASCII
                    // 大小写不敏感子串查找；命中则跳到首个命中页并 note，否则 `FIND NOT FOUND`
                    let needle = rest.trim().to_string();
                    if !needle.is_empty() && self.view == View::Reader && self.reader.page != 0 {
                        let from = self.reader.page;
                        let hit = self.reader.find_page(&needle, from);
                        let pages = self.reader.pages;
                        match hit {
                            Some(p) => {
                                self.reader.page = p;
                                self.push_system(&format!("FIND FOUND - PAGE {p}/{pages}"));
                            }
                            None => self.push_system("FIND NOT FOUND"),
                        }
                    }
                }
                "grant" => {
                    // `:grant web.read` ≡ `:grant web web.read`；` :grant <rule> <cap>` 通用
                    let toks: Vec<&str> = rest.split_whitespace().collect();
                    match toks.as_slice() {
                        [one] => match one.split_once('.') {
                            Some((rule, _)) if !rule.is_empty() => {
                                return Action::Grant {
                                    rule: rule.to_string(),
                                    cap: (*one).to_string(),
                                };
                            }
                            _ => self.push_system("USAGE: :grant web.read  OR  :grant <rule> <cap>"),
                        },
                        [rule, cap] => {
                            return Action::Grant {
                                rule: (*rule).to_string(),
                                cap: (*cap).to_string(),
                            };
                        }
                        _ => self.push_system("USAGE: :grant web.read  OR  :grant <rule> <cap>"),
                    }
                }
                "release" => {
                    let toks: Vec<&str> = rest.split_whitespace().collect();
                    match toks.as_slice() {
                        [rule] => return Action::Release((*rule).to_string()),
                        _ => self.push_system("USAGE: :release <rule>"),
                    }
                }
                _ => {
                    let msg = format!("UNKNOWN COMMAND :{name} - TRY :help");
                    self.push_system(&msg);
                }
            }
            return Action::None;
        }
        // 普通文本 → 结果流里的 You 轮次 + 经 IPC 发 AgentPrompt
        self.chat.push(ChatMsg {
            role: ChatRole::You,
            text: ascii_reply(&text),
            time: fmt_hms(self.now),
        });
        self.scroll[View::Result.index()] = 0;
        // 提交自由文本提问：展开面板，让用户看到 WORKING / RESULT
        self.panel_open = true;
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
                self.note = None;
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
                    // 优先关 help 浮层（不动输入行、不动面板）
                    self.help_open = false;
                } else if self.view == View::Reader {
                    // READER：Esc 回 Result（不改变抽屉开合状态）
                    self.view = View::Result;
                    self.note = None;
                } else if self.panel_open {
                    // 其次收起居中面板（保留 view / chat / 滚动位置与输入行内容）
                    self.panel_open = false;
                } else {
                    // 面板已收起：Esc 恢复既有语义 = 清空输入行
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
                if self.view == View::Reader {
                    // READER：PgUp 上一页
                    self.reader.prev_page();
                } else if self.view == View::Result {
                    // 结果流：PgUp 往更早的内容滚（scroll = 距底部行数，增大）
                    self.scroll[v] = self.scroll[v].saturating_add(page);
                } else {
                    // 知识列表：PgUp 向上（顶部偏移减小）
                    self.scroll[v] = self.scroll[v].saturating_sub(page);
                }
                Action::None
            }
            Key::PgDn => {
                let v = self.view.index();
                if self.view == View::Reader {
                    // READER：PgDn 下一页
                    self.reader.next_page();
                } else if self.view == View::Result {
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
            Key::Tab => {
                // Tab 切换居中面板的显示/收起（不切视图、不改 chat/滚动）
                self.panel_open = !self.panel_open;
                Action::None
            }
            Key::Home => {
                if self.view == View::Reader {
                    self.reader.first_page();
                }
                Action::None
            }
            Key::End => {
                if self.view == View::Reader {
                    self.reader.last_page();
                }
                Action::None
            }
            Key::Left | Key::Right => Action::None,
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
    fn manifest_parse_accepts_int_and_bool_available() {
        let text = "{\"name\":\"disk_free_mb\",\"kind\":\"sensor\",\"source\":\"aos-body\",\"available\":1,\"detail\":\"ok\"}\n{\"name\":\"body_temp_c\",\"kind\":\"sensor\",\"source\":\"aos-body\",\"available\":0,\"detail\":\"no device\"}\n{\"name\":\"gpio_relay\",\"kind\":\"actuator\",\"source\":\"aos-body\",\"available\":true,\"detail\":\"\"}\n{\"name\":\"relay_off\",\"kind\":\"actuator\",\"source\":\"aos-body\",\"available\":false,\"detail\":\"\"}\nnot json\n{\"kind\":\"x\"}\n";
        let m = parse_manifest(text);
        assert_eq!(m.len(), 4, "缺 name / 非 JSON 行跳过");
        assert_eq!(m[0].name, "disk_free_mb");
        assert!(m[0].available);
        assert_eq!(m[1].name, "body_temp_c");
        assert!(!m[1].available);
        assert!(m[2].available);
        assert!(!m[3].available);
        assert_eq!(m.iter().filter(|x| x.available).count(), 2);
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
    fn load_data_reads_real_formats_and_aggregates_knowledge_counts() {
        let base = std::env::temp_dir().join(format!("aos-desktop-state-test-{}", std::process::id()));
        let goal = base.join("goal");
        let state = base.join("state");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(goal.join("caps")).unwrap();
        std::fs::create_dir_all(state.join("mind")).unwrap();
        for (dir, status) in [("s-active", "active"), ("s-draft", "draft"), ("s-retired", "retired")] {
            let d = state.join("skills-drafts").join(dir);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), format!("---\nname: {dir}\nstatus: {status}\nsuccess: 1\nfailure: 0\n---\n")).unwrap();
        }
        std::fs::write(
            goal.join("notify.jsonl"),
            "{\"ts\":1700000001,\"id\":\"n1\",\"message\":\"hot\",\"sensor\":\"body_temp_c\",\"op\":\">\",\"threshold\":35,\"value\":36}\n",
        )
        .unwrap();
        std::fs::write(
            goal.join("rules.jsonl"),
            "{\"id\":\"goal-a\",\"sensor\":\"disk_free_mb\",\"op\":\"<\",\"threshold\":200,\"cooldown_s\":900,\"action\":\"notify\",\"message\":\"low\",\"enabled\":true}\n{\"id\":\"goal-b\",\"sensor\":\"mem_avail_mb\",\"op\":\"<\",\"threshold\":100,\"action\":\"notify\",\"enabled\":true}\n",
        )
        .unwrap();
        std::fs::write(
            goal.join("caps/leases.jsonl"),
            "cap\tdisk_free_mb\trule\tgoal-a\tactor\tagent\tgranted\t1700000100\ncap\tdisk_used_mb\trule\tgoal-b\tactor\tagent\tgranted\t1700000200\n",
        )
        .unwrap();
        std::fs::write(
            goal.join("caps/manifest.jsonl"),
            "{\"name\":\"disk_free_mb\",\"kind\":\"sensor\",\"source\":\"aos-body\",\"available\":1,\"detail\":\"\"}\n{\"name\":\"mem_avail_mb\",\"kind\":\"sensor\",\"source\":\"aos-body\",\"available\":1,\"detail\":\"\"}\n{\"name\":\"gpio_relay\",\"kind\":\"actuator\",\"source\":\"aos-body\",\"available\":0,\"detail\":\"\"}\n",
        )
        .unwrap();
        std::fs::write(goal.join("caps/grants.jsonl"), "{\"seq\":1,\"ts\":1700000100,\"op\":\"grant\",\"cap\":\"disk_free_mb\",\"rule\":\"goal-a\",\"actor\":\"agent\",\"reason\":\"nl\",\"refcount\":1}\n").unwrap();
        std::fs::write(
            state.join("mind/experiences.jsonl"),
            "{\"id\":\"e1\",\"kind\":\"pitfall\"}\n{\"id\":\"e2\",\"kind\":\"success\"}\n{\"id\":\"e3\",\"kind\":\"preference\"}\n{\"id\":\"e4\",\"kind\":\"success\"}\n",
        )
        .unwrap();
        std::fs::write(state.join("will.jsonl"), "{\"goal\":\"a\"}\n{\"goal\":\"b\"}\n\n{\"goal\":\"c\"}\n").unwrap();

        let d = load_data(&goal, &state);
        assert_eq!(d.experiences, 4);
        assert_eq!(d.skills.len(), 3);
        assert_eq!(d.skills_approved, 1, "approved 口径 = status==active 计数");
        assert_eq!((d.manifest_total, d.manifest_available), (3, 2));
        assert_eq!(d.manifest.len(), 3);
        assert_eq!(d.manifest[2].name, "gpio_relay");
        assert!(!d.manifest[2].available);
        assert_eq!(d.leases.len(), 2);
        assert_eq!(d.rules.len(), 2);
        assert_eq!(d.notifications.len(), 1);
        assert_eq!(d.ledger_rows, 3, "will.jsonl 只数非空行");
        assert_eq!(d.knowledge_total(), 7, "KNOWLEDGE = experiences + skills");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// G5 契约：桌面 `load_data` 读 `<state>/plan/*.plan`（与 aos-plan 同格式），
    /// fingerprint 随计划状态推进变化以触发重绘；坏文件/缺目录 fail-closed 不污染。
    #[test]
    fn load_data_reads_plan_summaries_and_fingerprint_tracks_progress() {
        let base = std::env::temp_dir().join(format!("aos-desktop-plan-test-{}", std::process::id()));
        let goal = base.join("goal");
        let state = base.join("state");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&goal).unwrap();
        std::fs::create_dir_all(state.join("plan")).unwrap();
        let plan = state.join("plan/p1.plan");
        let body = concat!(
            "plan\tp1\ttitle=演示\tcreated=1735689600\tstatus=running\n",
            "step\t1\tkind=goal-rule\ttarget=--sensor uptime_s --id pr1\tverify=goal-present:pr1\tretry=0\tonfail=abort\tstate=ok\tts=1\n",
            "step\t2\tkind=notify\ttarget=收工\tverify=none\tretry=0\tonfail=abort\tstate=pending\tts=0\n",
        );
        std::fs::write(&plan, body).unwrap();
        let d = load_data(&goal, &state);
        assert_eq!(d.plans.len(), 1);
        assert_eq!(d.plans[0].id, "p1");
        assert_eq!(d.plans[0].status, "running");
        assert_eq!((d.plans[0].steps_total, d.plans[0].steps_ok, d.plans[0].steps_fail), (2, 1, 0));
        assert_eq!(d.plans[0].view_line(), "PLAN p1 running 1/2");
        let before = data_fingerprint(&d);
        // 状态推进：第二步 ok + 计划 done → fingerprint 必须变化（触发重绘）
        std::fs::write(
            &plan,
            body.replace("state=pending", "state=ok").replace("status=running", "status=done"),
        )
        .unwrap();
        let d2 = load_data(&goal, &state);
        assert_eq!(d2.plans[0].view_line(), "PLAN p1 done 2/2");
        assert_ne!(data_fingerprint(&d2), before, "计划推进必须触发重绘");
        // 坏文件不污染
        std::fs::write(state.join("plan/broken.plan"), "step\t1\tstate=ok\n").unwrap();
        assert_eq!(load_data(&goal, &state).plans.len(), 1);
        // 缺 plan 目录 → 空
        let empty = base.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(load_data(&goal, &empty).plans.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn display_text_keeps_cjk_and_sanitizes_controls() {
        // 包 H1：放开 UTF-8，中文回执原样保留（不再折叠为 `.`）
        let out = display_text("能力与授权状态：\nCAP_STATUS caps_dir=/var/lib/aos/goal/caps leases=0");
        assert!(out.contains("能力与授权状态："), "应保留中文: {out}");
        assert!(out.contains("CAP_STATUS caps_dir=/var/lib/aos/goal/caps leases=0"), "{out}");
        assert!(out.chars().any(|c| !c.is_ascii()), "不应折叠非 ASCII: {out}");
        assert!(!out.contains('\n'), "换行应折成空格: {out:?}");
        let sanitized = display_text("已授权\u{0}\u{1b}[31m目标「f-rule」使用能力 disk_free_mb。");
        assert!(sanitized.contains("已授权"), "{sanitized:?}");
        assert!(sanitized.contains("「f-rule」"), "{sanitized:?}");
        assert!(sanitized.contains("disk_free_mb"), "{sanitized:?}");
        assert!(!sanitized.chars().any(|c| c.is_control()), "控制字符应剔除: {sanitized:?}");
        assert_eq!(display_text("a\tb\rc\nd"), "a b c d");
        // 兼容别名同语义
        assert_eq!(ascii_reply("你好\n世界"), "你好 世界");
    }

    #[test]
    fn read_failure_note_maps_deny_tls_and_slugs() {
        assert_eq!(
            read_failure_note(Some(3), "NET_DENY reason=no-lease cap=web.read rule=web actor=desktop"),
            "READ DENIED - NO LEASE - TYPE :grant web.read"
        );
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=tls-unsupported host=- status=0 bytes=0 ms=1"),
            "READ FAILED - TLS UNSUPPORTED (HTTP ONLY)"
        );
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=unsupported-charset charset=gbk host=127.0.0.1 status=200 bytes=10 ms=2"),
            "READ FAILED - unsupported-charset"
        );
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=connect-failed host=127.0.0.1 status=0 bytes=0 ms=1"),
            "READ FAILED - connect-failed"
        );
        assert_eq!(read_failure_note(Some(1), "segfault"), "READ FAILED - exit-1");
        assert_eq!(read_failure_note(None, ""), "READ FAILED - aos-net-missing");
        // 无 NET_ 前缀但退出码 3 也按 deny 处理
        assert_eq!(read_failure_note(Some(3), ""), "READ DENIED - NO LEASE - TYPE :grant web.read");
    }

    #[test]
    fn caps_note_uses_first_stdout_line_then_stderr_then_exit() {
        assert_eq!(
            caps_note("CAP_GRANT cap=web.read rule=web actor=desktop refcount=1 idempotent=0\n", "", Some(0)),
            "CAP_GRANT cap=web.read rule=web actor=desktop refcount=1 idempotent=0"
        );
        assert_eq!(
            caps_note("CAP_DENY reason=actor-not-allowed actor=desktop cap=web.read\n", "", Some(2)),
            "CAP_DENY reason=actor-not-allowed actor=desktop cap=web.read"
        );
        assert_eq!(caps_note("\n  \nCAP_RELEASE rule=web removed=1 released=1", "", Some(0)), "CAP_RELEASE rule=web removed=1 released=1");
        assert_eq!(caps_note("", "CAPS_FAIL: state dir not writable\n", Some(1)), "CAPS_FAIL: state dir not writable");
        assert_eq!(caps_note("", "", Some(7)), "CAPS FAILED - EXIT 7");
        assert_eq!(caps_note("", "", None), "CAPS FAILED - AOS-CAPS UNAVAILABLE");
    }

    #[test]
    fn status_line_matches_contract_format() {
        let mut data = Data::default();
        data.goal_dir = "/var/lib/aos/goal".into();
        data.experiences = 14;
        data.skills_approved = 1;
        data.skills = vec![
            SkillDraft { name: "a".into(), status: "active".into(), ..Default::default() },
            SkillDraft { name: "b".into(), status: "draft".into(), ..Default::default() },
            SkillDraft { name: "c".into(), status: "draft".into(), ..Default::default() },
        ];
        data.manifest_total = 9;
        data.manifest_available = 7;
        data.leases = vec![Lease::default(), Lease::default()];
        data.rules = vec![GoalRule::default(), GoalRule::default()];
        data.ledger_rows = 42;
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
        ui.rot_yaw = 90.0_f32.to_radians();
        let line = ui.status_line();
        assert_eq!(
            line,
            "DESKTOP_STATUS view=result msgs=3 input_len=5 model=aos-local/Bonsai state=ready w=1024 h=768 nonblack_pct=42 amber_px=1234 snap=1 know_exp=14 know_skills=3 know_skills_ok=1 caps_total=9 caps_avail=7 caps_leases=2 goals=2 ledger=42 rot_deg=90 t=1700000000 reader_page=0 reader_pages=1 reader_chars=0 reader_cjk=0 reader_links=0 reader_missing=0"
        );
        for field in [
            "view=", "msgs=", "input_len=", "model=", "state=", "w=", "h=", "nonblack_pct=", "amber_px=", "snap=",
            "know_exp=", "know_skills=", "know_skills_ok=", "caps_total=", "caps_avail=", "caps_leases=", "goals=",
            "ledger=", "rot_deg=", "t=", "reader_page=", "reader_pages=", "reader_chars=", "reader_cjk=",
            "reader_links=", "reader_missing=",
        ] {
            assert!(line.contains(field), "状态行缺字段 {field}: {line}");
        }
        let mut offline = UiState::new(2560, 1600, Data::default(), 1700000001);
        offline.agent_state = AgentState::Offline;
        assert!(offline.status_line().contains("view=result"));
        assert!(offline.status_line().contains("model=none state=offline"));
        assert!(offline.status_line().contains("snap=0"));
        assert!(offline.status_line().contains("w=2560 h=1600"));
        assert!(offline.status_line().contains("rot_deg=0"));
        offline.set_view(View::Knowledge);
        assert!(offline.status_line().starts_with("DESKTOP_STATUS view=knowledge "));
    }

    #[test]
    fn rot_deg_rounds_continuous_yaw_and_wraps() {
        let mut ui = UiState::new(1024, 768, Data::default(), 0);
        assert_eq!(ui.rot_deg(), 0);
        ui.rot_yaw = 0.5_f32.to_radians();
        assert_eq!(ui.rot_deg(), 1, "0.5° 应四舍五入为 1");
        ui.rot_yaw = 12.3_f32.to_radians();
        assert_eq!(ui.rot_deg(), 12);
        ui.rot_yaw = 359.6_f32.to_radians();
        assert_eq!(ui.rot_deg(), 0, "359.6° 回绕为 0");
        ui.rot_yaw = (360.0 + 45.0_f32).to_radians();
        assert_eq!(ui.rot_deg(), 45, "超过 360° 应取模");
        ui.rot_yaw = (-10.0_f32).to_radians();
        assert_eq!(ui.rot_deg(), 350, "负角应回绕");
        assert!(ui.status_line().contains("rot_deg=350"));
    }

    #[test]
    fn view_names_labels_and_aliases() {
        assert_eq!(View::ALL.len(), VIEW_COUNT);
        assert_eq!(VIEW_COUNT, 3);
        assert_eq!(View::Result.name(), "result");
        assert_eq!(View::Knowledge.name(), "knowledge");
        assert_eq!(View::Reader.name(), "reader");
        assert_eq!(View::Result.label(), "RESULT");
        assert_eq!(View::Knowledge.label(), "KNOWLEDGE");
        assert_eq!(View::Reader.label(), "READER");
        assert_eq!(View::from_fkey(1), Some(View::Result));
        assert_eq!(View::from_fkey(2), Some(View::Knowledge));
        assert_eq!(View::from_fkey(3), Some(View::Reader));
        assert_eq!(View::from_fkey(4), None);
        assert_eq!(View::from_fkey(6), None);
        for alias in ["result", "chat", "home"] {
            assert_eq!(View::from_name(alias), Some(View::Result), "{alias}");
        }
        for alias in ["knowledge", "caps", "mind"] {
            assert_eq!(View::from_name(alias), Some(View::Knowledge), "{alias}");
        }
        assert_eq!(View::from_name("reader"), Some(View::Reader));
        assert_eq!(View::from_name("system"), None);
        assert_eq!(View::Result.index(), 0);
        assert_eq!(View::Knowledge.index(), 1);
        assert_eq!(View::Reader.index(), 2);
    }

    #[test]
    fn function_keys_switch_views_and_f10_quits() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert_eq!(ui.view, View::Result, "默认视图应为 Result");
        assert_eq!(ui.handle_key(Key::F(2)), Action::None);
        assert_eq!(ui.view, View::Knowledge);
        assert_eq!(ui.handle_key(Key::F(3)), Action::None);
        assert_eq!(ui.view, View::Reader, "F3 → READER（包 H1 第三视图）");
        assert_eq!(ui.handle_key(Key::F(4)), Action::None);
        assert_eq!(ui.view, View::Reader, "F4..F6 不映射视图");
        assert_eq!(ui.handle_key(Key::F(1)), Action::None);
        assert_eq!(ui.view, View::Result);
        assert_eq!(ui.handle_key(Key::F(10)), Action::Quit);
    }

    fn type_and_enter(ui: &mut UiState, text: &str) -> Action {
        for ch in text.chars() {
            let _ = ui.handle_key(Key::Char(ch));
        }
        assert_eq!(ui.input, text);
        ui.handle_key(Key::Enter)
    }

    #[test]
    fn local_commands_switch_views_help_quit_and_unknown() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        for cmd in [":knowledge", ":caps", ":mind", ":KNOWLEDGE"] {
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert_eq!(ui.view, View::Knowledge, "{cmd}");
            assert_eq!(ui.input, "");
        }
        for cmd in [":result", ":chat", ":home"] {
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert_eq!(ui.view, View::Result, "{cmd}");
        }
        for cmd in [":help", ":h", ":?"] {
            ui.help_open = false;
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert!(ui.help_open, "{cmd} 应打开 help");
        }
        // 未知命令：只提示，不切视图、不发 IPC、不进结果流
        ui.help_open = false;
        ui.set_view(View::Knowledge);
        let before = ui.chat.len();
        assert_eq!(type_and_enter(&mut ui, ":bogus"), Action::None);
        assert_eq!(ui.view, View::Knowledge);
        assert!(ui.note.as_deref().unwrap_or("").contains("UNKNOWN COMMAND :bogus - TRY :help"), "note={:?}", ui.note);
        assert_eq!(ui.chat.len(), before + 1);
        assert_eq!(ui.chat.last().unwrap().role, ChatRole::System, "未知命令只留 System 提示，不进结果流");
        // 再次输入会清掉 note
        ui.handle_key(Key::Char('x'));
        assert!(ui.note.is_none());
        // :quit
        ui.input.clear();
        assert_eq!(type_and_enter(&mut ui, ":quit"), Action::Quit);
        assert_eq!(type_and_enter(&mut ui, ":q"), Action::Quit);
    }

    #[test]
    fn free_text_submits_send_action_and_reply_updates_msgs() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.on_ipc_connected();
        assert_eq!(ui.agent_state, AgentState::Idle);
        assert_eq!(type_and_enter(&mut ui, "hello"), Action::Send("hello".into()));
        assert_eq!(ui.view, View::Result);
        assert_eq!(ui.chat.last().unwrap().role, ChatRole::You);
        ui.on_prompt_sent();
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_reply(":: hi from atlas", 1700000002);
        assert_eq!(ui.msgs, 1);
        assert_eq!(ui.agent_state, AgentState::Ready);
        assert_eq!(ui.chat.last().unwrap().role, ChatRole::Aos);
        assert!(ui.chat.last().unwrap().text.contains("hi from atlas"));
        assert_eq!(ui.scroll[View::Result.index()], 0, "新回执应滚到底");
    }

    #[test]
    fn notifications_are_appended_once_deduped_and_prefixed() {
        let mut data = Data::default();
        data.notifications = vec![Notification {
            id: "old".into(),
            message: "already there".into(),
            ts: 100,
            ..Default::default()
        }];
        let mut ui = UiState::new(1024, 768, data, 1700000000);
        assert!(ui.chat.is_empty(), "启动时基线通知不重放");
        assert!(!ui.sync_notifications());
        // 新通知到达
        ui.data.notifications.push(Notification {
            id: "goal-body-temp-gt-35".into(),
            sensor: "body_temp_c".into(),
            op: ">".into(),
            value: Some(36),
            threshold: Some(35),
            message: "balcony hot".into(),
            ts: 200,
            ..Default::default()
        });
        assert!(ui.sync_notifications(), "新通知应追加");
        assert_eq!(ui.chat.len(), 1);
        assert_eq!(ui.chat[0].role, ChatRole::Aos);
        assert!(ui.chat[0].text.starts_with("NOTIFY: "), "前缀应为 NOTIFY: {}", ui.chat[0].text);
        assert!(ui.chat[0].text.contains("balcony hot"));
        assert!(ui.chat[0].text.contains("body_temp_c=36 > 35"));
        assert_eq!(ui.chat[0].time, fmt_hms(200));
        // 再同步不重复
        assert!(!ui.sync_notifications());
        assert_eq!(ui.chat.len(), 1);
        // 文件被截断后重新长回同样内容：去重键阻止重复展示
        let keep = ui.data.notifications.clone();
        ui.data.notifications.truncate(0);
        assert!(!ui.sync_notifications());
        ui.data.notifications = keep.clone();
        assert!(!ui.sync_notifications(), "同 (ts,id) 不应重复追加");
        assert_eq!(ui.chat.len(), 1);
        // 再来一条新的（无 id，用 ts|message 去重）
        ui.data.notifications.push(Notification {
            message: "disk low".into(),
            ts: 300,
            ..Default::default()
        });
        assert!(ui.sync_notifications());
        assert_eq!(ui.chat.len(), 2);
        assert!(ui.chat[1].text.contains("NOTIFY: disk low"));
        assert!(!ui.sync_notifications());
        // 无 message 时用 id 兜底
        let n = Notification { id: "only-id".into(), ts: 5, ..Default::default() };
        assert_eq!(notify_result_text(&n), "NOTIFY: only-id");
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
        // Enter 在浮层打开时先关浮层
        ui.help_open = true;
        ui.input = "keep".into();
        assert_eq!(ui.handle_key(Key::Enter), Action::None);
        assert!(!ui.help_open);
        assert_eq!(ui.input, "keep");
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
    fn page_keys_scroll_result_from_bottom_and_knowledge_from_top() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert_eq!(ui.view, View::Result);
        let _ = ui.handle_key(Key::PgUp);
        assert_eq!(ui.scroll[View::Result.index()], 8, "PgUp 应增加距底行数");
        let _ = ui.handle_key(Key::PgDn);
        assert_eq!(ui.scroll[View::Result.index()], 0);
        let _ = ui.handle_key(Key::PgDn);
        assert_eq!(ui.scroll[View::Result.index()], 0, "贴底后再 PgDn 不越界");
        ui.set_view(View::Knowledge);
        let _ = ui.handle_key(Key::PgDn);
        assert_eq!(ui.scroll[View::Knowledge.index()], 8);
        let _ = ui.handle_key(Key::PgUp);
        assert_eq!(ui.scroll[View::Knowledge.index()], 0);
        let _ = ui.handle_key(Key::PgUp);
        assert_eq!(ui.scroll[View::Knowledge.index()], 0);
    }

    #[test]
    fn model_event_sets_ready_and_status_errors_release_thinking() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.on_ipc_connected();
        ui.on_model("aos-local", "Bonsai-2-27B", "ready");
        assert_eq!(ui.agent_state, AgentState::Ready);
        assert_eq!(ui.model.as_ref().unwrap().label(), "aos-local/Bonsai-2-27B [ready]");
        assert_eq!(ui.model.as_ref().unwrap().short(), "aos-local/Bonsai-2-27B");
        ui.on_prompt_sent();
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_status("BUSY");
        assert_eq!(ui.agent_state, AgentState::Thinking);
        ui.on_status("error");
        assert_eq!(ui.agent_state, AgentState::Ready);
        ui.on_ipc_disconnected();
        assert_eq!(ui.agent_state, AgentState::Offline);
        ui.on_prompt_failed("agent runtime not connected");
        assert!(ui.note.as_deref().unwrap_or("").contains("offline:"));
    }

    #[test]
    fn fmt_hms_utc_format() {
        assert_eq!(fmt_hms_utc(0), "00:00:00");
        assert_eq!(fmt_hms_utc(3661), "01:01:01");
        assert_eq!(fmt_hms_utc(86399), "23:59:59");
        assert_eq!(fmt_hms(1700000000).len(), 8);
    }

    #[test]
    fn panel_open_defaults_hidden_and_status_line_contract_unchanged() {
        let ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert!(!ui.panel_open, "G4：UiState::new 默认应收起居中面板");
        assert!(!ui.help_open);
        assert_eq!(ui.view, View::Result);
        // 既有 20 个字段键序不变 + 包 H1 末尾追加 4 个 READER 字段 + 包 H15 末尾追加 2 个链接/缺字字段
        let line = ui.status_line();
        assert!(line.starts_with("DESKTOP_STATUS view=result msgs=0 input_len=0 model=none state=offline w=1024 h=768 nonblack_pct=0 amber_px=0 snap=0 "), "{line}");
        assert!(line.ends_with(" rot_deg=0 t=1700000000 reader_page=0 reader_pages=1 reader_chars=0 reader_cjk=0 reader_links=0 reader_missing=0"), "{line}");
        assert_eq!(line.split(' ').count(), 27, "DESKTOP_STATUS + 26 个 key=value 字段：{line}");
        assert!(!line.contains("panel"), "状态行不得新增 panel 字段: {line}");
        // 开/关面板不改变状态行
        let mut ui2 = UiState::new(1024, 768, Data::default(), 1700000000);
        ui2.panel_open = true;
        assert_eq!(ui2.status_line(), line);
    }

    #[test]
    fn tab_toggles_panel_and_esc_hides_it_after_help() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert!(!ui.panel_open);
        // Tab：关 → 开 → 关，不切视图、不产生动作
        assert_eq!(ui.handle_key(Key::Tab), Action::None);
        assert!(ui.panel_open, "Tab 应展开面板");
        assert_eq!(ui.handle_key(Key::Tab), Action::None);
        assert!(!ui.panel_open, "再按 Tab 应收起面板");
        assert_eq!(ui.view, View::Result);
        // Esc：面板打开时收起面板，且不清输入行
        assert_eq!(ui.handle_key(Key::Tab), Action::None);
        for ch in "abc".chars() {
            ui.handle_key(Key::Char(ch));
        }
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert!(!ui.panel_open, "Esc 应优先收起已打开的面板");
        assert_eq!(ui.input, "abc", "收起面板的 Esc 不清输入行");
        // 面板已收起：Esc 恢复既有语义 = 清空输入行
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert_eq!(ui.input, "");
        // help 优先于面板：help 打开时 Esc 只关 help，面板保持
        assert_eq!(ui.handle_key(Key::Tab), Action::None);
        ui.help_open = true;
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert!(!ui.help_open);
        assert!(ui.panel_open, "关 help 的 Esc 不应收起面板");
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert!(!ui.panel_open, "下一次 Esc 才收起面板");
    }

    #[test]
    fn view_switch_submit_and_reply_open_panel_but_notifications_do_not() {
        // F2 / F1 / :knowledge / :caps / :result 打开面板
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        assert_eq!(ui.handle_key(Key::F(2)), Action::None);
        assert_eq!(ui.view, View::Knowledge);
        assert!(ui.panel_open, "F2 切视图应展开面板");
        ui.panel_open = false;
        assert_eq!(ui.handle_key(Key::F(1)), Action::None);
        assert_eq!(ui.view, View::Result);
        assert!(ui.panel_open, "F1 切视图应展开面板");
        ui.panel_open = false;
        assert_eq!(type_and_enter(&mut ui, ":knowledge"), Action::None);
        assert!(ui.panel_open, ":knowledge 应展开面板");
        ui.panel_open = false;
        assert_eq!(type_and_enter(&mut ui, ":caps"), Action::None);
        assert!(ui.panel_open, ":caps 应展开面板");
        ui.panel_open = false;
        assert_eq!(type_and_enter(&mut ui, ":result"), Action::None);
        assert!(ui.panel_open, ":result 应展开面板");

        // 提交自由文本提问 → 打开（看到 WORKING）；回复 → 打开（看到 RESULT）
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.panel_open = false;
        assert_eq!(type_and_enter(&mut ui, "hello"), Action::Send("hello".into()));
        assert!(ui.panel_open, "提交提问应展开面板");
        ui.panel_open = false;
        ui.on_prompt_sent();
        ui.on_reply(":: hi", 1700000002);
        assert!(ui.panel_open, "收到 AI 回复应展开面板");

        // 系统通知：只追加 NOTIFY 结果，不强制弹出面板
        let mut data = Data::default();
        data.notifications = vec![Notification {
            id: "old".into(),
            message: "already".into(),
            ts: 100,
            ..Default::default()
        }];
        let mut ui = UiState::new(1024, 768, data, 1700000000);
        assert!(!ui.panel_open);
        ui.data.notifications.push(Notification {
            id: "goal-body-temp-gt-35".into(),
            sensor: "body_temp_c".into(),
            op: ">".into(),
            value: Some(36),
            threshold: Some(35),
            message: "balcony hot".into(),
            ts: 200,
            ..Default::default()
        });
        assert!(ui.sync_notifications(), "新通知应追加到结果流");
        assert!(!ui.panel_open, "系统通知不应强制弹出面板");
        // :help / 未知命令不改变面板状态
        ui.help_open = false;
        assert_eq!(type_and_enter(&mut ui, ":help"), Action::None);
        assert!(ui.help_open);
        assert!(!ui.panel_open, ":help 只开浮层，不展开面板");
        ui.help_open = false;
        assert_eq!(type_and_enter(&mut ui, ":bogus"), Action::None);
        assert!(!ui.panel_open, "未知命令不展开面板");
    }

    #[test]
    fn hiding_panel_keeps_view_chat_and_scroll() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.set_view(View::Knowledge);
        ui.chat.push(ChatMsg {
            role: ChatRole::You,
            text: "q".into(),
            time: "10:00:00".into(),
        });
        ui.scroll[View::Knowledge.index()] = 16;
        ui.scroll[View::Result.index()] = 8;
        let chat_len = ui.chat.len();
        assert!(ui.panel_open);
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert!(!ui.panel_open);
        assert_eq!(ui.view, View::Knowledge, "收起面板保留视图");
        assert_eq!(ui.chat.len(), chat_len, "收起面板保留对话");
        assert_eq!(ui.scroll, [8, 16, 0], "收起面板保留滚动位置");
        // 再按 Tab 恢复显示
        assert_eq!(ui.handle_key(Key::Tab), Action::None);
        assert!(ui.panel_open);
        assert_eq!(ui.view, View::Knowledge);
        assert_eq!(ui.scroll, [8, 16, 0]);
    }

    #[test]
    fn colon_commands_dispatch_read_grant_and_release() {
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        // :read <url>
        assert_eq!(type_and_enter(&mut ui, ":read http://127.0.0.1:8080/a.html"), Action::Read("http://127.0.0.1:8080/a.html".into()));
        assert!(ui.note.as_deref().unwrap_or("").starts_with("READING http://127.0.0.1:8080/a.html"), "note={:?}", ui.note);
        assert_eq!(ui.reader_url, "http://127.0.0.1:8080/a.html");
        assert_eq!(ui.view, View::Result, "请求发出前不切视图");
        // 无参数 / 多参数 → usage note，不产生动作
        for cmd in [":read", ":read   ", ":read a b"] {
            ui.note = None;
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert_eq!(ui.note.as_deref(), Some("USAGE: :read <http://url>"), "{cmd}");
        }
        // :grant web.read ≡ :grant web web.read
        assert_eq!(type_and_enter(&mut ui, ":grant web.read"), Action::Grant { rule: "web".into(), cap: "web.read".into() });
        assert_eq!(type_and_enter(&mut ui, ":grant web web.read"), Action::Grant { rule: "web".into(), cap: "web.read".into() });
        assert_eq!(type_and_enter(&mut ui, ":grant f-rule net.fetch"), Action::Grant { rule: "f-rule".into(), cap: "net.fetch".into() });
        for cmd in [":grant", ":grant a b c", ":grant nodot"] {
            ui.note = None;
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert_eq!(ui.note.as_deref(), Some("USAGE: :grant web.read  OR  :grant <rule> <cap>"), "{cmd}");
        }
        // :release <rule>
        assert_eq!(type_and_enter(&mut ui, ":release web"), Action::Release("web".into()));
        for cmd in [":release", ":release a b"] {
            ui.note = None;
            assert_eq!(type_and_enter(&mut ui, cmd), Action::None, "{cmd}");
            assert_eq!(ui.note.as_deref(), Some("USAGE: :release <rule>"), "{cmd}");
        }
        // 大写命令名同等识别
        assert_eq!(type_and_enter(&mut ui, ":READ http://h/x"), Action::Read("http://h/x".into()));
    }

    #[test]
    fn reader_view_pages_with_pgup_pgdn_home_end_and_esc_returns_to_result() {
        let font = crate::font::FontSet::embedded();
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        let raw = "中文标题\n\n".to_string() + &("这是第一段中文正文 mixed with ascii text. ".repeat(40) + "\n\n").repeat(12);
        ui.reader_loaded(&raw, "example.test", 0, font);
        assert_eq!(ui.view, View::Reader);
        assert!(ui.reader.pages > 2, "pages={}", ui.reader.pages);
        assert_eq!(ui.reader.page, 1);
        assert!(ui.note.is_none());
        // 状态行：view=reader + 当前页/总页/字数
        let line = ui.status_line();
        assert!(line.contains("view=reader "), "{line}");
        assert!(line.contains(&format!(" reader_page=1 reader_pages={} reader_chars={} reader_cjk=0 reader_links=0 reader_missing=0", ui.reader.pages, ui.reader.chars)), "{line}");
        // PgDn → 下一页；PgUp → 上一页且首页不越界
        assert_eq!(ui.handle_key(Key::PgDn), Action::None);
        assert_eq!(ui.reader.page, 2);
        assert!(ui.status_line().contains(" reader_page=2 "));
        assert_eq!(ui.handle_key(Key::End), Action::None);
        assert_eq!(ui.reader.page, ui.reader.pages);
        assert_eq!(ui.handle_key(Key::PgDn), Action::None);
        assert_eq!(ui.reader.page, ui.reader.pages, "末页 PgDn 不越界");
        assert_eq!(ui.handle_key(Key::Home), Action::None);
        assert_eq!(ui.reader.page, 1);
        assert_eq!(ui.handle_key(Key::PgUp), Action::None);
        assert_eq!(ui.reader.page, 1, "首页 PgUp 不越界");
        // 非 READER 视图 reader_cjk 归零（即使上一帧统计过）
        ui.reader_cjk = 7;
        assert!(ui.status_line().ends_with(" reader_cjk=7 reader_links=0 reader_missing=0"));
        ui.set_view(View::Result);
        ui.reader_cjk = 7;
        assert!(ui.status_line().ends_with(" reader_cjk=0 reader_links=0 reader_missing=0"), "{}", ui.status_line());
        // Esc 从 Reader 回 Result
        ui.set_view(View::Reader);
        assert_eq!(ui.handle_key(Key::Esc), Action::None);
        assert_eq!(ui.view, View::Result, "Esc 回 Result");
        // 失败保持当前视图、note 写入
        ui.reader_failed("READ DENIED - NO LEASE - TYPE :grant web.read");
        assert_eq!(ui.view, View::Result);
        assert!(ui.note.as_deref().unwrap_or("").contains("READ DENIED - NO LEASE"));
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
        assert!(d.manifest.is_empty());
        assert_eq!(d.experiences, 0);
        assert!(d.skills.is_empty());
        assert_eq!(d.skills_approved, 0);
        assert_eq!(d.manifest_total, 0);
        assert_eq!(d.manifest_available, 0);
        assert_eq!(d.ledger_rows, 0);
        assert_eq!(d.knowledge_total(), 0);
        assert_eq!(data_fingerprint(&d), data_fingerprint(&Data::default()));
    }

    #[test]
    fn tls_verify_20_maps_to_cert_untrusted_for_all_prefixes() {
        for p in ["READ", "ASK", "FOLLOW"] {
            for line in [
                "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=12 scheme=https",
                "NET_ERR reason=tls-verify-failed detail=verify=20 host=localhost ms=3 scheme=https",
                "NET_ERR reason=tls-verify-failed detail=verify=20 host=example.com ms=9 scheme=https",
            ] {
                assert_eq!(
                    failure_note_for(p, Some(4), line),
                    format!("{p} FAILED - TLS CERT UNTRUSTED"),
                    "line={line}"
                );
            }
            // 尾随换行/前后空白照常容忍
            assert_eq!(
                failure_note_for(p, Some(4), "  NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=1 scheme=https \n"),
                format!("{p} FAILED - TLS CERT UNTRUSTED")
            );
        }
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=1 scheme=https"),
            "READ FAILED - TLS CERT UNTRUSTED"
        );
    }

    #[test]
    fn tls_verify_10_maps_to_cert_expired() {
        let line = "NET_ERR reason=tls-verify-failed detail=verify=10 host=127.0.0.1 ms=7 scheme=https";
        assert_eq!(failure_note_for("READ", Some(4), line), "READ FAILED - TLS CERT EXPIRED");
        assert_eq!(failure_note_for("ASK", Some(4), line), "ASK FAILED - TLS CERT EXPIRED");
        assert_eq!(failure_note_for("FOLLOW", Some(4), line), "FOLLOW FAILED - TLS CERT EXPIRED");
        // 10 与 20 不串
        assert_ne!(
            failure_note_for("READ", Some(4), line),
            failure_note_for("READ", Some(4), "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=7 scheme=https")
        );
    }

    #[test]
    fn tls_verify_62_and_64_both_map_to_hostname_mismatch() {
        // 62 = DNS 主机名不符（set1_host）；64 = IP 字面量不符（set1_ip_asc）——对用户是同一类
        let dns = "NET_ERR reason=tls-verify-failed detail=verify=62 host=localhost ms=5 scheme=https";
        let ip = "NET_ERR reason=tls-verify-failed detail=verify=64 host=127.0.0.1 ms=5 scheme=https";
        for p in ["READ", "ASK", "FOLLOW"] {
            assert_eq!(failure_note_for(p, Some(4), dns), format!("{p} FAILED - TLS HOSTNAME MISMATCH"));
            assert_eq!(failure_note_for(p, Some(4), ip), format!("{p} FAILED - TLS HOSTNAME MISMATCH"));
        }
        assert_eq!(read_failure_note(Some(4), dns), "READ FAILED - TLS HOSTNAME MISMATCH");
        assert_eq!(read_failure_note(Some(4), ip), "READ FAILED - TLS HOSTNAME MISMATCH");
    }

    #[test]
    fn tls_verify_other_or_missing_code_maps_to_verify_failed() {
        for line in [
            "NET_ERR reason=tls-verify-failed detail=verify=2 host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=18 host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=19 host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=26 host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=0 host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=abc host=127.0.0.1 ms=4 scheme=https",
            "NET_ERR reason=tls-verify-failed detail=verify=-1 host=127.0.0.1 ms=4 scheme=https",
        ] {
            assert_eq!(
                failure_note_for("READ", Some(4), line),
                "READ FAILED - TLS VERIFY FAILED",
                "line={line}"
            );
        }
    }

    #[test]
    fn tls_handshake_failed_and_downgrade_map_to_fixed_notes() {
        for p in ["READ", "ASK", "FOLLOW"] {
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-handshake-failed host=127.0.0.1 port=18890 ms=4 scheme=https"),
                format!("{p} FAILED - TLS HANDSHAKE FAILED")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-downgrade host=- status=0 bytes=0 ms=4 scheme=https"),
                format!("{p} FAILED - TLS DOWNGRADE BLOCKED")
            );
            // 旧 slug 臂保留（不回归）
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-unsupported host=- status=0 bytes=0 ms=1"),
                format!("{p} FAILED - TLS UNSUPPORTED (HTTP ONLY)")
            );
        }
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=tls-handshake-failed host=127.0.0.1 port=1 ms=4 scheme=https"),
            "READ FAILED - TLS HANDSHAKE FAILED"
        );
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=tls-downgrade host=- status=0 bytes=0 ms=4 scheme=https"),
            "READ FAILED - TLS DOWNGRADE BLOCKED"
        );
    }

    #[test]
    fn no_search_endpoint_maps_to_actionable_hint() {
        let line = "NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=1 scheme=http";
        for p in ["READ", "ASK", "FOLLOW"] {
            assert_eq!(
                failure_note_for(p, Some(4), line),
                format!("{p} FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)")
            );
        }
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=1"),
            "READ FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)"
        );
        // 相关但不同的 slug 不走这条文案
        assert_eq!(
            failure_note_for("ASK", Some(4), "NET_ERR reason=bad-search-endpoint host=- status=0 bytes=0 ms=1 scheme=http"),
            "ASK FAILED - bad-search-endpoint"
        );
    }

    #[test]
    fn tls_notes_take_precedence_over_generic_slug_fallback() {
        // 通用兜底仍工作（未知 slug → `<P> FAILED - <slug>`），且不会被 TLS 分支误吞
        for slug in ["connect-failed", "timeout", "resolve-failed", "bad-url", "bad-response", "unsupported-encoding"] {
            let line = format!("NET_ERR reason={slug} host=127.0.0.1 status=0 bytes=0 ms=3 scheme=https");
            assert_eq!(failure_note_for("READ", Some(4), &line), format!("READ FAILED - {slug}"));
        }
        // verify 码只认 tls-verify-failed 的 detail（其它 slug 即使带 detail=verify=20 也不误判）
        assert_eq!(
            failure_note_for("READ", Some(4), "NET_ERR reason=bad-response detail=verify=20 host=127.0.0.1 status=0 bytes=0 ms=3 scheme=https"),
            "READ FAILED - bad-response"
        );
        // 退出码非 4（如被杀）但仍带 TLS slug：按 slug 文案，不按 exit-<n>
        assert_eq!(
            failure_note_for("ASK", Some(1), "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=1 scheme=https"),
            "ASK FAILED - TLS CERT UNTRUSTED"
        );
    }

    #[test]
    fn failure_note_prefixes_for_read_ask_follow() {
        // 无租约（rc=3 / NET_DENY / reason=no-lease）三种都映射到 <P> DENIED - NO LEASE
        for p in ["READ", "ASK", "FOLLOW"] {
            assert_eq!(
                failure_note_for(p, Some(3), "NET_DENY reason=no-lease cap=web.read rule=web actor=desktop"),
                format!("{p} DENIED - NO LEASE - TYPE :grant web.read")
            );
            assert_eq!(
                failure_note_for(p, Some(3), ""),
                format!("{p} DENIED - NO LEASE - TYPE :grant web.read")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=no-lease host=-"),
                format!("{p} DENIED - NO LEASE - TYPE :grant web.read")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-unsupported host=- status=0 bytes=0 ms=1"),
                format!("{p} FAILED - TLS UNSUPPORTED (HTTP ONLY)")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=no-search-endpoint host=- status=0 bytes=0 ms=1"),
                format!("{p} FAILED - NO SEARCH ENDPOINT (SET search_endpoint= IN /etc/aos/net.conf)")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=bad-search-endpoint host=- status=0 bytes=0 ms=1"),
                format!("{p} FAILED - bad-search-endpoint")
            );
            // 包 H2：TLS 失败 slug / verify 码文案
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-verify-failed detail=verify=20 host=127.0.0.1 ms=2 scheme=https"),
                format!("{p} FAILED - TLS CERT UNTRUSTED")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-verify-failed detail=verify=10 host=127.0.0.1 ms=2 scheme=https"),
                format!("{p} FAILED - TLS CERT EXPIRED")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-verify-failed detail=verify=62 host=localhost ms=2 scheme=https"),
                format!("{p} FAILED - TLS HOSTNAME MISMATCH")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-verify-failed detail=verify=64 host=127.0.0.1 ms=2 scheme=https"),
                format!("{p} FAILED - TLS HOSTNAME MISMATCH")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-verify-failed detail=verify=2 host=127.0.0.1 ms=2 scheme=https"),
                format!("{p} FAILED - TLS VERIFY FAILED")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-handshake-failed host=127.0.0.1 port=18890 ms=2 scheme=https"),
                format!("{p} FAILED - TLS HANDSHAKE FAILED")
            );
            assert_eq!(
                failure_note_for(p, Some(4), "NET_ERR reason=tls-downgrade host=- status=0 bytes=0 ms=2 scheme=https"),
                format!("{p} FAILED - TLS DOWNGRADE BLOCKED")
            );
            assert_eq!(failure_note_for(p, Some(1), "segfault"), format!("{p} FAILED - exit-1"));
            assert_eq!(failure_note_for(p, None, ""), format!("{p} FAILED - aos-net-missing"));
        }
        // 旧名 read_failure_note 保持 READ 前缀
        assert_eq!(
            read_failure_note(Some(4), "NET_ERR reason=connect-failed host=127.0.0.1 status=0 bytes=0 ms=1"),
            "READ FAILED - connect-failed"
        );
        assert_eq!(read_failure_note(None, ""), "READ FAILED - aos-net-missing");
    }

    #[test]
    fn ask_follow_find_command_parsing_and_notes() {
        let font = crate::font::FontSet::embedded();
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        // :ask 空 → usage；非空 → ASKING note + Action::Ask(trim 后原文)
        assert_eq!(type_and_enter(&mut ui, ":ask"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("USAGE: :ask <query>"));
        assert_eq!(type_and_enter(&mut ui, ":ask   "), Action::None);
        assert_eq!(ui.note.as_deref(), Some("USAGE: :ask <query>"));
        assert_eq!(type_and_enter(&mut ui, ":ask  查一下 夜航星图  "), Action::Ask("查一下 夜航星图".into()));
        assert_eq!(ui.note.as_deref(), Some("ASKING 查一下 夜航星图"));
        assert_eq!(ui.reader_url, "查一下 夜航星图");
        assert_eq!(type_and_enter(&mut ui, ":ASK hello world"), Action::Ask("hello world".into()));
        assert_eq!(ui.note.as_deref(), Some("ASKING hello world"));
        // :follow 解析：rest 非单 token → usage；非纯数字/0 → BAD INDEX；否则 Action::Follow(n)（不先改视图）
        assert_eq!(type_and_enter(&mut ui, ":follow"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("USAGE: :follow <n>"));
        assert_eq!(type_and_enter(&mut ui, ":follow 1 2"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("USAGE: :follow <n>"));
        assert_eq!(type_and_enter(&mut ui, ":follow abc"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("FOLLOW FAILED - BAD INDEX"));
        assert_eq!(type_and_enter(&mut ui, ":follow 0"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("FOLLOW FAILED - BAD INDEX"));
        assert_eq!(type_and_enter(&mut ui, ":follow -3"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("FOLLOW FAILED - BAD INDEX"));
        assert_eq!(type_and_enter(&mut ui, ":follow 12"), Action::Follow(12));
        assert_eq!(ui.view, View::Result, ":follow 不先改视图");
        // :find：非 READER / 空 needle / page==0 → Action::None 且不写 note
        ui.note = None;
        assert_eq!(type_and_enter(&mut ui, ":find X"), Action::None);
        assert!(ui.note.is_none(), "非 READER 视图 :find 不处理");
        assert_eq!(type_and_enter(&mut ui, ":find"), Action::None);
        // 进入 READER：3 页文档，第二页含 NEEDLE（大小写不敏感）
        let lpp = crate::reader::geom(1024, 768, font).lines_per_page;
        let mut parts: Vec<String> = Vec::new();
        for i in 1..=(lpp * 3) {
            if i == lpp + 2 {
                parts.push(format!("row{i:03} needle-Marker here"));
            } else {
                parts.push(format!("row{i:03} plain text"));
            }
        }
        let raw = parts.join("\n");
        ui.reader_loaded(&raw, "example.test", 5, font);
        assert_eq!(ui.view, View::Reader);
        assert_eq!(ui.reader_links, 5);
        assert!(ui.status_line().contains(" reader_links=5 reader_missing=0"), "{}", ui.status_line());
        ui.note = None;
        // 空 needle → 无动作无 note
        assert_eq!(type_and_enter(&mut ui, ":find"), Action::None);
        assert!(ui.note.is_none());
        // 未命中
        assert_eq!(type_and_enter(&mut ui, ":find zzz-nope"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("FIND NOT FOUND"));
        assert_eq!(ui.reader.page, 1);
        // 命中第 2 页（ASCII 大小写不敏感）；原地处理返回 None
        assert_eq!(type_and_enter(&mut ui, ":find needle-marker"), Action::None);
        assert_eq!(ui.reader.page, 2);
        let want_note = format!("FIND FOUND - PAGE 2/{}", ui.reader.pages);
        assert_eq!(ui.note.as_deref(), Some(want_note.as_str()));
        // 从当前页（2）再找第 1 页内容 → 不回绕 → NOT FOUND
        assert_eq!(type_and_enter(&mut ui, ":find row001"), Action::None);
        assert_eq!(ui.note.as_deref(), Some("FIND NOT FOUND"));
        assert_eq!(ui.reader.page, 2);
        // 非 READER 视图 status 的 links/missing 归零
        ui.set_view(View::Result);
        assert!(ui.status_line().ends_with(" reader_links=0 reader_missing=0"), "{}", ui.status_line());
    }

    #[test]
    fn reader_loaded_passes_links_and_missing_through() {
        let font = crate::font::FontSet::embedded();
        let mut ui = UiState::new(1024, 768, Data::default(), 1700000000);
        ui.reader_loaded("标题\n\n渲染 正文", "example.test", 7, font);
        assert_eq!(ui.reader_links, 7);
        assert_eq!(ui.reader.missing, 0);
        assert!(ui.status_line().contains(" reader_links=7 reader_missing=0"));
        ui.reader_loaded("标题\n\n體 字", "example.test", 0, font);
        assert_eq!(ui.reader_links, 0);
        assert_eq!(ui.reader.missing, 1);
        assert!(ui.status_line().contains(" reader_links=0 reader_missing=1"), "{}", ui.status_line());
    }
}
