//! 机器心智模型与知识类型。
//!
//! 对应可塑层设计文档 §6.2（`aos-malleable-layer-deep-dive-2026-12-09.md:696-834`）：
//! 把「agent 的知识」从散文件升级为强类型、可查询、可治理的结构。本模块只定义
//! 类型与纯逻辑，不依赖 Smithay/Slint，agent 侧与守护进程都能复用（同 `will.rs`）。
//!
//! 三类知识：
//! - 陈述性 `MachineMind`：这台机器现在是什么样（theme/locale/skills/generation）；
//! - 程序性 `DistilledSkill`：怎么做（触发词 + 步骤 + 风险等级）；
//! - 情节性 `Experience`：我记得上次这样做成/败了，带证据 generation。
//!
//! `gate()` 实现 §6.3.3.1 的四道防学错门：反馈可信、归因正确、抽象合适、后续受益。
//! 任一不过即 `Hold`，知识停在草稿层，不得进入可执行/源码层。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::will::WillPath;

/// schema 版本；扩展字段时递增
pub const MIND_VERSION: u32 = 1;
/// 陈述性知识投影文件（相对状态目录）；`KnowledgeStore::load` 读它
pub const MIND_FILE: &str = "mind/current.json";
/// 触发词/描述相关性命中阈值（与 learn.rs 的二元组口径一致）
const MATCH_THRESHOLD: f32 = 0.25;
/// 门③要求的最少样例数
const MIN_SAMPLES: usize = 3;
/// 门④要求的跨任务受益数
const MIN_NEW_TASKS: u32 = 2;

/// agent 的系统级身份（与 `AgentSelf` 对齐，MVP 只保留名称与角色）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentIdentity {
    /// 身份名，如 `atlas`
    pub name: String,
    /// 角色描述，如「AOS 系统 agent」
    pub role: String,
}

impl Default for AgentIdentity {
    fn default() -> Self {
        Self {
            name: "atlas".to_string(),
            role: "AOS 系统 agent".to_string(),
        }
    }
}

/// 机器配置视图：从 `WillState` + 合成器状态投影，不现读散文件
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigView {
    /// 当前主题包名
    #[serde(default)]
    pub theme: String,
    /// 是否深色
    #[serde(default)]
    pub dark: bool,
    /// 界面语言 zh/en
    #[serde(default)]
    pub locale: String,
    /// 显示模式描述
    #[serde(default)]
    pub display: String,
    /// 顶栏布局描述
    #[serde(default)]
    pub bar: String,
    /// 已安装 skills
    #[serde(default)]
    pub installed_skills: Vec<String>,
    /// 已启用插件
    #[serde(default)]
    pub enabled_plugins: Vec<String>,
    /// 不可变底座标识（bootc 部署 ID / 镜像版本）
    #[serde(default)]
    pub immutable_base: String,
}

/// 机器运行态视图：由 `aos-comp-headless` 从 `/proc`、`statvfs` 与运行目录
/// 只读采集的真实数据。全部字段带 `serde(default)`，旧快照缺该块时反序列化
/// 得到默认值（「未观测」），不破坏向后兼容。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemView {
    /// 主机名（`/proc/sys/kernel/hostname`）
    #[serde(default)]
    pub hostname: String,
    /// 内核版本（`/proc/sys/kernel/osrelease`）
    #[serde(default)]
    pub kernel: String,
    /// 开机时长秒（`/proc/uptime`）
    #[serde(default)]
    pub uptime_s: u64,
    /// 1 分钟平均负载（`/proc/loadavg` 首字段，保留原字符串避免浮点误差）
    #[serde(default)]
    pub load1: String,
    /// 逻辑 CPU 数（`/proc/cpuinfo` 的 processor 行数）
    #[serde(default)]
    pub cpus: u32,
    /// 物理内存总量 MiB（`/proc/meminfo` MemTotal）
    #[serde(default)]
    pub mem_total_mb: u64,
    /// 可用内存 MiB（`MemAvailable`，缺失时回退 `MemFree`）
    #[serde(default)]
    pub mem_avail_mb: u64,
    /// 根文件系统总量 MiB（`statvfs("/")`）
    #[serde(default)]
    pub disk_total_mb: u64,
    /// 根文件系统可用 MiB（非特权可用块 `f_bavail`，与 `aos-goald` 的
    /// `disk_free_mb` 同口径）
    #[serde(default)]
    pub disk_avail_mb: u64,
    /// 根文件系统已用百分比（0..=100）
    #[serde(default)]
    pub disk_used_pct: u8,
    /// 当前进程数（`/proc` 下数字目录数）
    #[serde(default)]
    pub procs: u32,
    /// 当前推理模型（`/etc/aos/opencode-engine.json` 的 `model`）
    #[serde(default)]
    pub model: String,
    /// 正在运行的 AOS 常驻件（按 `/proc/*/cmdline` 识别）
    #[serde(default)]
    pub services: Vec<String>,
    /// 长期目标规则数（`<state>/goal/rules.jsonl` 行数）
    #[serde(default)]
    pub goals: u32,
    /// 多步计划文件数（`<state>/plan/*.plan`）
    #[serde(default)]
    pub plans: u32,
    /// 已激活技能数
    #[serde(default)]
    pub skills_active: u32,
    /// 草稿技能数
    #[serde(default)]
    pub skills_draft: u32,
    /// 经验条数（`<state>/mind/experiences.jsonl`）
    #[serde(default)]
    pub experiences: u32,
    /// 能力清单总条目数（`<state>/goal/caps/manifest.jsonl`）
    #[serde(default)]
    pub caps_total: u32,
    /// 能力清单可用条目数
    #[serde(default)]
    pub caps_avail: u32,
}

impl SystemView {
    /// 是否已采集到真实运行态（旧快照 / 默认值为 false）
    pub fn observed(&self) -> bool {
        !self.hostname.is_empty()
            || self.uptime_s > 0
            || self.mem_total_mb > 0
            || self.disk_total_mb > 0
    }

    /// 内存一句话：`可用 1234 MB / 共 3800 MB（已用 67%）`
    pub fn format_memory(&self) -> Option<String> {
        if self.mem_total_mb == 0 {
            return None;
        }
        let used = 100u64.saturating_sub(self.mem_avail_mb.saturating_mul(100) / self.mem_total_mb);
        Some(format!(
            "可用 {} MB / 共 {} MB（已用 {}%）",
            self.mem_avail_mb, self.mem_total_mb, used
        ))
    }

    /// 磁盘一句话：`可用 150 MB / 共 973 MB（已用 85%）`
    pub fn format_disk(&self) -> Option<String> {
        if self.disk_total_mb == 0 {
            return None;
        }
        Some(format!(
            "可用 {} MB / 共 {} MB（已用 {}%）",
            self.disk_avail_mb, self.disk_total_mb, self.disk_used_pct
        ))
    }

    /// 负载一句话：`12 核，1 分钟负载 0.42`
    pub fn format_load(&self) -> Option<String> {
        if self.load1.is_empty() && self.cpus == 0 {
            return None;
        }
        match (self.cpus, self.load1.is_empty()) {
            (cpus, false) if cpus > 0 => Some(format!("{cpus} 核，1 分钟负载 {}", self.load1)),
            (cpus, true) if cpus > 0 => Some(format!("{cpus} 核")),
            (_, false) => Some(format!("1 分钟负载 {}", self.load1)),
            _ => None,
        }
    }

    /// 运行时长一句话：`11 小时 32 分`
    pub fn format_uptime(&self) -> Option<String> {
        if self.uptime_s == 0 && self.hostname.is_empty() {
            return None;
        }
        Some(human_duration(self.uptime_s))
    }

    /// 服务列表一句话：`aos-comp-headless、aos-agent-chat、…`
    pub fn format_services(&self) -> Option<String> {
        if self.services.is_empty() {
            return None;
        }
        Some(self.services.join("、"))
    }
}

/// 秒 → 中文时长（`3 天 4 小时` / `2 小时 5 分` / `5 分 3 秒`）
pub fn human_duration(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;
    let seconds = secs % 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("{hours} 小时 {minutes} 分")
    } else if minutes > 0 {
        format!("{minutes} 分 {seconds} 秒")
    } else {
        format!("{seconds} 秒")
    }
}

