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

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
/// 心智快照的周期重投影间隔（真实运行态数据要动：uptime / 负载 / 内存 / 磁盘）
const MIND_REFRESH: Duration = Duration::from_secs(5);
/// 权威账本 `aos-core` 的默认 socket（`aos-core.service --socket /run/aos/aos-core.sock`）
pub const CORE_SOCKET_DEFAULT: &str = "/run/aos/aos-core.sock";
/// 与 aos-core 单次请求的读写超时
const CORE_TIMEOUT: Duration = Duration::from_secs(2);

/// Headless 状态内核：只有 IPC 服务、槽位状态机与意志账本，不含任何 Smithay 显示类型。
pub struct HeadlessState {
    /// Unix socket 服务端
    pub ipc: IpcServer,
    /// A/B 槽位状态机；内部持有唯一的 `WillStore`，generation 不会分叉
    pub slots: SlotStore,
    /// 知识/心智投影落点（默认 `/var/lib/aos`，见 `aos_ipc::mind::knowledge_dir`）。
    ///
    /// 与 agent-chat 读知识库同一口径；投影失败时 agent 回退到账本兜底。
    pub state_dir: std::path::PathBuf,
    /// `aos-core` 权威账本接入点。Some 时 `WillPatch`/`WillRollback` **必须**经
    /// core 落账（它持有 v2 哈希链与唯一写权）；None 表示无 core 的独立环境
    /// （Rust 单测 / L3 小环境），才允许本地 `WillStore` 写账本。
    pub core_socket: Option<PathBuf>,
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
        let core_socket = core_socket_path();
        if let Some(path) = &core_socket {
            info!(
                socket = %path.display(),
                "权威账本走 aos-core（WillPatch/WillRollback 经其落账，本地 WillStore 只读兜底）"
            );
        }
        Ok(Self {
            ipc,
            slots,
            state_dir: knowledge_state_dir(),
            core_socket,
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

/// 解析 `aos-core` socket：显式 `AOS_CORE_SOCKET` 优先（强制 core 模式，不可达
/// 即 fail-closed 报错，绝不回退本地写账本）；否则默认路径存在才启用。
pub fn core_socket_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("AOS_CORE_SOCKET") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    let default = PathBuf::from(CORE_SOCKET_DEFAULT);
    default.exists().then_some(default)
}

/// 知识/心智投影目录：与 `aos-agent-chat` 读知识库同一口径（`/var/lib/aos`，
/// `AOS_KNOWLEDGE_DIR` 可覆盖；开发机无 `/var/lib/aos` 时退回 `$XDG_STATE_HOME/aos`）。
pub fn knowledge_state_dir() -> std::path::PathBuf {
    aos_ipc::mind::knowledge_dir()
}

/// 权威意志快照（generation + theme.package）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WillSnapshot {
    /// 账本代数（下一代会 +1）
    pub generation: u64,
    /// 当前主题包名（意图文档唯一可写字段）
    pub theme_package: String,
}

/// 从 `aos-core` 取权威快照；core 不可达或无 core 时回退本地 `WillStore`（只读）。
pub fn will_snapshot(state: &HeadlessState) -> WillSnapshot {
    if let Some(socket) = state.core_socket.as_deref() {
        match core_will_get(socket) {
            Ok(snapshot) => return snapshot,
            Err(error) => warn!(%error, "查询 aos-core 快照失败，回退本地账本读取"),
        }
    }
    let will = state.will();
    WillSnapshot {
        generation: will.generation(),
        theme_package: will.state().theme_package.clone(),
    }
}

/// 把当前系统状态投影成陈述性知识 `mind/current.json`。
///
/// 这是 `mind/current.json` 的写入点（读方是 `aos_ipc::mind::KnowledgeStore::load`）：
/// generation / theme 取权威账本（core 在场时来自 core，否则本地 WillStore），
/// 运行态（主机/内核/内存/磁盘/服务/技能/目标/计划…）来自真实 `/proc`+`statvfs`+运行目录。
/// 投影失败只记日志——投影是「更好的知识」，不是启动前置条件。
pub fn project_mind(state: &HeadlessState) {
    let observed_at = rfc3339_now();
    let snapshot = will_snapshot(state);
    let system = collect_system_view(&state.state_dir);
    match aos_ipc::mind::project_mind_snapshot(
        &state.state_dir,
        &snapshot.theme_package,
        snapshot.generation,
        &observed_at,
        system,
    ) {
        Ok(mind) => info!(
            generation = mind.generation,
            theme = %mind.config.theme,
            system = %mind.system_summary(),
            path = %state.state_dir.join(aos_ipc::mind::MIND_FILE).display(),
            "心智快照已投影"
        ),
        Err(error) => warn!(%error, "心智快照投影失败（agent 将回落到账本兜底）"),
    }
}

// ------------------------------ aos-core 行协议客户端 -----------------------
//
// 协议（`build/agent-core/aos_core.c`，TAB 分隔、`\n` 结尾）：
//   WillGet\n                                → Event|WillSnapshot|<gen>|theme.package|<theme>\n
//   WillPatch\t<id>\t<actor>\t<path>\t<new>\t<reason>\n
//                                            → Event|WillApplied|<id>|<ok 0/1>|<gen>|<err>\n
//   WillRollback\t<id>\t<to_generation>\n     → Event|WillApplied|<id>|<ok 0/1>|<gen>|<err>\n
// 单次短连接：连上 → 发一行 → 读直到期望的 Event 行 → 关闭。

fn core_read_event(socket: &Path, line: &str, expect_prefix: &str) -> Result<String, String> {
    if line.contains('\n') || line.contains('\r') {
        return Err("请求行含换行".to_string());
    }
    let mut stream =
        UnixStream::connect(socket).map_err(|error| format!("连接 {} 失败：{error}", socket.display()))?;
    let _ = stream.set_read_timeout(Some(CORE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CORE_TIMEOUT));
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|error| format!("写 aos-core 失败：{error}"))?;
    let mut reader = BufReader::new(stream);
    for _ in 0..8 {
        let mut buf = String::new();
        let n = reader
            .read_line(&mut buf)
            .map_err(|error| format!("读 aos-core 失败：{error}"))?;
        if n == 0 {
            return Err("aos-core 关闭连接（无响应）".to_string());
        }
        let line = buf.trim_end_matches(['\r', '\n']);
        if line.starts_with(expect_prefix) {
            return Ok(line.to_string());
        }
    }
    Err(format!("aos-core 未返回 {expect_prefix}"))
}

