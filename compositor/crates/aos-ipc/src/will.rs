//! 意志状态与账本：headless agent 的持久化内核。
//!
//! 语义对齐 `baseline/aos_baseline.c`（`load_state` / `write_state_atomic` /
//! `append_ledger` / `handle_line`），但把 C 的字符串协议换成强类型 Rust。
//!
//! 落盘契约（与 C 原型一致，见 `baseline/aos_baseline.c:29-31`）：
//! - `<state-dir>/state.toml`：单一意图文档，temp + rename 原子写；
//! - `<state-dir>/will.jsonl`：append-only 账本，每条 append 后 fsync；
//! - generation = 账本已提交条目数（C 原型 `aos_baseline.c:154-164`）。
//!
//! 生产落点必须是 `/var/lib/aos`，不是 `~/.local/state/aos`：自编译底座没有
//! Fedora bootc 的 `/home -> /var/home` 软链（`installer/core/src/fstab.rs:6-12`），
//! 而 `aos-update/main.rs:25` 的 STATE_FILE 已使用 `/var/lib/aos`。
//!
//! 当前只实现 `theme.package` 段；`WillPath` 的强类型枚举就是可塑层设计文档
//! §3.3（`aos-malleable-layer-deep-dive-2026-12-09.md:390`）要求的白名单边界，
//! 扩展其他段时只需新增枚举变体与 `apply_to_state` 分支，网关无需改动。

use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 生产环境意志状态目录（依据见模块文档）
pub const DEFAULT_STATE_DIR: &str = "/var/lib/aos";
/// 单一意图文档文件名
pub const STATE_FILE: &str = "state.toml";
/// append-only 账本文件名
pub const LEDGER_FILE: &str = "will.jsonl";
/// C 原型 `VAL_MAX`（`baseline/aos_baseline.c:54`）
const MAX_VALUE_LEN: usize = 512;
/// schema 版本；将来扩展 `WillState` 字段时用于迁移
const SCHEMA_VERSION: u32 = 1;

/// 可写路径白名单：当前仅 `theme.package`。
///
/// 强类型而非裸字符串：任何 `/usr`、内核参数、systemd 服务字段都无法构造，
/// 从编译期满足基线原型的「agent 永不写 /usr」约束（原型 `aos_baseline.c:257-264`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WillPath {
    /// 主题包名，对应 `state.toml` 的 `theme.package`
    #[serde(rename = "theme.package")]
    ThemePackage,
}

impl WillPath {
    /// 当前唯一允许写入的点分路径
    pub const THEME_PACKAGE: &'static str = "theme.package";

    /// 解析点分路径；不在白名单内返回 `None`
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            Self::THEME_PACKAGE => Some(Self::ThemePackage),
            _ => None,
        }
    }

    /// 稳定字符串形式，用于账本与事件
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThemePackage => Self::THEME_PACKAGE,
        }
    }
}

/// 单一意图文档的强类型映射（当前只含 `theme.package` 段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WillState {
    /// schema 版本，迁移用
    #[serde(default = "default_schema_version")]
    pub version: u32,
    /// 当前主题包名
    #[serde(default)]
    pub theme_package: String,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for WillState {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            theme_package: String::new(),
        }
    }
}

/// 一条意志变更；每行 `will.jsonl` 即一条，字段与 C 原型保持兼容。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WillMutation {
    /// 提交后的 generation（= 账本条目序号，从 1 开始）
    pub generation: u64,
    /// 发起者（用户 / agent 会话标识）
    pub actor: String,
    /// 点分路径；快照用空字符串
    pub path: String,
    /// 变更前的值
    #[serde(default)]
    pub old: Value,
    /// 变更后的值
    #[serde(default)]
    pub new: Value,
    /// 自然语言理由，可审计
    #[serde(default)]
    pub reason: String,
    /// `WillSnapshot` 的标签；普通 patch 为空，序列化时省略
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// 意志操作失败原因
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WillError {
    /// 路径不在白名单内
    PathNotAllowed(String),
    /// 新值非法（空串或超长）
    InvalidValue(String),
    /// 回滚目标不在账本中
    UnknownGeneration(u64),
    /// 磁盘 I/O 失败
    Io(String),
}

impl fmt::Display for WillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PathNotAllowed(path) => write!(f, "path not allowed: {path}"),
            Self::InvalidValue(reason) => write!(f, "invalid value: {reason}"),
            Self::UnknownGeneration(gen) => write!(f, "unknown generation: {gen}"),
            Self::Io(message) => write!(f, "io error: {message}"),
        }
    }
}

impl Error for WillError {}