/// 能力风险等级：对应 `auto_reply()` 的授权分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    /// 低风险，可由 agent 直接提交并记账
    Low,
    /// 高风险，需人确认
    High,
    /// 禁止（`/usr`、内核、服务字段）
    Forbidden,
}

/// agent 的「动词表」：一项可执行能力
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    /// 能力名，如 `theme.set`
    pub name: String,
    /// 强类型可写路径；只读能力为 None
    #[serde(default)]
    pub will_path: Option<WillPath>,
    /// 风险等级
    pub risk: RiskLevel,
    /// 来源：`skill` | `ipc` | `baseline`
    #[serde(default)]
    pub origin: String,
}

/// 包 E：`aos-caps discover` 产出 `<caps>/manifest.jsonl` 的单行契约。
/// `available` 为 C 侧 0/1 整数；与现有 `Capability` 并存，不改变其字段或调用方。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapsManifestEntry {
    /// 传感器/通道名，如 `body_temp_c`、`disk_free_mb`、`notify.phone-lan`
    pub name: String,
    /// 类别，如 `sensor` | `channel` | `service`
    #[serde(default)]
    pub kind: String,
    /// 发现来源，如 `aos-body-bridge`、`statvfs`
    #[serde(default)]
    pub source: String,
    /// 0=不可用，1=可用
    #[serde(default)]
    pub available: u8,
    /// 可读说明
    #[serde(default)]
    pub detail: String,
}

/// 这台机器「是什么样」的可查询快照
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineMind {
    /// schema 版本
    pub version: u32,
    /// agent 身份
    pub identity: AgentIdentity,
    /// 配置视图
    pub config: ConfigView,
    /// 能力表
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// 运行态视图（真实系统数据；旧快照缺失时为默认值=未观测）
    #[serde(default)]
    pub system: SystemView,
    /// 观测时间 RFC3339 UTC
    pub observed_at: String,
    /// 对应意志账本 generation，防止读旧快照
    pub generation: u64,
}

impl Default for MachineMind {
    fn default() -> Self {
        Self {
            version: MIND_VERSION,
            identity: AgentIdentity::default(),
            config: ConfigView::default(),
            capabilities: Vec::new(),
            system: SystemView::default(),
            observed_at: String::new(),
            generation: 0,
        }
    }
}

/// 心智模型查询式：只取相关切片，不把全量塞进 context
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MindQuery {
    /// 查询某个配置字段，如 `theme` / `locale`
    Field(String),
    /// 查询某能力是否存在
    Capability(String),
    /// 查询自某 generation 之后是否有变化
    ChangedSince { generation: u64 },
}

/// 查询结果切片
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MindSlice {
    /// 若干条「键=值」事实
    pub facts: Vec<String>,
    /// 切片对应 generation
    pub generation: u64,
}

impl MachineMind {
    /// 从意志账本构造最小心智快照。
    ///
    /// `mind/current.json` 由 [`project_mind`] 投影写出；文件缺席时（例如首次
    /// 启动、投影失败）agent 仍要能回答「当前什么主题」这类纯查询——因此直接以
    /// `WillStore` 的权威字段兜底，保证「停掉 LLM 引擎后已知任务仍能完成」
    /// （设计文档 §6.4.4:1093）。
    pub fn from_will(store: &crate::will::WillStore) -> Self {
        Self::from_values(&store.state().theme_package, store.generation())
    }

    /// 由权威快照值（theme.package + generation）构造最小快照。
    ///
    /// 供 `aos-comp-headless` 从 `aos-core` 取到权威 generation 后投影使用，
    /// 不依赖进程内 `WillStore` 是否与权威账本同源。
    pub fn from_values(theme_package: &str, generation: u64) -> Self {
        Self {
            version: MIND_VERSION,
            identity: AgentIdentity::default(),
            config: ConfigView {
                theme: theme_package.to_string(),
                ..ConfigView::default()
            },
            capabilities: vec![Capability {
                name: "theme.set".to_string(),
                will_path: Some(WillPath::ThemePackage),
                risk: RiskLevel::Low,
                origin: "ipc".to_string(),
            }],
            system: SystemView::default(),
            observed_at: String::new(),
            generation,
        }
    }

    /// 按查询式返回切片；未知字段返回空 facts
    pub fn query(&self, query: &MindQuery) -> MindSlice {
        let mut facts = Vec::new();
        match query {
            MindQuery::Field(name) => {
                if let Some(value) = self.field(name) {
                    facts.push(format!("{name}={value}"));
                }
            }
            MindQuery::Capability(name) => {
                if let Some(capability) = self.capabilities.iter().find(|cap| cap.name == *name) {
                    facts.push(format!(
                        "{}=available(risk={:?},origin={})",
                        capability.name, capability.risk, capability.origin
                    ));
                }
            }
            MindQuery::ChangedSince { generation } => {
                if self.generation > *generation {
                    facts.push(format!(
                        "generation={} (changed since {})",
                        self.generation, generation
                    ));
                }
            }
        }
        MindSlice {
            facts,
            generation: self.generation,
        }
    }

    /// 读单个字段的展示值
    pub fn field(&self, name: &str) -> Option<String> {
        match name {
            "theme" | "theme.package" => Some(self.config.theme.clone()),
            "dark" => Some(self.config.dark.to_string()),
            "locale" => Some(self.config.locale.clone()),
            "display" => Some(self.config.display.clone()),
            "bar" => Some(self.config.bar.clone()),
            "skills" | "installed_skills" => Some(self.config.installed_skills.join(",")),
            "plugins" | "enabled_plugins" => Some(self.config.enabled_plugins.join(",")),
            "immutable_base" => Some(self.config.immutable_base.clone()),
            "generation" => Some(self.generation.to_string()),
            "identity" => Some(self.identity.name.clone()),
            // ---- 运行态（真实系统数据；未观测字段返回 None，不返回空串）----
            "hostname" => (!self.system.hostname.is_empty()).then(|| self.system.hostname.clone()),
            "kernel" => (!self.system.kernel.is_empty()).then(|| self.system.kernel.clone()),
            "uptime" | "uptime_s" => (self.system.observed() && self.system.uptime_s > 0)
                .then(|| human_duration(self.system.uptime_s)),
            "load" => self.system.format_load(),
            "memory" | "mem" => self.system.format_memory(),
            "disk" => self.system.format_disk(),
            "model" => (!self.system.model.is_empty()).then(|| self.system.model.clone()),
            "services" => self.system.format_services(),
            "goals" => self.system.observed().then(|| self.system.goals.to_string()),
            "plans" => self.system.observed().then(|| self.system.plans.to_string()),
            "skills_active" => self
                .system
                .observed()
                .then(|| self.system.skills_active.to_string()),
            "skills_draft" => self
                .system
                .observed()
                .then(|| self.system.skills_draft.to_string()),
            "experiences" => self
                .system
                .observed()
                .then(|| self.system.experiences.to_string()),
            "caps" => self.system.observed().then(|| {
                format!(
                    "{} 项能力，{} 项可用",
                    self.system.caps_total, self.system.caps_avail
                )
            }),
            "system" => self.system.observed().then(|| self.system_summary()),
            _ => None,
        }
    }

    /// 运行态整段摘要（不含认知/配置字段），供 `field("system")` 与日志使用
    pub fn system_summary(&self) -> String {
        let s = &self.system;
        let mut parts = Vec::new();
        if !s.hostname.is_empty() {
            parts.push(format!("主机 {}", s.hostname));
        }
        if !s.kernel.is_empty() {
            parts.push(format!("内核 {}", s.kernel));
        }
        if let Some(up) = s.format_uptime() {
            parts.push(format!("已运行 {up}"));
        }
        if let Some(load) = s.format_load() {
            parts.push(load);
        }
        if let Some(mem) = s.format_memory() {
            parts.push(format!("内存 {mem}"));
        }
        if let Some(disk) = s.format_disk() {
            parts.push(format!("磁盘 {disk}"));
        }
        if s.procs > 0 {
            parts.push(format!("进程 {} 个", s.procs));
        }
        if let Some(services) = s.format_services() {
            parts.push(format!("在跑 {services}"));
        }
        if !s.model.is_empty() {
            parts.push(format!("模型 {}", s.model));
        }
        parts.join("；")
    }
}

/// 经验层级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExpLayer {
    /// 单次解释
    Reflection,
    /// 多轨迹规律
    Insight,
    /// 带边界的一般规律
    Principle,
}