/// `WillGet` → 权威快照
pub fn core_will_get(socket: &Path) -> Result<WillSnapshot, String> {
    let line = core_read_event(socket, "WillGet", "Event|WillSnapshot|")?;
    parse_core_snapshot(&line)
}

/// `WillPatch` → (ok, generation, error)
pub fn core_will_patch(
    socket: &Path,
    request_id: u64,
    actor: &str,
    path: &str,
    new: &str,
    reason: &str,
) -> Result<(bool, u64, String), String> {
    for (name, value) in [("actor", actor), ("path", path), ("new", new), ("reason", reason)] {
        if value.contains('\t') || value.contains('\n') || value.contains('\r') {
            return Err(format!("{name} 含非法控制字符"));
        }
    }
    let line = format!("WillPatch\tagent-{request_id}\t{actor}\t{path}\t{new}\t{reason}");
    let reply = core_read_event(socket, &line, "Event|WillApplied|")?;
    parse_core_applied(&reply)
}

/// `WillRollback` → (ok, generation, error)
pub fn core_will_rollback(
    socket: &Path,
    request_id: u64,
    to_generation: u64,
) -> Result<(bool, u64, String), String> {
    let line = format!("WillRollback\tagent-{request_id}\t{to_generation}");
    let reply = core_read_event(socket, &line, "Event|WillApplied|")?;
    parse_core_applied(&reply)
}

fn parse_core_snapshot(line: &str) -> Result<WillSnapshot, String> {
    if !line.starts_with("Event|WillSnapshot|") {
        return Err(format!("aos-core 快照响应格式异常: {line}"));
    }
    let mut parts = line.splitn(5, '|');
    let _kind = parts.next();
    let _event = parts.next();
    let generation = parts
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| format!("aos-core 快照 generation 非法: {line}"))?;
    let _path = parts.next();
    let theme_package = parts.next().unwrap_or("").to_string();
    Ok(WillSnapshot {
        generation,
        theme_package,
    })
}

fn parse_core_applied(line: &str) -> Result<(bool, u64, String), String> {
    if !line.starts_with("Event|WillApplied|") {
        return Err(format!("aos-core 回执格式异常: {line}"));
    }
    let mut parts = line.splitn(6, '|');
    let _kind = parts.next();
    let _event = parts.next();
    let _id = parts.next();
    let ok = parts.next().unwrap_or("0");
    let generation = parts
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let error = parts.next().unwrap_or("").to_string();
    Ok((ok == "1", generation, error))
}

