//! Headless agent 后端：不依赖显示栈、不依赖 LLM 的状态内核。
//!
//! 语义来自 `baseline/aos_baseline.c`（IPC + WillPatch + 账本 + 白名单 +
//! 重启恢复），落回 Rust 基线。此路径**不**创建 `Display`/`ListeningSocket`，
//! **不**写终端配色、壁纸、空闲通知——这些都是显示/会话副作用
//! （证据：`main.rs:53-86` 的显示路径）。
//!
//! 主循环用 calloop 的周期定时器排空 IPC，模式与
//! `backend/drm.rs:616-633` 一致，但状态类型换成轻量的 [`HeadlessState`]。
//!
//! **A/B 启动判据由本模块拥有**：headless 内核成功进入主循环 = 当前槽位
//! `confirm_booted()`。判据不能再往上放（agentd 健康检查时 OS 早已起来），
//! 也不能往下放（显示后端初始化失败不应算 OS 启动成功）。
//! 判据逻辑拆成 `begin_boot()` / `confirm_boot()` 两个纯函数式入口，
//! 使 `run()` 与单测走完全相同的路径，而 `run()` 本身保持无限循环不进入测试。

use std::time::Duration;

use aos_ipc::{IpcServer, SlotStore, WillStore};
#[cfg(test)]
use aos_ipc::SlotId;
// 直连 calloop 0.14（与 smithay 0.7 reexport 同版本、同一 crate）：
// headless-only 二进制不依赖 smithay，避免把 gbm/libseat/libinput 等图形库
// 拖进严格链静态镜像；显示后端仍由 smithay reexport 提供同一套类型。
use calloop::timer::{TimeoutAction, Timer};
use calloop::EventLoop;
use tracing::{info, warn};

/// IPC 轮询节拍。headless 没有渲染帧，用固定节拍驱动请求处理。
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Headless 状态内核：只有 IPC 服务、槽位状态机与意志账本，不含任何 Smithay 显示类型。
pub struct HeadlessState {
    /// Unix socket 服务端
    pub ipc: IpcServer,
    /// A/B 槽位状态机；内部持有唯一的 `WillStore`，generation 不会分叉
    pub slots: SlotStore,
    /// 知识/心智投影落点（`$XDG_STATE_HOME/aos`，默认 `~/.local/state/aos`）。
    ///
    /// 意志账本在 `/var/lib/aos`（P5 冻结项），知识投影写在用户状态目录：
    /// 两者职责不同——账本是权威，投影是给 agent 读的快照。
    pub state_dir: std::path::PathBuf,
}

impl HeadlessState {
    /// 绑定 IPC 并从状态目录恢复槽位 + 意志状态。
    ///
    /// 目录由 `SlotStore::open_default()` 决定：`/var/lib/aos`，可用
    /// `AOS_WILL_DIR` 覆盖。`WillStore` 直接复用槽位状态机内部的那一个实例，
    /// 避免两个实例各自记账导致 generation 分叉。
    pub fn new(socket_path: impl AsRef<std::path::Path>) -> anyhow::Result<Self> {
        let ipc = IpcServer::bind(socket_path)?;
        let slots = SlotStore::open_default()?;
        Ok(Self {
            ipc,
            slots,
            state_dir: knowledge_state_dir(),
        })
    }

    /// 只读意志状态（IPC 网关查询用）
    pub fn will(&self) -> &WillStore {
        self.slots.will()
    }

    /// 可变意志状态（IPC 网关 patch / rollback 用）
    pub fn will_mut(&mut self) -> &mut WillStore {
        self.slots.will_mut()
    }
}

/// 知识/心智投影目录：`$XDG_STATE_HOME/aos`，回退 `~/.local/state/aos`。
///
/// 直接复用 `aos_ipc::mind::knowledge_state_dir()`，保证与 `aos-agent-chat`、
/// `aos-agentd` 读的是同一个目录。刻意与意志账本目录（`/var/lib/aos`）分开：
/// 账本是系统级权威、P5 冻结项（root:root 0750），用户级 unit 读不了。
pub fn knowledge_state_dir() -> std::path::PathBuf {
    aos_ipc::mind::knowledge_state_dir()
}

