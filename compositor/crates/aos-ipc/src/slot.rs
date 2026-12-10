//! OS 侧 A/B 启动槽位状态机（generation 对齐回滚）。
//!
//! 固件报告 `deliverables/software-company/aos-firmware-track-2026-12-09.md` §4.1 的结论：
//! T480 的 16 MB flash 装不下两份 BIOS region（CBFS 已占 9 MB），A/B 只能做在 OS 侧；
//! 固件只需提供掉电不丢的启动选择变量（EDK2 payload + SMMSTORE）。本模块就是 OS 侧那一半。
//!
//! **本状态机是体系无关的**：它不假设 bootc / ostree / 任何既有安装器或引导管理器存在。
//! 唯一对引导层的接口要求是「提供一个掉电不丢、且不依赖 rootfs 的持久启动选择变量」——
//! 新架构里由自编译 OS 的引导链提供（参照固件报告 §4.1 的 EDK2 + SMMSTORE 方案）。
//! 上层只需在启动时读出 `aos.slot` / `aos.generation` 并调用本模块的 API。
//!
//! 约定内核 cmdline：`aos.slot=a|b`、`aos.generation=N`。
//!
//! 契约：
//! - 槽位状态持久化在 `<state-dir>/slot.json`（temp + rename 原子写，与 `state.toml` 同目录）；
//! - **每一次状态变化都先写 `will.jsonl`**（`actor="system"`，`WillStore::system_event`），
//!   再写 `slot.json`，最后更新内存 —— 与 `will.rs` 的 WAL 顺序一致，崩溃后账本可追溯；
//! - generation 一律由 `WillStore` 分配，单调递增。回滚复用 `WillStore::rollback`，
//!   它取账本里目标 generation 的最后一次 `theme.package` 值，**再追加一条新 mutation**，
//!   所以回滚之后 generation 仍然比回滚前大，不会另造一套计数。
//!
//! 状态目录默认是 `/var/lib/aos`：这是 AOS 自编译体系里系统状态的权威落点，
//! 与 `aos-update` 的 STATE_FILE 一致；可用 `AOS_WILL_DIR` 覆盖以便测试。

use std::env;
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::will::{read_ledger, DEFAULT_STATE_DIR, WillError, WillMutation, WillStore};

/// 槽位状态文件名；与 `will.jsonl` / `state.toml` 同目录
pub const SLOT_FILE: &str = "slot.json";
/// 状态目录环境变量（与 agentd / setup 一致）
pub const ENV_STATE_DIR: &str = "AOS_WILL_DIR";
/// 未确认启动的默认容忍次数；超过后下次启动切到另一槽
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
/// 初始槽位
pub const INITIAL_SLOT: SlotId = SlotId::A;
const SCHEMA_VERSION: u32 = 1;

/// A/B 两个启动槽位
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotId {
    /// 初始槽位
    A,
    /// 备用槽位
    B,
}

impl SlotId {
    /// 内核 cmdline 使用的稳定小写名
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
        }
    }

    /// 解析 `a` / `b`；其他值返回 `None`
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "a" => Some(Self::A),
            "b" => Some(Self::B),
            _ => None,
        }
    }

    /// 另一个槽位
    pub const fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

impl fmt::Display for SlotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 槽位当前阶段：`Pending` = 已启动但尚未确认成功，`Booted` = 已确认
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotPhase {
    /// 等 agent 确认；累计尝试次数超过阈值即判失败
    Pending,
    /// 本槽启动已确认成功
    Booted,
}

/// 单个槽位的运行态
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotRecord {
    /// 槽位标识（冗余存一份，便于人工审计 `slot.json`）
    pub slot: SlotId,
    /// 该槽最后一次确认成功时的 will generation
    pub booted_generation: u64,
    /// 本次启动尝试次数；确认成功后清零
    pub attempts: u32,
    /// 阶段
    pub phase: SlotPhase,
}

/// 两个槽位的完整持久化状态
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotState {
    /// schema 版本
    pub version: u32,
    /// 下次启动应选择的槽位
    pub active: SlotId,
    /// 槽位 a
    pub a: SlotRecord,
    /// 槽位 b
    pub b: SlotRecord,
}

impl SlotState {
    /// 首次初始化后的状态：a 为活动槽且已计一次启动尝试；两槽的共同基线
    /// generation 都是 `generation`，因此第一次切换就有明确的回滚目标。
    fn initial(generation: u64) -> Self {
        Self {
            version: SCHEMA_VERSION,
            active: INITIAL_SLOT,
            a: SlotRecord {
                slot: SlotId::A,
                booted_generation: generation,
                attempts: 1,
                phase: SlotPhase::Pending,
            },
            b: SlotRecord {
                slot: SlotId::B,
                booted_generation: generation,
                attempts: 0,
                phase: SlotPhase::Pending,
            },
        }
    }