impl From<io::Error> for WillError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// 意志状态机：内存权威 + 账本持久化。
///
/// 写入顺序遵循设计文档 §3.4.1 的 WAL 语义（`:404`）：先 append 账本并 fsync，
/// 再原子写 `state.toml`，最后更新内存权威字段。崩溃后按账本重放可恢复状态。
pub struct WillStore {
    state_dir: PathBuf,
    state: WillState,
    generation: u64,
}

impl WillStore {
    /// 打开状态目录，从 `state.toml` + `will.jsonl` 恢复权威状态。
    ///
    /// generation 取账本非空行数（与 C 原型一致）；值优先取账本最后一次
    /// `theme.package` patch，账本无记录时才回退到 `state.toml`——账本是 WAL，
    /// 是崩溃恢复的权威来源（设计文档 §3.4.1:404）。
    pub fn open(state_dir: impl AsRef<Path>) -> io::Result<Self> {
        let state_dir = state_dir.as_ref().to_path_buf();
        fs::create_dir_all(&state_dir)?;

        let ledger_path = state_dir.join(LEDGER_FILE);
        let mut generation = 0u64;
        let mut ledger_value: Option<String> = None;
        if let Ok(file) = File::open(&ledger_path) {
            for line in BufReader::new(file).lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                generation += 1;
                if let Ok(mutation) = serde_json::from_str::<WillMutation>(&line) {
                    if mutation.path == WillPath::THEME_PACKAGE {
                        if let Some(value) = mutation.new.as_str() {
                            ledger_value = Some(value.to_string());
                        }
                    }
                }
            }
        }

        let mut state = load_state_doc(&state_dir.join(STATE_FILE)).unwrap_or_default();
        if let Some(value) = ledger_value {
            state.theme_package = value;
        }

        Ok(Self {
            state_dir,
            state,
            generation,
        })
    }

    /// 使用生产默认目录 `/var/lib/aos` 打开
    pub fn open_default() -> io::Result<Self> {
        Self::open(DEFAULT_STATE_DIR)
    }

    /// 当前权威状态
    pub fn state(&self) -> &WillState {
        &self.state
    }

    /// 当前 generation（账本已提交条目数）
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 状态目录
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// 提交一次点分路径 patch；返回落盘的账本条目。
    ///
    /// 白名单外的路径、空值、超长值直接拒绝，不产生任何磁盘写入——
    /// 对齐 C 原型 `aos_baseline.c:257-264` 的 allowlist 行为。
    pub fn patch(
        &mut self,
        path: &str,
        actor: &str,
        new: Value,
        reason: &str,
    ) -> Result<WillMutation, WillError> {
        let will_path = WillPath::parse(path)
            .ok_or_else(|| WillError::PathNotAllowed(path.to_string()))?;
        let value = new
            .as_str()
            .filter(|value| !value.is_empty() && value.len() <= MAX_VALUE_LEN)
            .ok_or_else(|| WillError::InvalidValue("theme.package 需为 1..=512 字节字符串".into()))?;

        let old = match will_path {
            WillPath::ThemePackage => Value::String(self.state.theme_package.clone()),
        };
        let mutation = WillMutation {
            generation: self.generation + 1,
            actor: actor.to_string(),
            path: will_path.as_str().to_string(),
            old,
            new: Value::String(value.to_string()),
            reason: reason.to_string(),
            label: String::new(),
        };

        // WAL：账本先落盘并 fsync，再投影到 state.toml
        append_ledger(&self.state_dir.join(LEDGER_FILE), &mutation)?;

        let mut next = self.state.clone();
        apply_to_state(&mut next, will_path, value);
        write_state_atomic(&self.state_dir.join(STATE_FILE), &next)?;

        self.state = next;
        self.generation = mutation.generation;
        Ok(mutation)
    }

    /// 追加一条 `actor="system"` 的内部事件；只记账本，不改单一意图文档。
    ///
    /// 供槽位状态机等内部子系统复用同一条 WAL：`generation` 仍由本 store 权威分配，
    /// 因此任何子系统写账本都不会让 generation 回退或分叉。`path` 用点分命名空间
    /// （如 `slot.active`）与用户可写的 `theme.package` 区分；这里不经过
    /// `WillPath` 白名单，因为调用方是系统而不是 agent。
    pub fn system_event(
        &mut self,
        path: &str,
        old: Value,
        new: Value,
        reason: &str,
    ) -> Result<WillMutation, WillError> {
        let mutation = WillMutation {
            generation: self.generation + 1,
            actor: "system".to_string(),
            path: path.to_string(),
            old,
            new,
            reason: reason.to_string(),
            label: String::new(),
        };
        append_ledger(&self.state_dir.join(LEDGER_FILE), &mutation)?;
        self.generation = mutation.generation;
        Ok(mutation)
    }

    /// 打一帧快照标签；记入账本但不改变意图文档。
    pub fn snapshot(&mut self, label: &str) -> Result<WillMutation, WillError> {
        let mutation = WillMutation {
            generation: self.generation + 1,
            actor: "system".to_string(),
            path: String::new(),
            old: Value::Null,
            new: Value::Null,
            reason: format!("snapshot: {label}"),
            label: label.to_string(),
        };
        append_ledger(&self.state_dir.join(LEDGER_FILE), &mutation)?;
        self.generation = mutation.generation;
        Ok(mutation)
    }

    /// 回滚到指定 generation：取账本中 <= 目标 generation 的最后一次
    /// `theme.package` 值作为新值，并作为一条新 mutation 追加（账本永不删改）。
    pub fn rollback(&mut self, to_generation: u64) -> Result<WillMutation, WillError> {
        if to_generation == 0 || to_generation > self.generation {
            return Err(WillError::UnknownGeneration(to_generation));
        }
        let target = last_value_at_or_before(&self.state_dir.join(LEDGER_FILE), to_generation)?
            .ok_or(WillError::UnknownGeneration(to_generation))?;

        let mutation = WillMutation {
            generation: self.generation + 1,
            actor: "system".to_string(),
            path: WillPath::THEME_PACKAGE.to_string(),
            old: Value::String(self.state.theme_package.clone()),
            new: Value::String(target.clone()),
            reason: format!("rollback to generation {to_generation}"),
            label: String::new(),
        };
        append_ledger(&self.state_dir.join(LEDGER_FILE), &mutation)?;

        let mut next = self.state.clone();
        apply_to_state(&mut next, WillPath::ThemePackage, &target);
        write_state_atomic(&self.state_dir.join(STATE_FILE), &next)?;

        self.state = next;
        self.generation = mutation.generation;
        Ok(mutation)
    }

    /// 订阅时补发的快照数据
    pub fn snapshot_event_payload(&self) -> (u64, String) {
        (self.generation, self.state.theme_package.clone())
    }
}