/// 把当前系统状态投影成陈述性知识 `mind/current.json`。
///
/// 这是 `mind/current.json` 的写入点（读方是 `aos_ipc::mind::KnowledgeStore::load`）：
/// 不投影时 agent 只能走 `with_will_fallback` 的兜底快照，`config` 除 theme 外
/// 全为空。投影失败只记日志——投影是「更好的知识」，不是启动前置条件。
pub fn project_mind(state: &HeadlessState) {
    let observed_at = rfc3339_now();
    match aos_ipc::mind::project_mind(&state.state_dir, state.will(), &observed_at) {
        Ok(mind) => info!(
            generation = mind.generation,
            theme = %mind.config.theme,
            path = %state.state_dir.join(aos_ipc::mind::MIND_FILE).display(),
            "心智快照已投影"
        ),
        Err(error) => warn!(%error, "心智快照投影失败（agent 将回落到账本兜底）"),
    }
}

/// 当前 UTC 时间，秒级 RFC3339（如 `2026-12-18T07:12:07Z`）。
///
/// 与 `aos-agentd/src/store.rs:196` 同格式；这里用 std 实现，避免为一行时间
/// 给 aos-comp 引入 chrono 依赖。
fn rfc3339_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    rfc3339(secs)
}

/// epoch 秒 → `YYYY-MM-DDTHH:MM:SSZ`（Howard Hinnant 的 civil_from_days）
fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// 启动判据前半段：在事件循环建立之前调用。
///
/// 1. 若上一槽位处于 pending 且尝试次数超过阈值，切槽并复用 `WillStore::rollback`；
/// 2. 记录本次启动尝试（attempts+1、phase 回 Pending）。
/// 这样即使随后事件循环注册失败，本次未确认尝试仍留在账本里。
pub fn begin_boot(state: &mut HeadlessState) -> anyhow::Result<()> {
    if !state.slots.initialized() {
        // 尚无槽位状态（例如首次开发调试的干净环境）：不伪造 A/B 事件
        return Ok(());
    }
    if state.slots.should_switch()? {
        let transition = state.slots.switch_and_rollback()?;
        warn!(
            from = %transition.from,
            to = %transition.to,
            rollback_target = transition.rollback_target,
            "前一槽位启动未被确认且超过尝试阈值，切换到备用槽"
        );
    }
    state.slots.note_boot()?;
    Ok(())
}

/// 启动判据后半段：主循环已经建立并注册定时器，确认当前槽位启动成功。
pub fn confirm_boot(state: &mut HeadlessState) -> anyhow::Result<()> {
    if !state.slots.initialized() {
        return Ok(());
    }
    state.slots.confirm_booted()?;
    Ok(())
}