/// 经验生命周期
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExpLifecycle {
    /// 候选，不进 context
    Candidate,
    /// 生效
    Active,
    /// 降权
    Downweighted,
    /// 退役（保留审计，不物理删除）
    Retired,
}

/// 经验种类
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExperienceKind {
    /// 成功
    Success,
    /// 失败
    Failure,
    /// 已知坑
    Pitfall,
    /// 归纳洞见
    Insight,
}

/// 账本裁决（distill 口径，独立于 agentd 的资讯评分 `Verdict`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// 提交成功
    Ok,
    /// 被回滚
    Rollback,
    /// 被网关拒绝
    Rejected,
    /// 执行失败（如 goal exec 动作返回非零；aos-distill 写入）
    Failed,
}

/// 指向账本某条 generation 的证据
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRef {
    /// 账本 generation
    pub generation: u64,
    /// 该代的裁决
    pub verdict: Verdict,
    /// 时间 RFC3339 UTC
    #[serde(default)]
    pub ts: String,
}

/// 一条「我学到了什么」——有账本、可治理
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Experience {
    /// FNV-1a id
    pub id: String,
    /// 层级
    pub layer: ExpLayer,
    /// 种类
    pub kind: ExperienceKind,
    /// 点分路径/域
    pub subject: String,
    /// 当时什么情况
    #[serde(default)]
    pub situation: String,
    /// 做了什么
    #[serde(default)]
    pub action: String,
    /// 结果如何
    #[serde(default)]
    pub outcome: String,
    /// 适用边界/失效条件（门③必填）
    #[serde(default)]
    pub boundary: String,
    /// 可回溯证据
    #[serde(default)]
    pub evidence: Vec<EventRef>,
    /// 历史效果分：受益 +1 / 受害 -1
    #[serde(default)]
    pub effect_score: f32,
    /// 受益票
    #[serde(default)]
    pub upvotes: u32,
    /// 受害票
    #[serde(default)]
    pub downvotes: u32,
    /// 生命周期
    pub lifecycle: ExpLifecycle,
    /// 环境版本：此后若环境变更需重验
    #[serde(default)]
    pub valid_from_generation: u64,
    /// 最近一次被检索且受益的代
    #[serde(default)]
    pub last_hit_generation: u64,
    /// 成功/(成功+失败)
    #[serde(default)]
    pub confidence: f32,
    /// 时间 RFC3339 UTC
    #[serde(default)]
    pub ts: String,
}

/// skill 状态：只有 `Active` 才允许被直达器执行。
///
/// 草稿（`Draft`）即便 risk=Low 也不得自动执行——这是 §6.3.3.1 四道门的执行侧体现：
/// 未过门/未人审的知识只能作为上下文影响判断，不能替用户动作。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillStatus {
    /// 草稿，停在 skills-drafts，不可执行
    #[default]
    Draft,
    /// 已过人审/已随基线发布，可执行
    Active,
}

/// 自沉淀 skill（程序性知识，L5，可被直达器执行）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistilledSkill {
    /// skill 名
    pub name: String,
    /// 一行描述，含触发词
    pub description: String,
    /// 触发词
    #[serde(default)]
    pub trigger: Vec<String>,
    /// 风险等级
    pub risk: RiskLevel,
    /// human | distilled
    #[serde(default)]
    pub origin: String,
    /// 执行状态：只有 active 可被直达执行
    #[serde(default)]
    pub status: SkillStatus,
    /// 成功证据计数（训练期修复验证）
    #[serde(default)]
    pub success: u32,
    /// 失败证据计数（训练期修复验证）
    #[serde(default)]
    pub failure: u32,
    /// 服役期直达执行成功计数（G4：agent-chat DirectSkill 回流）
    #[serde(default)]
    pub service_success: u32,
    /// 服役期直达执行失败计数（G4）
    #[serde(default)]
    pub service_failure: u32,
    /// 跨任务受益数：服役成功按时间聚簇（>=60s 记新任务）（G4）
    #[serde(default)]
    pub tasks: u32,
    /// 泛化标志：tasks>=2 且服役零失败（G4 门④素材）
    #[serde(default)]
    pub generalized: u32,
    /// 可回溯的账本 generation
    #[serde(default)]
    pub source_generations: Vec<u64>,
    /// 失败沉淀的坑
    #[serde(default)]
    pub pitfalls: Vec<String>,
    /// 固定动作序列
    #[serde(default)]
    pub steps: Vec<String>,
}

impl DistilledSkill {
    /// 是否可被直达器执行：低风险且已激活
    pub fn executable(&self) -> bool {
        self.risk == RiskLevel::Low && self.status == SkillStatus::Active
    }

    /// 与用户输入的匹配度 0..=1
    pub fn score(&self, prompt: &str) -> f32 {
        let haystack = normalise(prompt);
        if haystack.is_empty() {
            return 0.0;
        }
        let mut best: f32 = overlap(prompt, &self.description);
        for trigger in &self.trigger {
            if haystack.contains(&normalise(trigger)) {
                best = best.max(0.9);
            } else {
                best = best.max(overlap(prompt, trigger));
            }
        }
        best
    }
}

/// 四道门的失败原因
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// 门①：反馈不可信（无成功证据 / 回滚 / 验收未过）
    FeedbackTrust,
    /// 门②：归因不成立（证据缺失或反事实未确认）
    Attribution,
    /// 门③：抽象不合适（无边界或样例不足）
    Abstraction,
    /// 门④：后续无稳定受益
    SubsequentBenefit,
}

/// 四道门的输入
#[derive(Debug, Clone, Copy)]
pub struct GateContext {
    /// 5 分钟观察窗内是否出现回滚
    pub rolled_back: bool,
    /// 该 skill 的验收段是否通过
    pub acceptance_passed: bool,
    /// 失败归因是否经反事实检查确认
    pub counterfactual_confirmed: bool,
    /// 同一规律的样例次数
    pub samples: usize,
    /// 跨新任务的受益次数
    pub new_tasks_benefited: u32,
}

/// 门判定结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateResult {
    /// 通过，可进入人审
    Pass,
    /// 停在草稿层
    Hold(Gate),
}

/// 四道防学错门（§6.3.3.1）：任一不过即 Hold
pub fn gate(experience: &Experience, context: &GateContext) -> GateResult {
    // 门① 反馈可信：必须有 ok 证据，且未回滚、验收通过
    let has_ok = experience
        .evidence
        .iter()
        .any(|event| event.verdict == Verdict::Ok);
    if !has_ok || context.rolled_back || !context.acceptance_passed {
        return GateResult::Hold(Gate::FeedbackTrust);
    }
    // 门② 归因正确：证据必须指向具体 generation，且反事实检查通过
    if experience.evidence.iter().any(|event| event.generation == 0)
        || !context.counterfactual_confirmed
    {
        return GateResult::Hold(Gate::Attribution);
    }
    // 门③ 抽象合适：必须写出边界，且样例 >= 3
    if experience.boundary.trim().is_empty() || context.samples < MIN_SAMPLES {
        return GateResult::Hold(Gate::Abstraction);
    }
    // 门④ 后续受益：effect_score > 0 且跨 >= 2 个新任务受益
    if experience.effect_score <= 0.0 || context.new_tasks_benefited < MIN_NEW_TASKS {
        return GateResult::Hold(Gate::SubsequentBenefit);
    }
    GateResult::Pass
}

/// subject 的自然语言别名：把中文提问映射到点分路径（供 skill/pitfall 匹配共用）
pub fn subject_keywords(subject: &str) -> &'static [&'static str] {
    match subject {
        "theme.package" => &["换主题", "切换主题", "改主题", "主题", "theme"],
        _ => &[],
    }
}

/// 计划目录（相对状态目录）；`aos-plan` 写 `<state>/plan/<id>.plan`
pub const PLAN_DIR: &str = "plan";

/// G5 计划摘要：`aos-plan` 的 tab 格式 plan 文件在 Rust 侧的数据契约。
/// 桌面 `plan` 视图行 = `PLAN <id> <status> <ok>/<total>`。
///
/// serde 全 default 向后兼容：旧基线没有 plan 目录/文件时反序列化为空摘要不报错。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub steps_total: u32,
    #[serde(default)]
    pub steps_ok: u32,
    #[serde(default)]
    pub steps_fail: u32,
}