    /// 取槽位记录
    pub fn record(&self, slot: SlotId) -> &SlotRecord {
        match slot {
            SlotId::A => &self.a,
            SlotId::B => &self.b,
        }
    }

    /// 可变取槽位记录
    pub fn record_mut(&mut self, slot: SlotId) -> &mut SlotRecord {
        match slot {
            SlotId::A => &mut self.a,
            SlotId::B => &mut self.b,
        }
    }
}

/// 一次切换的完整结果，便于调用方记录日志 / 通知 agent
/// （内含 `WillMutation`/`serde_json::Value`，只能派生 `PartialEq`，没有 `Eq`）
#[derive(Debug, Clone, PartialEq)]
pub struct SlotTransition {
    /// 切换本身对应的账本条目
    pub mutation: WillMutation,
    /// 切换前活动槽
    pub from: SlotId,
    /// 切换后活动槽
    pub to: SlotId,
    /// 回滚目标 generation（取目标槽最后一次确认成功的值）
    pub rollback_target: u64,
    /// 实际执行的 will 回滚条目；目标无有效主题值时为 `None`
    pub rollback: Option<WillMutation>,
}

/// 槽位操作失败原因
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotError {
    /// 还没有初始化槽位状态
    Uninitialized,
    /// 磁盘 I/O 失败
    Io(String),
    /// will 账本操作失败
    Will(WillError),
}

impl fmt::Display for SlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uninitialized => write!(f, "slot state is not initialized"),
            Self::Io(message) => write!(f, "io error: {message}"),
            Self::Will(error) => write!(f, "will error: {error}"),
        }
    }
}

impl Error for SlotError {}

impl From<io::Error> for SlotError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<WillError> for SlotError {
    fn from(error: WillError) -> Self {
        Self::Will(error)
    }
}

/// 解析环境变量得到状态目录；未设置时用 `/var/lib/aos`
pub fn state_dir() -> PathBuf {
    match env::var_os(ENV_STATE_DIR) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(DEFAULT_STATE_DIR),
    }
}

/// 构造内核 cmdline 片段；首次启动用 `aos.slot=a aos.generation=1`
pub fn boot_cmdline(slot: SlotId, generation: u64) -> String {
    format!("aos.slot={} aos.generation={generation}", slot.as_str())
}