/// 启动 headless 主循环。调用方不应再创建 Wayland `Display`。
pub fn run(mut state: HeadlessState) -> anyhow::Result<()> {
    begin_boot(&mut state)?;

    let mut event_loop: EventLoop<'static, HeadlessState> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    handle
        .insert_source(
            Timer::from_duration(POLL_INTERVAL),
            |_: std::time::Instant, _: &mut (), state: &mut HeadlessState| {
                crate::ipc_bridge_headless::poll_headless(state);
                TimeoutAction::ToDuration(POLL_INTERVAL)
            },
        )
        .map_err(|_| anyhow::anyhow!("注册 headless IPC 定时器失败"))?;

    // 到这里为止没有任何显示栈依赖：主循环可建立即视为 OS 启动成功
    confirm_boot(&mut state)?;

    // 陈述性知识投影：让 agent 在无 LLM 时也能读到完整系统快照
    project_mind(&state);

    // 槽位未初始化时（例如干净的开发环境）不能让日志把主循环拦下来
    let slot_label = state
        .slots
        .active()
        .map(|slot| slot.as_str().to_string())
        .unwrap_or_else(|_| "uninitialized".to_string());
    info!(
        socket = %state.ipc.path().display(),
        slot = %slot_label,
        generation = state.will().generation(),
        "headless agent 内核进入主循环（无显示栈、无 LLM）"
    );
    loop {
        event_loop.dispatch(None, &mut state)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aos_ipc::{slot_ledger, SlotPhase, socket_path_in};
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    fn test_dir(tag: &str) -> PathBuf {
        let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aos-headless-slot-test-{}-{tag}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn state_with_initialized_slots(dir: &PathBuf) -> HeadlessState {
        let mut slots = SlotStore::open(dir).expect("打开槽位状态");
        slots.initialize().expect("初始化槽位");
        HeadlessState {
            ipc: IpcServer::bind(socket_path_in(dir)).expect("绑定 IPC"),
            slots,
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
        }
    }

    #[test]
    fn headless_boot_confirms_pending_slot_and_records_system_ledger() {
        let dir = test_dir("confirm");
        let mut state = state_with_initialized_slots(&dir);
        assert_eq!(
            state.slots.state().unwrap().record(SlotId::A).phase,
            SlotPhase::Pending
        );

        begin_boot(&mut state).expect("启动前半段成功");
        let record = state.slots.state().unwrap().record(SlotId::A).clone();
        assert_eq!(record.phase, SlotPhase::Pending, "未确认前仍是 pending");
        assert_eq!(record.attempts, 2, "初始化计 1 次，本次启动再计 1 次");

        confirm_boot(&mut state).expect("主循环建立，确认成功");
        let record = state.slots.state().unwrap().record(SlotId::A).clone();
        assert_eq!(record.phase, SlotPhase::Booted);
        assert_eq!(record.attempts, 0);
        assert_eq!(record.booted_generation, state.will().generation());

        let entries = slot_ledger(&dir).expect("读取账本");
        assert!(
            entries
                .iter()
                .any(|e| e.actor == "system" && e.path == "slot.a.phase" && e.new == json!("booted")),
            "账本必须有 actor=system 的槽位确认记录: {entries:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_boot_switches_slot_when_previous_attempts_exceed_threshold() {
        let dir = test_dir("switch");
        let mut state = state_with_initialized_slots(&dir);
        // 模拟前 3 次启动都没确认成功
        for _ in 0..3 {
            state.slots.note_boot().expect("记失败尝试");
        }
        assert!(state.slots.should_switch().unwrap());

        begin_boot(&mut state).expect("启动时切槽");
        assert_eq!(state.slots.active().unwrap(), SlotId::B, "应切到备用槽");
        confirm_boot(&mut state).expect("备用槽启动确认");

        let persisted = aos_ipc::read_slot_state(&dir).unwrap().unwrap();
        assert_eq!(persisted.active, SlotId::B);
        assert_eq!(persisted.record(SlotId::B).phase, SlotPhase::Booted);
        let entries = slot_ledger(&dir).unwrap();
        assert!(
            entries.iter().any(|e| e.path == "slot.active"
                && e.old == json!("a")
                && e.new == json!("b")),
            "切槽必须写进账本: {entries:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn boot_hooks_are_noop_when_slots_not_initialized() {
        let dir = test_dir("uninit");
        let mut state = HeadlessState {
            ipc: IpcServer::bind(socket_path_in(&dir)).unwrap(),
            slots: SlotStore::open(&dir).unwrap(),
            // 投影落点指向测试临时目录，避免污染真实用户状态目录
            state_dir: dir.join("mind-state"),
        };
        begin_boot(&mut state).expect("未初始化不报错");
        confirm_boot(&mut state).expect("未初始化不报错");
        assert!(!dir.join("slot.json").exists(), "不得凭空造槽位状态");
        let _ = fs::remove_dir_all(&dir);
    }
}