impl PlanSummary {
    /// chat 桌面 plan 视图行（设计 §2.4）
    pub fn view_line(&self) -> String {
        format!(
            "PLAN {} {} {}/{}",
            self.id, self.status, self.steps_ok, self.steps_total
        )
    }

    /// 终态：done / failed / rolled-back / cancelled
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.status.as_str(),
            "done" | "failed" | "rolled-back" | "cancelled"
        )
    }
}

/// 解析单个 `aos-plan` plan 文件（严格 tab 格式）。
/// 坏行跳过；缺合法头行返回 `None`（fail-closed：不把半个文件当摘要）。
pub fn parse_plan_file(path: &Path) -> Option<PlanSummary> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut out: Option<PlanSummary> = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.first().copied() {
            Some("plan") if fields.len() >= 5 => {
                let title = fields[2].strip_prefix("title=")?;
                let status = fields[4].strip_prefix("status=")?;
                out = Some(PlanSummary {
                    id: fields[1].to_string(),
                    title: title.to_string(),
                    status: status.to_string(),
                    ..Default::default()
                });
            }
            Some("step") => {
                if let Some(summary) = out.as_mut() {
                    summary.steps_total += 1;
                    if let Some(state) = fields.iter().find_map(|t| t.strip_prefix("state=")) {
                        match state {
                            "ok" => summary.steps_ok += 1,
                            "fail" => summary.steps_fail += 1,
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out.filter(|s| !s.id.is_empty() && !s.status.is_empty())
}

/// 扫描 `<state>/plan/*.plan`；缺目录返回空（旧基线无计划目录时保持兼容）。
pub fn load_plan_summaries(state_dir: impl AsRef<Path>) -> Vec<PlanSummary> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(state_dir.as_ref().join(PLAN_DIR)) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("plan") {
            continue;
        }
        if let Some(summary) = parse_plan_file(&path) {
            out.push(summary);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 知识库：心智模型 + 经验 + 自沉淀 skill
#[derive(Debug, Clone, Default)]
pub struct KnowledgeStore {
    /// 心智模型快照
    pub mind: Option<MachineMind>,
    /// 经验条目
    pub experiences: Vec<Experience>,
    /// 自沉淀 skill
    pub skills: Vec<DistilledSkill>,
}

impl KnowledgeStore {
    /// 空知识库
    pub fn empty() -> Self {
        Self::default()
    }

    /// 直接由内存部件构造（测试与运行时注入用）
    pub fn from_parts(
        mind: Option<MachineMind>,
        experiences: Vec<Experience>,
        skills: Vec<DistilledSkill>,
    ) -> Self {
        Self {
            mind,
            experiences,
            skills,
        }
    }

    /// 从状态目录加载；缺文件按空处理，损坏行跳过（与 learn.rs 同策略）
    pub fn load(state_dir: impl AsRef<Path>) -> Self {
        let root = state_dir.as_ref();
        let mind = read_json::<MachineMind>(&root.join(MIND_FILE));
        let experiences = read_jsonl::<Experience>(&root.join("mind/experiences.jsonl"));
        let skills = load_skill_drafts(&root.join("skills-drafts"));
        Self {
            mind,
            experiences,
            skills,
        }
    }

    /// 当前 generation（无心智模型时为 0）
    pub fn generation(&self) -> u64 {
        self.mind.as_ref().map(|mind| mind.generation).unwrap_or(0)
    }

    /// 缺 `current.json` 时用意志账本兜底构造心智快照
    pub fn with_will_fallback(mut self, store: &crate::will::WillStore) -> Self {
        if self.mind.is_none() {
            self.mind = Some(MachineMind::from_will(store));
        }
        self
    }

    /// 按查询式取心智切片
    pub fn query(&self, query: &MindQuery) -> MindSlice {
        match &self.mind {
            Some(mind) => mind.query(query),
            None => MindSlice {
                facts: Vec::new(),
                generation: 0,
            },
        }
    }

    /// 命中可直达的低风险 skill（仅 `Active` 可执行）
    pub fn match_skill(&self, prompt: &str) -> Option<&DistilledSkill> {
        let mut best: Option<(&DistilledSkill, f32)> = None;
        for skill in &self.skills {
            if !skill.executable() {
                continue;
            }
            let score = skill.score(prompt);
            if score < MATCH_THRESHOLD {
                continue;
            }
            if best.map(|(_, top)| score > top).unwrap_or(true) {
                best = Some((skill, score));
            }
        }
        best.map(|(skill, _)| skill)
    }

    /// 某个 skill 的写路径：从心智能力表里找第一个 `will_path` 与 skill 触发词
    /// 对得上的低风险能力，返回它的 `WillPath`。
    ///
    /// 直达器用它决定要发 `WillPatch` 的 `path`，**不硬编码路径**：能力表是
    /// 心智模型的一部分（`MachineMind::capabilities`），新增可写点只改能力表，
    /// 分类器无需改。找不到（无 mind / 无匹配能力）返回 `None`，调用方回退 LLM。
    pub fn will_path_for_skill(&self, skill: &DistilledSkill) -> Option<WillPath> {
        let mind = self.mind.as_ref()?;
        // 优先用 skill 自身的 origin/name 线索匹配能力名（如 theme.set ← aos-theme-*）
        let subject = skill.name.trim_start_matches("aos-").replace('-', ".");
        for capability in &mind.capabilities {
            let Some(will_path) = capability.will_path else {
                continue;
            };
            if capability.risk != RiskLevel::Low {
                continue;
            }
            // 能力名形如 `theme.set`：与 skill 名推导出的主题名首段比对
            let cap_subject = capability.name.split('.').next().unwrap_or_default();
            let skill_subject = subject.split('.').next().unwrap_or_default();
            if cap_subject.is_empty() || cap_subject == skill_subject {
                return Some(will_path);
            }
        }
        None
    }

    /// 命中已知坑（未退役）
    pub fn match_pitfall(&self, prompt: &str) -> Option<&Experience> {
        let mut best: Option<(&Experience, f32)> = None;
        for experience in &self.experiences {
            if experience.kind != ExperienceKind::Pitfall
                || experience.lifecycle == ExpLifecycle::Retired
            {
                continue;
            }
            let haystack = format!(
                "{} {} {} {}",
                experience.subject,
                subject_keywords(&experience.subject).join(" "),
                experience.situation,
                experience.action
            );
            let score = overlap(prompt, &haystack);
            if score < MATCH_THRESHOLD {
                continue;
            }
            if best.map(|(_, top)| score > top).unwrap_or(true) {
                best = Some((experience, score));
            }
        }
        best.map(|(experience, _)| experience)
    }
}

/// 归一化：只保留字母数字并转小写（与 learn.rs:70-75 同口径）
fn normalise(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 字符二元组重合度（中文友好，与 learn.rs:78-94 同口径）
fn overlap(question: &str, entry: &str) -> f32 {
    let q = normalise(question);
    let e = normalise(entry);
    if q.is_empty() || e.is_empty() {
        return 0.0;
    }
    let chars: Vec<char> = q.chars().collect();
    if chars.len() < 2 {
        return if e.contains(&q) { 1.0 } else { 0.0 };
    }
    let mut hit = 0usize;
    for window in chars.windows(2) {
        let pair: String = window.iter().collect();
        if e.contains(&pair) {
            hit += 1;
        }
    }
    (hit as f32 / (chars.len() - 1) as f32).min(1.0)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Vec<T> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<T>(line).ok())
        .collect()
}

/// 加载 `skills-drafts/<name>/SKILL.md` 的 frontmatter
fn load_skill_drafts(dir: &Path) -> Vec<DistilledSkill> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut skills = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path().join("SKILL.md");
        if let Some(skill) = parse_skill_md(&path) {
            skills.push(skill);
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// 陈述性知识投影：把当前系统状态写成 `mind/current.json`。
///
/// 这是 `KnowledgeStore::load` 唯一读取的心智快照文件，也是 `mind/current.json`
/// 唯一的写入点。`generation` 必须来自意志账本（权威），调用方负责提供；
/// 写入用 temp + rename，避免 agent 读到半截 JSON 后静默回落到兜底快照。
///
/// 返回写入的 `MachineMind`，便于调用方日志与断言。
pub fn project_mind(
    state_dir: impl AsRef<Path>,
    will: &crate::will::WillStore,
    observed_at: &str,
) -> std::io::Result<MachineMind> {
    project_mind_snapshot(
        state_dir,
        &will.state().theme_package,
        will.generation(),
        observed_at,
        SystemView::default(),
    )
}

/// 以调用方提供的权威值（theme.package + generation）与运行态投影心智快照。
///
/// 生产路径用：`aos-comp-headless` 经 `aos-core` 取权威 generation（唯一账本写方），
/// 再附带从 `/proc`、`statvfs` 采集的 [`SystemView`]，写到 `<state_dir>/mind/current.json`。
pub fn project_mind_snapshot(
    state_dir: impl AsRef<Path>,
    theme_package: &str,
    generation: u64,
    observed_at: &str,
    system: SystemView,
) -> std::io::Result<MachineMind> {
    let root = state_dir.as_ref();
    let mut mind = MachineMind::from_values(theme_package, generation);
    mind.observed_at = observed_at.to_string();
    mind.system = system;
    write_mind_atomic(&root.join(MIND_FILE), &mind)?;
    Ok(mind)
}

/// 知识/心智目录的生产默认口径：`AOS_KNOWLEDGE_DIR` 覆盖；否则 `/var/lib/aos`
///（与 `aos-distill` / `skills-drafts` / 意志账本同域）；开发/测试机没有
/// `/var/lib/aos` 时退回 `$XDG_STATE_HOME/aos`。
///
/// `aos-comp-headless`（写 `mind/current.json`）与 `aos-agent-chat`（读
/// `KnowledgeStore`）必须用同一个函数解析，否则投影与读取错位（旧实现写
/// `$XDG_STATE_HOME/aos/mind`、读 `/var/lib/aos`，快照永远读不到）。
pub fn knowledge_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AOS_KNOWLEDGE_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let prod = PathBuf::from(crate::will::DEFAULT_STATE_DIR);
    if prod.is_dir() {
        return prod;
    }
    knowledge_state_dir()
}

/// 知识/心智状态目录的唯一解析口径：`$XDG_STATE_HOME/aos`，
/// 回退 `$HOME/.local/state/aos`，HOME 也没有时回退 `/tmp/aos`。
///
/// **这是知识层的 state_dir，不是意志账本目录。** 两者职责不同、落点不同：
/// - 意志账本（`state.toml` + `will.jsonl` + `slot.json`）在 `/var/lib/aos`
///   （`will.rs::DEFAULT_STATE_DIR`），是系统级权威、P5 冻结项（root:root 0750）；
/// - 知识层（`mind/`、`skills-drafts/`、`agents/`、`agents/<id>/knowledge.jsonl`）
///   在用户状态目录，由用户级 systemd unit 里的进程读写。
///
/// 之所以必须分开：`aos-agent-chat` / `aos-agentd` / `aos-comp` 都是用户级
/// unit（`os/rootfs/usr/lib/systemd/user/*.service`），读不了 root:root 0750
/// 的 `/var/lib/aos`；而知识层要跨会话持久、要能被多个用户进程读。
/// 统一口径后，`aos-agent-chat`、`aos-agentd`、`aos-comp` 三处不再各自拼路径。
pub fn knowledge_state_dir() -> PathBuf {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => match std::env::var_os("HOME") {
            Some(home) if !home.is_empty() => PathBuf::from(home).join(".local/state"),
            _ => return PathBuf::from("/tmp/aos"),
        },
    };
    base.join("aos")
}

/// temp + rename 原子写心智快照；父目录不存在时先创建
fn write_mind_atomic(path: &Path, mind: &MachineMind) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(mind)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    std::fs::write(&tmp, format!("{body}\n"))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// 解析 SKILL.md 的 YAML frontmatter（只支持 `key: value` 与 `[a, b]` 列表）
pub fn parse_skill_md(path: &Path) -> Option<DistilledSkill> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    for line in lines {
        let line = line.trim();
        if line == "---" {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        fields.insert(key.trim().to_string(), value.trim().to_string());
    }

    let name = fields.get("name")?.clone();
    let description = fields.get("description").cloned().unwrap_or_default();
    let risk = match fields.get("risk").map(String::as_str).unwrap_or("high") {
        "low" => RiskLevel::Low,
        "forbidden" => RiskLevel::Forbidden,
        _ => RiskLevel::High,
    };
    let status = match fields.get("status").map(String::as_str).unwrap_or("draft") {
        "active" => SkillStatus::Active,
        // hold:service（G4 服役降级）映射 Draft：直达器只认 Active，劣技能自动停用
        _ => SkillStatus::Draft,
    };
    Some(DistilledSkill {
        name,
        description,
        trigger: parse_list(fields.get("trigger")),
        risk,
        origin: fields
            .get("origin")
            .cloned()
            .unwrap_or_else(|| "human".to_string()),
        status,
        success: parse_u32(fields.get("success")),
        failure: parse_u32(fields.get("failure")),
        service_success: parse_u32(fields.get("service_success")),
        service_failure: parse_u32(fields.get("service_failure")),
        tasks: parse_u32(fields.get("tasks")),
        generalized: parse_u32(fields.get("generalized")),
        source_generations: parse_list(fields.get("source_generations"))
            .iter()
            .filter_map(|value| value.parse::<u64>().ok())
            .collect(),
        pitfalls: parse_list(fields.get("pitfalls")),
        steps: parse_list(fields.get("steps")),
    })
}

/// 解析 `[a, b, c]` 或逗号分隔列表
fn parse_list(raw: Option<&String>) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|item| item.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_u32(raw: Option<&String>) -> u32 {
    raw.and_then(|value| value.parse::<u32>().ok()).unwrap_or(0)
}

/// 状态目录下的 skill 草稿目录（运行时 home，不写 /usr）
pub fn skills_draft_dir(state_dir: impl AsRef<Path>) -> PathBuf {
    state_dir.as_ref().join("skills-drafts")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mind() -> MachineMind {
        MachineMind {
            version: MIND_VERSION,
            identity: AgentIdentity::default(),
            config: ConfigView {
                theme: "Nord".into(),
                dark: true,
                locale: "zh".into(),
                display: "mirror".into(),
                bar: "top".into(),
                installed_skills: vec!["aos-theme".into()],
                enabled_plugins: vec![],
                immutable_base: "aos-0.1".into(),
            },
            capabilities: vec![Capability {
                name: "theme.set".into(),
                will_path: Some(WillPath::ThemePackage),
                risk: RiskLevel::Low,
                origin: "skill".into(),
            }],
            system: SystemView::default(),
            observed_at: "2026-12-09T00:00:00Z".into(),
            generation: 7,
        }
    }

    fn sample_experience(kind: ExperienceKind, verdict: Verdict) -> Experience {
        Experience {
            id: "abc".into(),
            layer: ExpLayer::Reflection,
            kind,
            subject: "theme.package".into(),
            situation: "用户要求换主题".into(),
            action: "patch theme.package".into(),
            outcome: "成功".into(),
            boundary: "目标主题包必须已安装".into(),
            evidence: vec![EventRef {
                generation: 7,
                verdict,
                ts: "2026-12-09T00:00:00Z".into(),
            }],
            effect_score: 1.0,
            upvotes: 2,
            downvotes: 0,
            lifecycle: ExpLifecycle::Candidate,
            valid_from_generation: 7,
            last_hit_generation: 7,
            confidence: 1.0,
            ts: "2026-12-09T00:00:00Z".into(),
        }
    }

    fn sample_skill() -> DistilledSkill {
        DistilledSkill {
            name: "aos-theme-change".into(),
            description: "修改 AOS 主题并验证立即生效。当用户要求换主题或调明暗时使用。".into(),
            trigger: vec!["换主题".into(), "切换主题".into(), "theme".into()],
            risk: RiskLevel::Low,
            origin: "distilled".into(),
            status: SkillStatus::Active,
            success: 7,
            failure: 1,
            service_success: 4,
            service_failure: 1,
            tasks: 3,
            generalized: 1,
            source_generations: vec![3, 7, 9],
            pitfalls: vec!["目标包不在 themes 目录时会静默回退".into()],
            steps: vec!["WillPatch theme.package".into(), "校验 WillApplied".into()],
        }
    }

    #[test]
    fn query_returns_only_requested_field() {
        let mind = sample_mind();
        let slice = mind.query(&MindQuery::Field("theme".into()));
        assert_eq!(slice.facts, vec!["theme=Nord".to_string()]);
        assert_eq!(slice.generation, 7);

        let empty = mind.query(&MindQuery::Field("nope".into()));
        assert!(empty.facts.is_empty());
    }

    #[test]
    fn system_view_formats_real_metrics_and_fields() {
        let mut mind = sample_mind();
        mind.system = SystemView {
            hostname: "aos-base".into(),
            kernel: "6.18.67".into(),
            uptime_s: 3725,
            load1: "0.42".into(),
            cpus: 12,
            mem_total_mb: 7600,
            mem_avail_mb: 5000,
            disk_total_mb: 973,
            disk_avail_mb: 150,
            disk_used_pct: 85,
            procs: 42,
            model: "aos-strict/Qwen3-0.6B-Q4_K_M".into(),
            services: vec!["aos-comp-headless".into(), "aos-agent-chat".into()],
            goals: 3,
            plans: 17,
            skills_active: 6,
            skills_draft: 1,
            experiences: 60,
            caps_total: 17,
            caps_avail: 16,
        };
        assert!(mind.system.observed());
        assert_eq!(mind.field("hostname").as_deref(), Some("aos-base"));
        assert_eq!(mind.field("uptime").as_deref(), Some("1 小时 2 分"));
        assert_eq!(
            mind.field("memory").as_deref(),
            Some("可用 5000 MB / 共 7600 MB（已用 35%）")
        );
        assert_eq!(
            mind.field("disk").as_deref(),
            Some("可用 150 MB / 共 973 MB（已用 85%）")
        );
        assert_eq!(mind.field("load").as_deref(), Some("12 核，1 分钟负载 0.42"));
        assert_eq!(
            mind.field("services").as_deref(),
            Some("aos-comp-headless、aos-agent-chat")
        );
        assert_eq!(mind.field("goals").as_deref(), Some("3"));
        assert_eq!(mind.field("caps").as_deref(), Some("17 项能力，16 项可用"));
        assert!(mind.field("system").unwrap().contains("主机 aos-base"));

        // 未观测的旧快照：运行态字段必须返回 None，不能返回空串
        let legacy = sample_mind();
        assert!(!legacy.system.observed());
        for name in ["hostname", "memory", "disk", "model", "services", "system"] {
            assert!(legacy.field(name).is_none(), "{name} 未观测应返回 None");
        }
    }

    #[test]
    fn legacy_mind_json_without_system_block_still_loads() {
        let legacy = r#"{
            "version": 1,
            "identity": {"name": "atlas", "role": "AOS 系统 agent"},
            "config": {"theme": "Nord", "dark": false, "locale": "", "display": "",
                       "bar": "", "installed_skills": [], "enabled_plugins": [],
                       "immutable_base": ""},
            "capabilities": [],
            "observed_at": "2026-12-18T07:12:07Z",
            "generation": 3
        }"#;
        let mind: MachineMind = serde_json::from_str(legacy).expect("旧快照应可反序列化");
        assert_eq!(mind.generation, 3);
        assert!(!mind.system.observed(), "缺 system 块应为默认未观测");
    }

    #[test]
    fn human_duration_covers_ranges() {
        assert_eq!(human_duration(45), "45 秒");
        assert_eq!(human_duration(125), "2 分 5 秒");
        assert_eq!(human_duration(3_725), "1 小时 2 分");
        assert_eq!(human_duration(3 * 86_400 + 4 * 3_600 + 59), "3 天 4 小时");
    }

    #[test]
    fn changed_since_reports_generation_gap() {
        let mind = sample_mind();
        let stale = mind.query(&MindQuery::ChangedSince { generation: 3 });
        assert_eq!(stale.facts.len(), 1);
        let fresh = mind.query(&MindQuery::ChangedSince { generation: 7 });
        assert!(fresh.facts.is_empty(), "没有变化时不应返回事实");
    }

    #[test]
    fn capability_query_reports_risk() {
        let mind = sample_mind();
        let slice = mind.query(&MindQuery::Capability("theme.set".into()));
        assert!(slice.facts[0].contains("available"));
        assert!(slice.facts[0].contains("Low"));
    }

    #[test]
    fn skill_match_requires_low_risk_and_relevance() {
        let store = KnowledgeStore::from_parts(None, vec![], vec![sample_skill()]);
        assert!(store.match_skill("帮我换主题成 Tokyo Night").is_some());
        assert!(store.match_skill("今天午饭吃什么").is_none());

        let mut risky = sample_skill();
        risky.risk = RiskLevel::High;
        let store = KnowledgeStore::from_parts(None, vec![], vec![risky]);
        assert!(store.match_skill("帮我换主题").is_none(), "高风险不得直达");

        // 草稿（未过人审）即便低风险也不得执行
        let mut draft = sample_skill();
        draft.status = SkillStatus::Draft;
        let store = KnowledgeStore::from_parts(None, vec![], vec![draft]);
        assert!(store.match_skill("帮我换主题").is_none(), "草稿不得直达");
    }

    #[test]
    fn pitfall_match_skips_retired() {
        let pitfall = sample_experience(ExperienceKind::Pitfall, Verdict::Rollback);
        let store = KnowledgeStore::from_parts(None, vec![pitfall.clone()], vec![]);
        assert!(store.match_pitfall("帮我换主题").is_some());

        let mut retired = pitfall;
        retired.lifecycle = ExpLifecycle::Retired;
        let store = KnowledgeStore::from_parts(None, vec![retired], vec![]);
        assert!(store.match_pitfall("帮我换主题").is_none());
    }

    #[test]
    fn gate_rejects_untrusted_feedback() {
        let mut experience = sample_experience(ExperienceKind::Success, Verdict::Rollback);
        experience.evidence[0].verdict = Verdict::Rollback;
        let context = GateContext {
            rolled_back: true,
            acceptance_passed: true,
            counterfactual_confirmed: true,
            samples: 5,
            new_tasks_benefited: 3,
        };
        assert_eq!(
            gate(&experience, &context),
            GateResult::Hold(Gate::FeedbackTrust)
        );
    }

    #[test]
    fn gate_rejects_missing_attribution_evidence() {
        // 证据指向 generation 0（无具体账本条目）→ 门② 归因不成立
        let mut experience = sample_experience(ExperienceKind::Success, Verdict::Ok);
        experience.evidence[0].generation = 0;
        let context = GateContext {
            rolled_back: false,
            acceptance_passed: true,
            counterfactual_confirmed: true,
            samples: 5,
            new_tasks_benefited: 3,
        };
        assert_eq!(
            gate(&experience, &context),
            GateResult::Hold(Gate::Attribution)
        );

        // 证据完整但反事实未确认，同样停在门②
        let experience = sample_experience(ExperienceKind::Success, Verdict::Ok);
        let context = GateContext {
            rolled_back: false,
            acceptance_passed: true,
            counterfactual_confirmed: false,
            samples: 5,
            new_tasks_benefited: 3,
        };
        assert_eq!(
            gate(&experience, &context),
            GateResult::Hold(Gate::Attribution)
        );
    }

    #[test]
    fn gate_rejects_missing_boundary() {
        let mut experience = sample_experience(ExperienceKind::Success, Verdict::Ok);
        experience.boundary = String::new();
        let context = GateContext {
            rolled_back: false,
            acceptance_passed: true,
            counterfactual_confirmed: true,
            samples: 5,
            new_tasks_benefited: 3,
        };
        assert_eq!(
            gate(&experience, &context),
            GateResult::Hold(Gate::Abstraction)
        );
    }

    #[test]
    fn gate_rejects_no_subsequent_benefit() {
        let experience = sample_experience(ExperienceKind::Success, Verdict::Ok);
        let context = GateContext {
            rolled_back: false,
            acceptance_passed: true,
            counterfactual_confirmed: true,
            samples: 5,
            new_tasks_benefited: 1,
        };
        assert_eq!(
            gate(&experience, &context),
            GateResult::Hold(Gate::SubsequentBenefit)
        );
    }

    #[test]
    fn gate_passes_with_all_evidence() {
        let experience = sample_experience(ExperienceKind::Success, Verdict::Ok);
        let context = GateContext {
            rolled_back: false,
            acceptance_passed: true,
            counterfactual_confirmed: true,
            samples: 3,
            new_tasks_benefited: 2,
        };
        assert_eq!(gate(&experience, &context), GateResult::Pass);
    }

    #[test]
    fn parse_skill_md_reads_frontmatter() {
        let dir = std::env::temp_dir().join(format!("aos-mind-skill-{}", std::process::id()));
        let skill_dir = skills_draft_dir(&dir).join("aos-theme-change");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let body = "---\nname: aos-theme-change\ndescription: 换主题\nrisk: low\nstatus: active\norigin: distilled\nsuccess: 7\nfailure: 1\nservice_success: 4\nservice_failure: 1\ntasks: 3\ngeneralized: 1\ntrigger: [换主题, theme]\nsource_generations: [3, 7]\npitfalls: [目标包不存在会回退]\nsteps: [WillPatch, 校验]\n---\n正文\n";
        std::fs::write(skill_dir.join("SKILL.md"), body).unwrap();

        let store = KnowledgeStore::load(&dir);
        assert_eq!(store.skills.len(), 1);
        let skill = &store.skills[0];
        assert_eq!(skill.name, "aos-theme-change");
        assert_eq!(skill.risk, RiskLevel::Low);
        assert_eq!(skill.status, SkillStatus::Active);
        assert_eq!(skill.success, 7);
        // G4 服役字段
        assert_eq!(skill.service_success, 4);
        assert_eq!(skill.service_failure, 1);
        assert_eq!(skill.tasks, 3);
        assert_eq!(skill.generalized, 1);
        assert_eq!(skill.source_generations, vec![3, 7]);
        assert_eq!(skill.trigger, vec!["换主题".to_string(), "theme".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_skill_md_hold_service_maps_draft() {
        // G4：hold:service（服役降级）映射 Draft，直达器自动停用
        let dir = std::env::temp_dir().join(format!("aos-mind-svc-{}", std::process::id()));
        let skill_dir = skills_draft_dir(&dir).join("aos-degraded");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let body = "---\nname: aos-degraded\ndescription: 劣化技能\nrisk: low\nstatus: hold:service\norigin: distilled\nsuccess: 3\nservice_success: 1\nservice_failure: 1\ntasks: 1\ngeneralized: 0\n---\n正文\n";
        std::fs::write(skill_dir.join("SKILL.md"), body).unwrap();
        let store = KnowledgeStore::load(&dir);
        assert_eq!(store.skills.len(), 1);
        let skill = &store.skills[0];
        assert_eq!(skill.status, SkillStatus::Draft);
        assert!(!skill.executable(), "hold:service 不得直达执行");
        // 旧版 SKILL.md（无服役字段）向后兼容：缺省 0
        let dir2 = std::env::temp_dir().join(format!("aos-mind-old-{}", std::process::id()));
        let skill_dir2 = skills_draft_dir(&dir2).join("aos-legacy");
        std::fs::create_dir_all(&skill_dir2).unwrap();
        let legacy = "---\nname: aos-legacy\ndescription: 旧版\nrisk: low\nstatus: active\norigin: distilled\nsuccess: 2\n---\n正文\n";
        std::fs::write(skill_dir2.join("SKILL.md"), legacy).unwrap();
        let store2 = KnowledgeStore::load(&dir2);
        assert_eq!(store2.skills[0].service_success, 0);
        assert_eq!(store2.skills[0].tasks, 0);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    /// aos-distill（严格链 C 工具）产出的 SKILL.md（status: retired）与 Experience 行
    /// （verdict: failed）必须能被同一套 Rust 契约读回；retired 映射为 Draft → 不可执行。
    #[test]
    fn parses_aos_distill_outputs() {
        let dir = std::env::temp_dir().join(format!("aos-mind-distill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let skill_dir = skills_draft_dir(&dir).join("aos-fix-goal-exec-fixme");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let body = "---\nname: aos-fix-goal-exec-fixme\ndescription: 修复目标规则 fixme 的 exec 动作失败：核对命令/权限/依赖并重新触发验证。当规则 fixme 告警时使用。\norigin: distilled\nrisk: low\nstatus: retired\nsuccess: 3\nfailure: 2\ntrigger: [fixme, 修复目标 fixme]\nsource_generations: [2, 5, 6, 7, 10]\npitfalls: [目标规则 fixme 的 exec 动作失败（exit=3 ok=0）]\nsteps: [运行 aos-goald --state-dir /var/lib/aos/goal list, 核对 events.jsonl]\n---\n# 步骤\n";
        std::fs::write(skill_dir.join("SKILL.md"), body).unwrap();
        let store = KnowledgeStore::load(&dir);
        assert_eq!(store.skills.len(), 1);
        let skill = &store.skills[0];
        assert_eq!(skill.name, "aos-fix-goal-exec-fixme");
        assert_eq!(skill.status, SkillStatus::Draft, "retired 必须映射为 Draft");
        assert!(!skill.executable(), "失效技能不得可执行");
        assert_eq!(skill.success, 3);
        assert_eq!(skill.failure, 2);
        assert_eq!(skill.source_generations, vec![2, 5, 6, 7, 10]);
        assert_eq!(skill.trigger[0], "fixme");

        let exp_line = r#"{"id":"b73a996848064058","layer":"reflection","kind":"pitfall","subject":"goal.exec.fixme","situation":"目标规则 fixme 的 exec 动作失败（exit=3 ok=0）","action":"exit 3","outcome":"exec exit=3 ok=0","boundary":"仅在目标规则 fixme 的 exec 动作返回非零时适用","evidence":[{"generation":2,"verdict":"failed","ts":"2026-12-23T04:26:42Z"}],"effect_score":-1.0,"upvotes":0,"downvotes":1,"lifecycle":"candidate","valid_from_generation":2,"last_hit_generation":2,"confidence":0.0,"ts":"2026-12-23T08:57:14Z"}"#;
        let exp: Experience = serde_json::from_str(exp_line).expect("aos-distill 经验行应可反序列化");
        assert_eq!(exp.evidence[0].verdict, Verdict::Failed);
        assert_eq!(exp.lifecycle, ExpLifecycle::Candidate);
        assert_eq!(exp.kind, ExperienceKind::Pitfall);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 包 E 契约：`aos-caps discover` 产出的 manifest.jsonl 每行应可反序列化，
    /// 且可用项能投影到现有 `Capability` / `MindQuery::Capability`，不改动既有 API 语义。
    #[test]
    fn parses_aos_caps_manifest_jsonl() {
        let jsonl = concat!(
            r#"{"name":"body_temp_c","kind":"sensor","source":"aos-body-bridge","available":1,"detail":"/run/aos/body/temp_c"}"#,
            "\n",
            r#"{"name":"disk_free_mb","kind":"sensor","source":"statvfs","available":1,"detail":""}"#,
            "\n",
            r#"{"name":"notify.phone-lan","kind":"channel","source":"notify-lan.json","available":0,"detail":"not configured"}"#,
            "\n",
        );
        let entries: Vec<CapsManifestEntry> = jsonl
            .lines()
            .map(|line| serde_json::from_str(line).expect("manifest.jsonl 行应可反序列化"))
            .collect();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "body_temp_c");
        assert_eq!(entries[0].kind, "sensor");
        assert_eq!(entries[0].source, "aos-body-bridge");
        assert_eq!(entries[0].available, 1);
        assert_eq!(entries[2].name, "notify.phone-lan");
        assert_eq!(entries[2].available, 0);

        let mut mind = sample_mind();
        mind.capabilities
            .extend(entries.iter().filter(|e| e.available == 1).map(|e| Capability {
                name: e.name.clone(),
                will_path: None,
                risk: RiskLevel::Low,
                origin: e.source.clone(),
            }));
        let slice = mind.query(&MindQuery::Capability("body_temp_c".into()));
        assert_eq!(slice.facts.len(), 1);
        assert!(slice.facts[0].contains("aos-body-bridge"));
        assert!(mind
            .query(&MindQuery::Capability("notify.phone-lan".into()))
            .facts
            .is_empty());
    }

    /// 包 E 契约：will 账本的审计-only 命名空间 `cap.grant.*` / `cap.release.*` /
    /// `notify.delivery.*` 与 aos-core schema_version=2 行格式一致（含哈希链字段，不写 state.toml）。
    #[test]
    fn parses_aos_caps_will_ledger_rows() {
        let rows = [
            (r#"{"schema_version":2,"generation":31,"ts":1766500000,"ts_kind":"abs","body_id":"657370333263332d3031","actor":"root","path":"cap.grant.disk_free_mb","old":"","new":"rule=qemu-e-rule","reason":"qemu-e","prev_hash":"0000000000000000","hash":"a1b2c3d4e5f60718"}"#, "cap.grant.disk_free_mb"),
            (r#"{"schema_version":2,"generation":32,"ts":1766500001,"ts_kind":"abs","body_id":"657370333263332d3031","actor":"root","path":"cap.release.disk_free_mb","old":"","new":"rule=qemu-e-rule","reason":"qemu-e","prev_hash":"a1b2c3d4e5f60718","hash":"1122334455667788"}"#, "cap.release.disk_free_mb"),
            (r#"{"schema_version":2,"generation":33,"ts":1766500002,"ts_kind":"abs","body_id":"657370333263332d3031","actor":"system","path":"notify.delivery.dlv-1766500002-1","old":"","new":"status=delivered","reason":"phone-lan","prev_hash":"1122334455667788","hash":"8877665544332211"}"#, "notify.delivery.dlv-1766500002-1"),
            // 含冒号的 cap 名映射为下划线（svc:aos-inference → cap.grant.svc_aos-inference）
            (r#"{"schema_version":2,"generation":34,"ts":1766500003,"ts_kind":"abs","body_id":"657370333263332d3031","actor":"agent","path":"cap.grant.svc_aos-inference","old":"","new":"rule=qemu-svc","reason":"auto","prev_hash":"8877665544332211","hash":"0011223344556677"}"#, "cap.grant.svc_aos-inference"),
        ];
        let prefixes = ["cap.grant.", "cap.release.", "notify.delivery."];
        for (line, expected_path) in rows {
            let v: serde_json::Value =
                serde_json::from_str(line).expect("will.jsonl 审计行应为 JSON");
            assert_eq!(v["schema_version"], 2);
            assert_eq!(v["path"], expected_path);
            let path = v["path"].as_str().unwrap();
            assert!(prefixes.iter().any(|p| path.starts_with(p)));
            let suffix = &path[path.rfind('.').unwrap() + 1..];
            assert!(!suffix.is_empty() && suffix.len() <= 48);
            assert!(suffix.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
            }));
            assert_eq!(v["prev_hash"].as_str().unwrap().len(), 16);
            assert_eq!(v["hash"].as_str().unwrap().len(), 16);
            assert!(v["actor"].as_str().is_some() && v["reason"].as_str().is_some());
        }
    }

    /// 包 E 契约：`aos-notify-d --once` 产出 delivery.jsonl 的投递结果行。
    #[test]
    fn parses_aos_notify_delivery_row() {
        let line = r#"{"delivery_id":"dlv-qemu-e-1","channel":"phone-lan","status":"delivered","attempts":1,"http_status":200,"ts":1766500002,"rule":"qemu-e-rule"}"#;
        let v: serde_json::Value =
            serde_json::from_str(line).expect("delivery.jsonl 行应为 JSON");
        assert_eq!(v["status"], "delivered");
        assert_eq!(v["channel"], "phone-lan");
        assert_eq!(v["http_status"], 200);
        assert_eq!(v["attempts"], 1);
    }

    #[test]
    fn project_mind_writes_readable_current_json() {
        let dir = std::env::temp_dir().join(format!("aos-mind-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut will = crate::will::WillStore::open(&dir).expect("打开意志账本");
        will.patch(
            "theme.package",
            "agent",
            serde_json::json!("Tokyo Night"),
            "user requested",
        )
        .expect("patch 成功");

        // 投影前：load 读不到 mind（只有兜底）
        let before = KnowledgeStore::load(&dir);
        assert!(before.mind.is_none(), "未投影时不应有 current.json");

        let mind = project_mind(&dir, &will, "2026-12-18T00:00:00Z").expect("投影成功");
        assert_eq!(mind.config.theme, "Tokyo Night");
        assert_eq!(mind.generation, 1);
        assert_eq!(mind.observed_at, "2026-12-18T00:00:00Z");
        assert!(dir.join(MIND_FILE).exists(), "投影必须落盘 current.json");

        // 投影后：load 直接读回，不依赖 with_will_fallback
        let after = KnowledgeStore::load(&dir);
        let loaded = after.mind.as_ref().expect("load 应读到投影的 mind");
        assert_eq!(loaded.config.theme, "Tokyo Night");
        assert_eq!(loaded.generation, 1);
        assert_eq!(loaded.identity.name, "atlas");
        assert_eq!(
            after.query(&MindQuery::Field("theme".into())).facts,
            vec!["theme=Tokyo Night".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_mind_rewrites_atomically_and_tracks_generation() {
        let dir = std::env::temp_dir().join(format!("aos-mind-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut will = crate::will::WillStore::open(&dir).expect("打开意志账本");
        for value in ["Nord", "Dracula"] {
            will.patch("theme.package", "agent", serde_json::json!(value), "switch")
                .expect("patch 成功");
        }
        project_mind(&dir, &will, "2026-12-18T00:00:00Z").expect("首次投影");
        project_mind(&dir, &will, "2026-12-18T00:01:00Z").expect("二次投影");

        let loaded = KnowledgeStore::load(&dir);
        let mind = loaded.mind.as_ref().expect("读回 mind");
        assert_eq!(mind.config.theme, "Dracula");
        assert_eq!(mind.generation, 2);
        assert_eq!(mind.observed_at, "2026-12-18T00:01:00Z");
        assert!(
            !dir.join("mind/current.json.tmp").exists(),
            "临时文件必须被 rename 掉"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 包 G5 契约：`aos-plan` 的 tab 格式 plan 文件应能读回为 PlanSummary，
    /// 且桌面视图行/终态判定/JSON 缺省字段向后兼容成立。
    #[test]
    fn parses_aos_plan_file() {
        let dir = std::env::temp_dir().join(format!("aos-mind-plan-{}", std::process::id()));
        let plan_dir = dir.join(PLAN_DIR);
        std::fs::create_dir_all(&plan_dir).unwrap();
        // 与 build/agent-core/aos-plan.c plan_write() 完全同格式
        let body = concat!(
            "plan\tp42\ttitle=演示计划\tcreated=1735689600\tstatus=failed\n",
            "step\t1\tkind=goal-rule\ttarget=--sensor uptime_s --op > --threshold 0 --action log --id pr1\tverify=goal-present:pr1\tretry=0\tonfail=abort\tstate=ok\tts=1735689601\n",
            "step\t2\tkind=notify\ttarget=完成\tverify=none\tretry=0\tonfail=abort\tstate=fail\tts=1735689602\n",
            "step\t3\tkind=notify\ttarget=收尾\tverify=none\tretry=0\tonfail=abort\tstate=skipped\tts=0\n",
        );
        let file = plan_dir.join("p42.plan");
        std::fs::write(&file, body).unwrap();

        let summary = parse_plan_file(&file).expect("plan 文件应可解析");
        assert_eq!(summary.id, "p42");
        assert_eq!(summary.title, "演示计划");
        assert_eq!(summary.status, "failed");
        assert_eq!(summary.steps_total, 3);
        assert_eq!(summary.steps_ok, 1);
        assert_eq!(summary.steps_fail, 1, "skipped 不得计入 fail");
        assert_eq!(summary.view_line(), "PLAN p42 failed 1/3");
        assert!(summary.is_terminal());

        let loaded = load_plan_summaries(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0], summary);

        // 缺头行/坏目录 fail-closed
        std::fs::write(plan_dir.join("broken.plan"), "step\t1\tstate=ok\n").unwrap();
        assert!(parse_plan_file(&plan_dir.join("broken.plan")).is_none());
        assert_eq!(load_plan_summaries(&dir).len(), 1, "坏文件不得污染摘要列表");
        std::fs::write(plan_dir.join("ignored.txt"), "junk").unwrap();
        assert_eq!(load_plan_summaries(&dir).len(), 1, "非 .plan 文件应忽略");

        // serde 全 default：旧基线空对象不报错
        let empty: PlanSummary = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, PlanSummary::default());
        let partial: PlanSummary = serde_json::from_str(r#"{"id":"p1","status":"done"}"#).unwrap();
        assert_eq!(partial.id, "p1");
        assert_eq!(partial.steps_total, 0);
        assert_eq!(partial.view_line(), "PLAN p1 done 0/0");

        let empty_dir = std::env::temp_dir().join(format!("aos-mind-noplan-{}", std::process::id()));
        assert!(load_plan_summaries(&empty_dir).is_empty(), "缺 plan 目录返回空");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