/// 给引导配置的 `options` 行追加槽位参数；已存在同名参数时先剥离，保证幂等。
///
/// 只识别 `options ` 前缀，不绑定 BLS / grub / 其他具体格式，也不依赖任何既有安装器。
pub fn append_cmdline(conf: &str, args: &str) -> String {
    let mut out = String::with_capacity(conf.len() + args.len());
    for line in conf.lines() {
        if let Some(rest) = line.strip_prefix("options ") {
            let kept: Vec<&str> = rest
                .split_whitespace()
                .filter(|tok| !tok.starts_with("aos.slot=") && !tok.starts_with("aos.generation="))
                .collect();
            out.push_str("options ");
            if !kept.is_empty() {
                out.push_str(&kept.join(" "));
                out.push(' ');
            }
            out.push_str(args);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// 槽位状态机：内部持有 `WillStore`，保证账本 generation 权威唯一。
pub struct SlotStore {
    state_dir: PathBuf,
    will: WillStore,
    state: Option<SlotState>,
    max_attempts: u32,
}

impl SlotStore {
    /// 打开指定状态目录；槽位文件不存在时不自动写盘，由 `initialize()` 显式初始化。
    pub fn open(dir: impl AsRef<Path>) -> io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        let will = WillStore::open(&dir)?;
        let path = dir.join(SLOT_FILE);
        let state = match File::open(&path) {
            Ok(file) => {
                let text = io::read_to_string(file)?;
                Some(serde_json::from_str::<SlotState>(&text).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} 格式损坏: {error}", path.display()),
                    )
                })?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self {
            state_dir: dir,
            will,
            state,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
        })
    }

    /// 用 `state_dir()`（可被 `AOS_WILL_DIR` 覆盖）打开
    pub fn open_default() -> io::Result<Self> {
        Self::open(state_dir())
    }

    /// 打开并在未初始化时初始化；首次启动与 agent 启动都可用这个便捷入口。
    pub fn open_or_initialize(dir: impl AsRef<Path>) -> Result<Self, SlotError> {
        let mut store = Self::open(dir)?;
        if !store.initialized() {
            store.initialize()?;
        }
        Ok(store)
    }

    /// 是否已初始化
    pub fn initialized(&self) -> bool {
        self.state.is_some()
    }

    /// 当前槽位状态（未初始化返回 `None`）
    pub fn state(&self) -> Option<&SlotState> {
        self.state.as_ref()
    }

    /// 只读访问 will store（generation 的权威来源）
    pub fn will(&self) -> &WillStore {
        &self.will
    }

    /// 可变访问 will store（agent 的主题 patch 走这里，generation 不会分叉）
    pub fn will_mut(&mut self) -> &mut WillStore {
        &mut self.will
    }

    /// 状态目录
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// 测试用：调整失败容忍次数（生产保持 `DEFAULT_MAX_ATTEMPTS`）
    pub fn set_max_attempts(&mut self, max: u32) {
        self.max_attempts = max.max(1);
    }

    /// 当前活动槽
    pub fn active(&self) -> Result<SlotId, SlotError> {
        self.state
            .as_ref()
            .map(|state| state.active)
            .ok_or(SlotError::Uninitialized)
    }

    /// 当前应写入内核 cmdline 的片段（generation 取 will 的权威值）
    pub fn cmdline(&self) -> Result<String, SlotError> {
        let slot = self.active()?;
        Ok(boot_cmdline(slot, self.will.generation()))
    }

    /// 首次初始化：活动槽 = a，两槽基线 generation 取当前 will generation。
    /// 重复调用返回 `SlotError::Uninitialized` 之外的幂等结果（不再写第二份初始状态）。
    pub fn initialize(&mut self) -> Result<WillMutation, SlotError> {
        if let Some(state) = &self.state {
            // 已初始化：不重复建状态，但仍返回一条可审计事件所需的 generation
            return Ok(self.will.system_event(
                "slot.active",
                Value::String(state.active.as_str().into()),
                Value::String(state.active.as_str().into()),
                "slot already initialized; no state change",
            )?);
        }
        let generation = self.will.generation();
        let mutation = self.will.system_event(
            "slot.active",
            Value::String(String::new()),
            Value::String(INITIAL_SLOT.as_str().into()),
            &format!("initialize A/B slots at generation {}", generation + 1),
        )?;
        let mut state = SlotState::initial(mutation.generation);
        state.a.booted_generation = mutation.generation;
        state.b.booted_generation = mutation.generation;
        self.persist(&state)?;
        self.state = Some(state);
        Ok(mutation)
    }

    /// 本次启动记为一次尝试：attempts+1、阶段回 `Pending`。
    /// agent 在确认服务可用之前必须保持 `Pending`，确认后调用 `confirm_booted()`。
    pub fn note_boot(&mut self) -> Result<WillMutation, SlotError> {
        let slot = self.active()?;
        let before = self.state.as_ref().unwrap().record(slot).attempts;
        let after = before.saturating_add(1);
        let mutation = self.will.system_event(
            &format!("slot.{}.attempts", slot.as_str()),
            Value::from(before),
            Value::from(after),
            &format!("boot attempt {after} on slot {slot}"),
        )?;
        let mut state = self.state.take().unwrap();
        let record = state.record_mut(slot);
        record.attempts = after;
        record.phase = SlotPhase::Pending;
        self.persist(&state)?;
        self.state = Some(state);
        Ok(mutation)
    }

    /// 启动成功确认：阶段置 `Booted`、尝试清零、记录确认时的 will generation。
    pub fn confirm_booted(&mut self) -> Result<WillMutation, SlotError> {
        let slot = self.active()?;
        let state = self.state.as_ref().unwrap();
        let record = state.record(slot);
        if record.phase == SlotPhase::Booted && record.attempts == 0 {
            // 幂等：重复确认不再追加账本行
            return Ok(self.will.snapshot(&format!("slot {slot} already confirmed"))?);
        }
        let generation = self.will.generation();
        let mutation = self.will.system_event(
            &format!("slot.{}.phase", slot.as_str()),
            Value::String("pending".into()),
            Value::String("booted".into()),
            &format!("slot {slot} confirmed at generation {generation}"),
        )?;
        let mut state = self.state.take().unwrap();
        let record = state.record_mut(slot);
        record.phase = SlotPhase::Booted;
        record.attempts = 0;
        record.booted_generation = mutation.generation;
        self.persist(&state)?;
        self.state = Some(state);
        Ok(mutation)
    }

    /// 未确认启动次数是否已达阈值；调用方应在下次 `note_boot()` 之前检查。
    pub fn should_switch(&self) -> Result<bool, SlotError> {
        let slot = self.active()?;
        let state = self.state.as_ref().unwrap();
        let record = state.record(slot);
        Ok(record.phase == SlotPhase::Pending && record.attempts >= self.max_attempts)
    }

    /// 切到另一槽，并把 will 状态回滚到目标槽最后一次确认成功的 generation。
    ///
    /// 顺序：先记切换事件（WAL），再 `WillStore::rollback`（同样 append-only），最后原子写
    /// `slot.json`。因此整个切换过程中 generation 严格递增，账本顺序即真实事件顺序。
    pub fn switch_and_rollback(&mut self) -> Result<SlotTransition, SlotError> {
        let from = self.active()?;
        let to = from.other();
        let state = self.state.as_ref().unwrap();
        let target = state.record(to).booted_generation;
        let reason = format!(
            "boot on slot {from} unconfirmed after {} attempts; switch to {to}, rollback target generation {target}",
            state.record(from).attempts
        );

        let mutation = self.will.system_event(
            "slot.active",
            Value::String(from.as_str().into()),
            Value::String(to.as_str().into()),
            &reason,
        )?;

        // 目标槽没有确认过的 generation（target=0）或账本里没有可回滚的主题值时，
        // 只切槽不回滚；这是降级路径，仍记在账本 reason 里。
        let rollback = if target == 0 || target >= mutation.generation {
            None
        } else {
            match self.will.rollback(target) {
                Ok(entry) => Some(entry),
                Err(WillError::UnknownGeneration(_)) => None,
                Err(error) => return Err(SlotError::Will(error)),
            }
        };

        let mut state = self.state.take().unwrap();
        state.active = to;
        let record = state.record_mut(to);
        record.attempts = 0;
        record.phase = SlotPhase::Pending;
        self.persist(&state)?;
        self.state = Some(state);

        Ok(SlotTransition {
            mutation,
            from,
            to,
            rollback_target: target,
            rollback,
        })
    }

    /// 原子写 `slot.json`；先 fsync 文件，rename 后再 fsync 目录项
    fn persist(&self, state: &SlotState) -> io::Result<()> {
        let path = self.state_dir.join(SLOT_FILE);
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(state)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &path)?;
        if let Ok(dir) = File::open(&self.state_dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    }
}