/// 把点分路径的新值应用到状态；扩展字段时在此增加分支
fn apply_to_state(state: &mut WillState, path: WillPath, value: &str) {
    match path {
        WillPath::ThemePackage => state.theme_package = value.to_string(),
    }
}

/// 读 `state.toml` 中的 `theme.package`；格式与 C 原型 `write_state_atomic` 一致
fn load_state_doc(path: &Path) -> io::Result<WillState> {
    let text = fs::read_to_string(path)?;
    let mut state = WillState::default();
    for line in text.lines() {
        let line = line.trim();
        let Some(value) = line.strip_prefix("theme.package") else {
            continue;
        };
        let value = value.trim_start();
        let Some(value) = value.strip_prefix('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if !value.is_empty() {
            state.theme_package = unescape_toml_string(value);
        }
    }
    Ok(state)
}

/// 解析 TOML 基本字符串中的 `\\` 与 `\"`，避免账本值含引号时读回不一致
fn unescape_toml_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// TOML 写盘时的转义；与 `unescape_toml_string` 成对
fn escape_toml_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// temp + rename 原子写单一意图文档（C 原型 `aos_baseline.c:167-184`）
fn write_state_atomic(path: &Path, state: &WillState) -> io::Result<()> {
    let tmp = path.with_extension("toml.tmp");
    let mut file = File::create(&tmp)?;
    writeln!(file, "# AOS will state (intent document)")?;
    writeln!(file, "version = {}", state.version)?;
    writeln!(
        file,
        "theme.package = \"{}\"",
        escape_toml_string(&state.theme_package)
    )?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    // 目录项也落盘，避免 rename 后掉电丢失
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// append-only 账本写入 + fsync（C 原型 `aos_baseline.c:186-217`）
fn append_ledger(path: &Path, mutation: &WillMutation) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let line = serde_json::to_string(mutation)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    writeln!(file, "{line}")?;
    file.sync_all()
}

/// 读取整本账本；文件不存在返回空 Vec，损坏行跳过。
///
/// 供经验归纳器（`aos-agentd::distill`）与审计工具复用，避免各自重复解析 JSONL。
pub fn read_ledger(path: &Path) -> io::Result<Vec<WillMutation>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut mutations = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(mutation) = serde_json::from_str::<WillMutation>(&line) {
            mutations.push(mutation);
        }
    }
    Ok(mutations)
}