// ------------------------------ 真实运行态采集 ------------------------------

/// 读数行片段：去首尾空白，失败返回空串
fn read_trim(path: &str) -> String {
    std::fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

/// 解析 `/proc/meminfo` → (总量 MiB, 可用 MiB)。`MemAvailable` 缺失时回退 `MemFree`。
pub fn parse_meminfo_mb(text: &str) -> (u64, u64) {
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    let mut free_kb = 0u64;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let key = fields.next().unwrap_or("");
        let value = fields.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        match key {
            "MemTotal:" => total_kb = value,
            "MemAvailable:" => avail_kb = value,
            "MemFree:" => free_kb = value,
            _ => {}
        }
    }
    if avail_kb == 0 {
        avail_kb = free_kb;
    }
    (total_kb / 1024, avail_kb / 1024)
}

/// 解析 `/proc/uptime` 首字段（秒）
pub fn parse_uptime_s(text: &str) -> u64 {
    text.split_whitespace()
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value as u64)
        .unwrap_or(0)
}

/// 解析 `/proc/loadavg` 首字段（1 分钟平均负载，保留原文）
pub fn parse_load1(text: &str) -> String {
    text.split_whitespace().next().unwrap_or("").to_string()
}

/// 解析 `/proc/cpuinfo` 的 processor 行数
pub fn parse_cpu_count(text: &str) -> u32 {
    text.lines()
        .filter(|line| line.trim_start().starts_with("processor"))
        .count() as u32
}

/// 解析 `opencode-engine.json` 的 `"model"` 字段
pub fn parse_engine_model(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| {
            value
                .get("model")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// 识别正在运行的 AOS 常驻件（按 `/proc/*/cmdline` 的 argv[0] 基名）
fn running_services() -> Vec<String> {
    const KNOWN: &[&str] = &[
        "aos-comp-headless",
        "aos-agent-chat",
        "aos-strict-inference",
        "aos-goald",
        "aos-desktop",
        "aos-tui",
    ];
    let mut found: Vec<&'static str> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str().filter(|s| s.bytes().all(|b| b.is_ascii_digit())) else {
                continue;
            };
            let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let first = raw.split(|byte| *byte == 0).next().unwrap_or_default();
            let first = String::from_utf8_lossy(first);
            let base = first.rsplit('/').next().unwrap_or("");
            if let Some(known) = KNOWN.iter().find(|known| **known == base) {
                if !found.contains(known) {
                    found.push(known);
                }
            }
        }
    }
    // 固定顺序输出，保证投影确定性
    KNOWN
        .iter()
        .filter(|known| found.contains(known))
        .map(|known| known.to_string())
        .collect()
}

/// 统计文件非空行数
fn count_lines(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .map(|text| text.lines().filter(|line| !line.trim().is_empty()).count() as u32)
        .unwrap_or(0)
}