/// 读取槽位状态文件（未初始化返回 `None`）；审计工具可直接用
pub fn read_slot_state(dir: impl AsRef<Path>) -> io::Result<Option<SlotState>> {
    let path = dir.as_ref().join(SLOT_FILE);
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidData, format!("slot.json 格式损坏: {error}"))
        })?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 账本里所有 `actor="system"` 且路径以 `slot.` 开头的条目（审计用）
pub fn slot_ledger(dir: impl AsRef<Path>) -> io::Result<Vec<WillMutation>> {
    let all = read_ledger(&dir.as_ref().join(crate::will::LEDGER_FILE))?;
    Ok(all
        .into_iter()
        .filter(|entry| entry.actor == "system" && entry.path.starts_with("slot."))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("aos-slot-test-{}-{tag}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn ledger_generations(dir: &Path) -> Vec<u64> {
        read_ledger(&dir.join(crate::will::LEDGER_FILE))
            .unwrap()
            .into_iter()
            .map(|entry| entry.generation)
            .collect()
    }

    #[test]
    fn initialize_writes_slot_a_and_system_ledger() {
        let dir = temp_dir("init");
        let mut store = SlotStore::open(&dir).expect("打开");
        assert!(!store.initialized());
        store.initialize().expect("初始化");

        assert_eq!(store.active().unwrap(), SlotId::A);
        assert_eq!(store.will().generation(), 1);
        assert_eq!(store.cmdline().unwrap(), "aos.slot=a aos.generation=1");
        let state = read_slot_state(&dir).unwrap().expect("slot.json 已落盘");
        assert_eq!(state.active, SlotId::A);
        assert_eq!(state.a.booted_generation, 1);
        assert_eq!(state.b.booted_generation, 1);

        let entries = slot_ledger(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].actor, "system");
        assert_eq!(entries[0].path, "slot.active");
        assert!(entries[0].reason.contains("generation 1"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unconfirmed_boots_switch_slot_and_roll_back_generation() {
        let dir = temp_dir("switch");
        let mut store = SlotStore::open(&dir).expect("打开");
        // 给账本一个真实的主题值，rollback 才有目标
        store
            .will_mut()
            .patch(
                "theme.package",
                "agent",
                Value::String("Nord".into()),
                "before A/B test",
            )
            .expect("patch");
        store.initialize().expect("初始化");
        for _ in 0..DEFAULT_MAX_ATTEMPTS {
            store.note_boot().expect("记一次启动尝试");
        }
        assert!(store.should_switch().unwrap(), "超过阈值应切换");

        let before = store.will().generation();
        let transition = store.switch_and_rollback().expect("切换");
        assert_eq!(transition.from, SlotId::A);
        assert_eq!(transition.to, SlotId::B);
        assert_eq!(transition.rollback_target, 2, "目标槽基线是初始化时的 generation");
        assert!(transition.rollback.is_some(), "应实际执行 WillStore::rollback");
        assert_eq!(transition.rollback.as_ref().unwrap().new, Value::String("Nord".into()));
        assert_eq!(store.active().unwrap(), SlotId::B);
        assert!(store.will().generation() > before, "回滚后 generation 仍单调递增");
        assert!(!store.should_switch().unwrap(), "新槽 attempts 已清零");

        // 重启恢复：活动槽与generation 都要从磁盘回来
        let reopened = SlotStore::open(&dir).expect("重启后打开");
        assert_eq!(reopened.active().unwrap(), SlotId::B);
        assert_eq!(reopened.will().generation(), store.will().generation());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirm_booted_resets_attempts_and_records_generation() {
        let dir = temp_dir("confirm");
        let mut store = SlotStore::open(&dir).expect("打开");
        store.initialize().expect("初始化");
        store.note_boot().expect("启动尝试");
        assert!(!store.should_switch().unwrap());
        store.confirm_booted().expect("确认成功");

        let state = read_slot_state(&dir).unwrap().unwrap();
        assert_eq!(state.a.phase, SlotPhase::Booted);
        assert_eq!(state.a.attempts, 0);
        assert_eq!(state.a.booted_generation, store.will().generation());
        assert!(!store.should_switch().unwrap());
        let entries = slot_ledger(&dir).unwrap();
        assert!(entries.iter().any(|e| e.path == "slot.a.phase" && e.new == Value::String("booted".into())));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generation_is_strictly_increasing_and_ledger_is_traceable() {
        let dir = temp_dir("monotonic");
        let mut store = SlotStore::open(&dir).expect("打开");
        store
            .will_mut()
            .patch("theme.package", "agent", Value::String("Nord".into()), "seed")
            .expect("patch");
        store.initialize().expect("初始化");
        store.note_boot().expect("启动");
        store.confirm_booted().expect("确认");
        store.set_max_attempts(1);
        store.note_boot().expect("再次启动");
        store.switch_and_rollback().expect("切换");

        let generations = ledger_generations(&dir);
        assert!(generations.len() >= 6);
        for pair in generations.windows(2) {
            assert!(pair[1] > pair[0], "generation 必须严格递增: {generations:?}");
        }
        let entries = slot_ledger(&dir).unwrap();
        assert!(entries.len() >= 5, "每次槽位变化都要有 actor=system 的账本行");
        assert!(entries.iter().all(|e| e.actor == "system"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn operations_before_initialization_are_rejected() {
        let dir = temp_dir("uninit");
        let mut store = SlotStore::open(&dir).expect("打开");
        assert!(matches!(store.note_boot(), Err(SlotError::Uninitialized)));
        assert!(matches!(store.confirm_booted(), Err(SlotError::Uninitialized)));
        assert!(matches!(store.switch_and_rollback(), Err(SlotError::Uninitialized)));
        assert!(!dir.join(SLOT_FILE).exists(), "被拒操作不得写槽位文件");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_cmdline_is_idempotent() {
        let conf = "title AOS\nlinux /vmlinuz\noptions root=UUID=x quiet\n";
        let once = append_cmdline(conf, &boot_cmdline(SlotId::A, 1));
        let twice = append_cmdline(&once, &boot_cmdline(SlotId::B, 9));
        assert_eq!(twice.matches("aos.slot=").count(), 1);
        assert!(twice.contains("options root=UUID=x quiet aos.slot=b aos.generation=9"));
        assert!(twice.contains("linux /vmlinuz"));
    }

    #[test]
    fn slot_id_parse_and_other() {
        assert_eq!(SlotId::parse("a"), Some(SlotId::A));
        assert_eq!(SlotId::parse("b"), Some(SlotId::B));
        assert_eq!(SlotId::parse("c"), None);
        assert_eq!(SlotId::A.other(), SlotId::B);
        assert_eq!(SlotId::B.other(), SlotId::A);
    }
}