/// 取 <= generation 的最后一次 theme.package 值（回滚用）
fn last_value_at_or_before(path: &Path, generation: u64) -> io::Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut found = None;
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(mutation) = serde_json::from_str::<WillMutation>(&line) else {
            continue;
        };
        if mutation.generation > generation {
            break;
        }
        if mutation.path == WillPath::THEME_PACKAGE {
            if let Some(value) = mutation.new.as_str() {
                found = Some(value.to_string());
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    /// 每个测试用独立目录，避免并行测试互相污染
    fn temp_state_dir(tag: &str) -> PathBuf {
        let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aos-will-test-{}-{tag}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn read_ledger(dir: &Path) -> Vec<WillMutation> {
        let text = fs::read_to_string(dir.join(LEDGER_FILE)).unwrap_or_default();
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str::<WillMutation>(line).expect("账本行合法 JSON"))
            .collect()
    }

    #[test]
    fn patch_persists_to_ledger_and_state_toml() {
        let dir = temp_state_dir("patch");
        let mut store = WillStore::open(&dir).expect("打开状态");
        assert_eq!(store.generation(), 0);

        let mutation = store
            .patch(
                "theme.package",
                "agent",
                Value::String("Tokyo Night".into()),
                "user requested",
            )
            .expect("合法 patch 成功");

        assert_eq!(mutation.generation, 1);
        assert_eq!(mutation.actor, "agent");
        assert_eq!(mutation.path, WillPath::THEME_PACKAGE);
        assert_eq!(mutation.reason, "user requested");
        assert_eq!(store.generation(), 1);
        assert_eq!(store.state().theme_package, "Tokyo Night");

        let state_text = fs::read_to_string(dir.join(STATE_FILE)).expect("state.toml 已落盘");
        assert!(
            state_text.contains("theme.package = \"Tokyo Night\""),
            "state.toml 内容: {state_text}"
        );
        let ledger = read_ledger(&dir);
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].new, Value::String("Tokyo Night".into()));
        assert_eq!(ledger[0].old, Value::String(String::new()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generation_and_value_survive_restart() {
        let dir = temp_state_dir("restart");
        {
            let mut store = WillStore::open(&dir).expect("首次打开");
            for value in ["Nord", "Dracula"] {
                store
                    .patch(
                        "theme.package",
                        "agent",
                        Value::String(value.into()),
                        "switch",
                    )
                    .expect("patch 成功");
            }
        }
        // 完全重新打开，模拟进程重启
        let store = WillStore::open(&dir).expect("重启后打开");
        assert_eq!(store.generation(), 2, "generation 必须从账本恢复");
        assert_eq!(store.state().theme_package, "Dracula");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn illegal_paths_and_values_are_rejected_without_writes() {
        let dir = temp_state_dir("allowlist");
        let mut store = WillStore::open(&dir).expect("打开状态");
        for path in ["/usr/bin/evil", "kernel.cmdline", "service.systemd", "theme.other"] {
            let error = store
                .patch(path, "agent", Value::String("bad".into()), "must be rejected")
                .expect_err("白名单外路径必须被拒");
            assert!(
                matches!(error, WillError::PathNotAllowed(_)),
                "实际错误: {error}"
            );
        }
        let empty = store
            .patch(
                "theme.package",
                "agent",
                Value::String(String::new()),
                "empty",
            )
            .expect_err("空值必须被拒");
        assert!(matches!(empty, WillError::InvalidValue(_)));

        assert_eq!(store.generation(), 0);
        assert!(!dir.join(LEDGER_FILE).exists(), "拒绝时不得写账本");
        assert!(!dir.join(STATE_FILE).exists(), "拒绝时不得写 state.toml");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_restores_value_and_appends_ledger() {
        let dir = temp_state_dir("rollback");
        let mut store = WillStore::open(&dir).expect("打开状态");
        for value in ["Nord", "Dracula"] {
            store
                .patch(
                    "theme.package",
                    "agent",
                    Value::String(value.into()),
                    "switch",
                )
                .expect("patch 成功");
        }
        let mutation = store.rollback(1).expect("回滚到 generation 1");
        assert_eq!(mutation.generation, 3, "回滚本身也记一条账");
        assert_eq!(mutation.new, Value::String("Nord".into()));
        assert_eq!(store.state().theme_package, "Nord");
        assert_eq!(read_ledger(&dir).len(), 3, "账本 append-only，不删旧行");

        store.rollback(99).expect_err("未来 generation 必须被拒");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_labels_are_recorded_without_changing_state() {
        let dir = temp_state_dir("snapshot");
        let mut store = WillStore::open(&dir).expect("打开状态");
        store
            .patch(
                "theme.package",
                "agent",
                Value::String("Nord".into()),
                "switch",
            )
            .expect("patch 成功");
        let mutation = store.snapshot("before-upgrade").expect("快照成功");
        assert_eq!(mutation.generation, 2);
        assert_eq!(mutation.label, "before-upgrade");
        assert_eq!(store.state().theme_package, "Nord", "快照不改意图");
        let _ = fs::remove_dir_all(&dir);
    }
}