/// 从知识/运行目录采集真实运行态（全部只读，失败字段保持默认/0）
pub fn collect_system_view(state_dir: &Path) -> aos_ipc::mind::SystemView {
    let mut view = aos_ipc::mind::SystemView::default();
    view.hostname = read_trim("/proc/sys/kernel/hostname");
    view.kernel = read_trim("/proc/sys/kernel/osrelease");
    view.uptime_s = parse_uptime_s(&read_trim("/proc/uptime"));
    view.load1 = parse_load1(&read_trim("/proc/loadavg"));
    view.cpus = parse_cpu_count(&read_trim("/proc/cpuinfo"));
    let (mem_total_mb, mem_avail_mb) = parse_meminfo_mb(&read_trim("/proc/meminfo"));
    view.mem_total_mb = mem_total_mb;
    view.mem_avail_mb = mem_avail_mb;
    if let Ok(stat) = rustix::fs::statvfs("/") {
        let unit = if stat.f_frsize > 0 { stat.f_frsize } else { stat.f_bsize };
        let total = stat.f_blocks.saturating_mul(unit);
        let avail = stat.f_bavail.saturating_mul(unit);
        view.disk_total_mb = total / (1024 * 1024);
        view.disk_avail_mb = avail / (1024 * 1024);
        view.disk_used_pct = if total > 0 {
            ((total.saturating_sub(avail)).saturating_mul(100) / total) as u8
        } else {
            0
        };
    }
    if let Ok(entries) = std::fs::read_dir("/proc") {
        view.procs = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .map(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
                    .unwrap_or(false)
            })
            .count() as u32;
    }
    view.model = parse_engine_model(&read_trim("/etc/aos/opencode-engine.json"));
    view.services = running_services();

    // 知识/运行目录计数（与桌面状态同源）
    let knowledge = aos_ipc::mind::KnowledgeStore::load(state_dir);
    view.experiences = knowledge.experiences.len() as u32;
    view.skills_active = knowledge
        .skills
        .iter()
        .filter(|skill| skill.status == aos_ipc::mind::SkillStatus::Active)
        .count() as u32;
    view.skills_draft = knowledge
        .skills
        .iter()
        .filter(|skill| skill.status != aos_ipc::mind::SkillStatus::Active)
        .count() as u32;
    view.goals = count_lines(&state_dir.join("goal/rules.jsonl"));
    view.plans = std::fs::read_dir(state_dir.join("plan"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().extension().map(|ext| ext == "plan").unwrap_or(false))
                .count() as u32
        })
        .unwrap_or(0);
    if let Ok(text) = std::fs::read_to_string(state_dir.join("goal/caps/manifest.jsonl")) {
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            view.caps_total += 1;
            if serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .and_then(|value| value.get("available").and_then(serde_json::Value::as_u64))
                .unwrap_or(0)
                == 1
            {
                view.caps_avail += 1;
            }
        }
    }
    view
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
    // 槽位状态机的确认/切换会写 `slot.*` 账本行（Rust 行格式，无 v2 哈希链）。
    // 生产环境权威账本由 aos-core 写（core_socket=Some），本地不得往同一本账
    // 追加异构行，否则 `aos-tools ledger-verify` 的哈希链校验会断——因此只在
    // 无 core 的独立环境跑槽位启动判据。
    if state.core_socket.is_none() {
        begin_boot(&mut state)?;
    }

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
    // 运行态会动（uptime / 负载 / 内存 / 磁盘 / 服务），每 MIND_REFRESH 秒重投影一次
    let mut last_mind = Instant::now();
    handle
        .insert_source(
            Timer::from_duration(MIND_REFRESH),
            move |_: std::time::Instant, _: &mut (), state: &mut HeadlessState| {
                if last_mind.elapsed() >= MIND_REFRESH {
                    project_mind(state);
                    last_mind = Instant::now();
                }
                TimeoutAction::ToDuration(MIND_REFRESH)
            },
        )
        .map_err(|_| anyhow::anyhow!("注册 headless 心智重投影定时器失败"))?;

    // 到这里为止没有任何显示栈依赖：主循环可建立即视为 OS 启动成功
    if state.core_socket.is_none() {
        confirm_boot(&mut state)?;
    }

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
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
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
            // 单测无 aos-core：走本地 WillStore 路径
            core_socket: None,
        };
        begin_boot(&mut state).expect("未初始化不报错");
        confirm_boot(&mut state).expect("未初始化不报错");
        assert!(!dir.join("slot.json").exists(), "不得凭空造槽位状态");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn proc_and_engine_parsers_extract_real_metrics() {
        let meminfo = "MemTotal:       16105092 kB\nMemFree:         1000000 kB\nMemAvailable:   15264872 kB\n";
        assert_eq!(parse_meminfo_mb(meminfo), (15727, 14907));
        // MemAvailable 缺失时回退 MemFree
        assert_eq!(parse_meminfo_mb("MemTotal: 2048 kB\nMemFree: 1024 kB\n"), (2, 1));
        assert_eq!(parse_uptime_s("41565.53 123.4\n"), 41565);
        assert_eq!(parse_uptime_s("garbage"), 0);
        assert_eq!(parse_load1("0.63 0.58 0.63 3/180 51388\n"), "0.63");
        let cpuinfo = "processor\t: 0\nmodel name\t: X\n\nprocessor\t: 1\nmodel name\t: X\n";
        assert_eq!(parse_cpu_count(cpuinfo), 2);
        assert_eq!(parse_engine_model(r#"{"model":"aos-strict/Qwen3-0.6B"}"#), "aos-strict/Qwen3-0.6B");
        assert_eq!(parse_engine_model("not json"), "");
        assert_eq!(
            parse_core_snapshot("Event|WillSnapshot|42|theme.package|Nord").unwrap(),
            WillSnapshot { generation: 42, theme_package: "Nord".into() }
        );
        assert_eq!(
            parse_core_applied("Event|WillApplied|agent-7|1|43|").unwrap(),
            (true, 43, String::new())
        );
        assert_eq!(
            parse_core_applied("Event|WillApplied|agent-8|0|42|path not allowed").unwrap(),
            (false, 42, "path not allowed".into())
        );
    }
}
