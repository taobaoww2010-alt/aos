//! agent 控制循环：知识直达优先，只有歧义才调 LLM。
//!
//! 对应可塑层设计文档 §6.4（`aos-malleable-layer-deep-dive-2026-12-09.md:1043-1093`）：
//! LLM 从「中心」降为「被调用的逻辑单元」。本模块是**纯函数**分类器，不碰网络、
//! 不碰 IPC，因此可独立单测；真正的执行（发 WillPatch / 调引擎）在 `main.rs`。
//!
//! 路由顺序（安全优先）：
//! 1. 纯知识查询 → 用心智模型直接答（无副作用）；
//! 2. 命中已激活的低风险 skill 且能从输入解析出目标值 → 直达执行；
//! 3. 命中已知坑 → 警告并引用账本证据；
//! 4. 回滚指令（「回滚到第 N 代」）→ 发 `WillRollback`（一句话改系统且可回滚）；
//! 5. 长期目标（「磁盘剩余少于 200MB 提醒我」）→ 解析成 `aos-goald` 规则并直达写入；
//! 6. 其余（歧义/新情况/需推理）→ 交给 LLM，只带相关切片。

use aos_ipc::mind::{DistilledSkill, KnowledgeStore, MindQuery, RiskLevel, SkillStatus};

/// 长期目标（主动监测）指令：一句话让 OS 主体自己盯，执行器在 `main.rs`
///（调 `/usr/bin/aos-goald --state-dir /var/lib/aos/goal ...`），不经过 LLM。
#[derive(Debug, Clone, PartialEq)]
pub enum GoalCommand {
    /// 新增/更新一条监测规则（规则由 aos-goald 持久化并跨重启）
    Add {
        id: String,
        sensor: String,
        op: String,
        threshold: i64,
        for_s: i64,
        cooldown_s: i64,
        action: String,
        message: String,
        reply: String,
    },
    /// 列出当前长期目标
    List,
    /// 按 id 取消长期目标
    Remove { id: String, reply: String },
}

/// 能力/授权（包 F）：自然语言 → aos-caps 指令，执行器在 `main.rs`
///（调 `/usr/bin/aos-caps --state-dir ...`），不经过 LLM。
#[derive(Debug, Clone, PartialEq)]
pub enum CapCommand {
    /// 查看能力清单与租约状态（aos-caps status）
    List,
    /// 给长期目标规则授权一项能力（aos-caps grant）
    Grant { rule: String, cap: String, reply: String },
    /// 释放某个长期目标规则的全部能力租约（aos-caps release）
    Release { rule: String, reply: String },
}

/// G5 多步计划的一个步骤（与 `aos-plan` 的 `kind` 一一对应）。
///
/// `target` 是传给 `aos-plan new --step-target` 的字串，禁止 tab/换行/`|`
///（与严格链 plan 文件的 fail-closed 字符集合一致）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlanStep {
    /// goal-rule | skill-direct | recipe-apply | notify
    pub kind: &'static str,
    pub target: String,
    /// verify 谓词：none | file-exists:<path> | goal-present:<id> | recipe-status:<want>
    pub verify: String,
}

/// 一条输入的处理路由
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// G5 多步计划：由调用方驱动 aos-plan（new → run），不调用模型
    PlanRun {
        id: String,
        title: String,
        steps: Vec<PlanStep>,
        reply: String,
    },
    /// 纯知识查询：直接回复，不调用模型
    DirectAnswer { reply: String },
    /// 命中已沉淀的问答知识（`learn::context_block`）：直接带回，不调用模型
    KnownAnswer { reply: String },
    /// 命中可执行 skill：由调用方发 WillPatch，本路由带目标路径与值
    DirectSkill {
        skill: DistilledSkill,
        will_path: String,
        new_value: String,
        reply: String,
    },
    /// 命中已知坑：警告并附证据
    Pitfall { reply: String },
    /// 回滚指令：由调用方发 `Request::WillRollback`（账本追加新条目，可再回滚）
    Rollback { to_generation: u64, reply: String },
    /// 长期目标指令：由调用方驱动 aos-goald（新增/列表/取消），不调用模型
    Goal { command: GoalCommand },
    /// 能力/授权指令：由调用方驱动 aos-caps（查看/授权/释放），不调用模型
    Capability { command: CapCommand },
    /// 需要 LLM：携带相关切片作为 context
    Llm { context: String },
}

impl Route {
    /// 是否能在没有 LLM 的情况下完成
    pub fn is_direct(&self) -> bool {
        !matches!(self, Route::Llm { .. })
    }
}

/// 该路由是否需要 LLM 引擎。
///
/// 这是「LLM 从中心降为兜底」的可测判据：只有 `Llm` 依赖引擎，
/// 其余路由在 `engine.health() == false` 时仍应给出答案。
pub fn requires_engine(route: &Route) -> bool {
    matches!(route, Route::Llm { .. })
}

/// 纯查询关键词 → 心智字段名
fn query_field(prompt: &str) -> Option<&'static str> {
    let lowered = prompt.to_lowercase();
    // 1) 配置 / 身份 / 账本类纯查询：任何措辞都优先直达
    const RULES: &[(&[&str], &str)] = &[
        (&["什么主题", "当前主题", "主题是什么", "用的是哪个主题", "theme"], "theme"),
        (&["什么语言", "当前语言", "语言是什么", "locale"], "locale"),
        (&["哪些skill", "哪些技能", "装了哪些技能", "skills"], "skills"),
        (&["你是谁", "什么身份", "identity"], "identity"),
        (&["generation", "第几代", "账本到哪"], "generation"),
        (&["显示模式", "分辨率", "display"], "display"),
        (&["机器状态", "系统状态", "当前状态", "status"], "status"),
    ];
    for (keywords, field) in RULES {
        if keywords.iter().any(|keyword| lowered.contains(keyword)) {
            return Some(field);
        }
    }
    // 2) 运行态查询（内存/磁盘/负载/运行时间/主机/内核/模型/服务/能力/目标/计划/经验）。
    //    只在「像在做查询」时接管：带目标/授权/回滚/配置变更话术的句子必须继续走各自
    //    路由（如「磁盘剩余少于 200MB 提醒我」→ Goal、「先设规则 … --sensor uptime_s」
    //    → PlanRun、「查看能力」→ Capability、「换成 X」→ DirectSkill）。
    const NON_QUERY: &[&str] = &[
        "提醒", "通知", "目标", "规则", "监测", "监控", "守护", "授权", "许可", "允许",
        "授予", "释放", "撤销", "回收", "回滚", "恢复到", "回退", "先设", "换成", "改成",
        "改为", "设为", "设置为", "设置",
    ];
    if NON_QUERY.iter().any(|word| prompt.contains(word)) {
        return None;
    }
    const SYSTEM_RULES: &[(&[&str], &str)] = &[
        (&["内存", "memory"], "memory"),
        (&["磁盘", "硬盘", "根分区", "disk"], "disk"),
        (&["负载", "loadavg"], "load"),
        (&["运行了多久", "运行多久", "运行时间", "开机多久", "开机时长", "uptime"], "uptime"),
        (&["主机名", "hostname"], "hostname"),
        (&["内核", "kernel"], "kernel"),
        (&["什么模型", "哪个模型", "用的模型", "模型是", "model"], "model"),
        (&["哪些服务", "服务状态", "运行的服务", "services"], "services"),
        (
            &[
                "你有什么能力", "你能做什么", "你能干什么", "你会什么", "有什么能力",
                "能力清单", "capabilities",
            ],
            "caps",
        ),
        // 目标列表仍由 extract_goal 走 aos-goald（真实规则清单，信息更全）；这里只留计数场景
        (&["几个目标", "多少条目标", "goal 数量"], "goals"),
        (&["哪些计划", "计划列表", "plans"], "plans"),
        (&["哪些经验", "学到了什么", "经验", "experiences"], "experiences"),
    ];
    for (keywords, field) in SYSTEM_RULES {
        if keywords.iter().any(|keyword| lowered.contains(keyword)) {
            return Some(field);
        }
    }
    None
}

/// 用心智模型回答纯查询；无快照时返回 None（回退 LLM）
fn answer_field(knowledge: &KnowledgeStore, field: &str) -> Option<String> {
    let mind = knowledge.mind.as_ref()?;
    if field == "status" {
        let mut facts = Vec::new();
        for name in ["theme", "dark", "locale", "generation"] {
            if let Some(value) = mind.field(name) {
                facts.push(format!("{name}={value}"));
            }
        }
        if facts.is_empty() {
            return None;
        }
        let mut reply = format!("当前机器状态：{}", facts.join("，"));
        if mind.system.observed() {
            reply.push_str(&format!("\n{}", mind.system_summary()));
        }
        return Some(reply);
    }
    let slice = knowledge.query(&MindQuery::Field(field.to_string()));
    let Some(fact) = slice.facts.first() else {
        return None;
    };
    // 运行态字段给一句人话（标签 + 值），配置字段保持原有口径
    let label = match field {
        "memory" => "内存",
        "disk" => "磁盘",
        "load" => "负载",
        "uptime" | "uptime_s" => "已运行",
        "hostname" => "主机名",
        "kernel" => "内核",
        "model" => "当前模型",
        "services" => "运行中的服务",
        "goals" => "长期目标",
        "plans" => "计划",
        "skills_active" => "已激活技能",
        "skills_draft" => "草稿技能",
        "experiences" => "沉淀经验",
        "caps" => "能力",
        _ => "",
    };
    if !label.is_empty() {
        let unit = match field {
            "goals" | "plans" | "experiences" => " 条",
            "skills_active" | "skills_draft" => " 个",
            _ => "",
        };
        // 人话标签已经点明字段，去掉 “字段名=” 前缀避免重复
        let prefix = format!("{field}=");
        let value = fact.strip_prefix(prefix.as_str()).unwrap_or(fact);
        return Some(format!(
            "{label}：{value}{unit}（generation {}）",
            slice.generation
        ));
    }
    if field == "system" {
        return Some(format!("{fact}（generation {}）", slice.generation));
    }
    Some(format!("当前 {fact}（generation {}）", slice.generation))
}

/// 从「换成 X / 切换主题为 X」里解析目标值
pub fn extract_value(prompt: &str) -> Option<String> {
    const MARKERS: &[&str] = &[
        "换主题成", "换主题为", "主题换成", "主题改为", "换成", "换为", "切换成", "切换到",
        "改成", "改为", "设为", "设置为",
    ];
    for marker in MARKERS {
        let Some(index) = prompt.find(marker) else {
            continue;
        };
        let rest = prompt[index + marker.len()..].trim();
        let value = rest
            .trim_matches(|ch: char| {
                ch.is_whitespace() || matches!(ch, '。' | '，' | ',' | '！' | '!' | '？' | '?' | '吧')
            })
            .trim_end_matches("主题")
            .trim();
        if !value.is_empty() && value.chars().count() <= 64 {
            return Some(value.to_string());
        }
    }
    None
}

/// 从「回滚到第 N 代 / 回滚 generation N / 撤销上一次」里解析目标 generation。
///
/// 只认显式数字（`WillStore::rollback` 要的是具体 generation，不猜）；无数字返回 None，
/// 让路由继续往下走（最终交给 LLM 澄清），保持 fail-closed。
pub fn extract_rollback_target(prompt: &str) -> Option<u64> {
    const VERBS: &[&str] = &["回滚", "撤销", "恢复到", "退回"];
    if !VERBS.iter().any(|verb| prompt.contains(verb)) {
        return None;
    }
    // 取提示里第一个 1..=u64::MAX 的纯数字串（允许「第 3 代」「generation 3」「#3」）
    let digits: String = prompt
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u64>().ok().filter(|value| *value > 0)
}

/// 传感器数值单位（决定阈值换算到 aos-goald 内部单位）
#[derive(Debug, Clone, Copy, PartialEq)]
enum GoalUnit {
    /// MiB（disk_free_mb / mem_avail_mb，支持 GB→×1024）
    Mb,
    /// 百分比（disk_used_pct）
    Percent,
    /// 负载 ×100（load1_c）
    Load,
    /// 摄氏度（temp_c）
    Temp,
    /// 计数（procs）
    Count,
    /// 秒（uptime_s，支持分钟/小时/天）
    Seconds,
}

/// 自然语言传感器短语 → (aos-goald 传感器名, 单位, 短语在文本中的字节位置)
fn goal_sensor(text: &str) -> Option<(&'static str, GoalUnit, usize)> {
    const TABLE: &[(&[&str], &str, GoalUnit)] = &[
        (
            &["磁盘使用率", "硬盘使用率", "磁盘占用率", "磁盘占用", "disk_used_pct"],
            "disk_used_pct",
            GoalUnit::Percent,
        ),
        (
            &["磁盘", "硬盘", "根分区", "根文件系统", "剩余空间", "可用空间", "空间不足", "disk_free_mb"],
            "disk_free_mb",
            GoalUnit::Mb,
        ),
        (
            &["可用内存", "剩余内存", "空闲内存", "内存可用", "memory", "内存", "mem_avail_mb"],
            "mem_avail_mb",
            GoalUnit::Mb,
        ),
        (&["负载", "load"], "load1_c", GoalUnit::Load),
        (
            &[
                "阳台温度", "环境温度", "室外温度", "外部温度", "空气温度", "机身温度",
                "传感器温度", "body_temp_c", "body_temp",
            ],
            "body_temp_c",
            GoalUnit::Temp,
        ),
        (
            &["阳台湿度", "环境湿度", "室外湿度", "空气湿度", "body_hum_pct", "body_hum", "湿度"],
            "body_hum_pct",
            GoalUnit::Percent,
        ),
        (&["温度", "发热", "温控", "temp"], "temp_c", GoalUnit::Temp),
        (&["进程数", "进程", "procs"], "procs", GoalUnit::Count),
        (
            &["开机时长", "开机时间", "运行时间", "运行时长", "uptime"],
            "uptime_s",
            GoalUnit::Seconds,
        ),
        (
            &["推理健康", "推理接口", "健康检查", "health"],
            "http:4096/global/health",
            GoalUnit::Count,
        ),
        (
            &["推理服务", "模型服务", "aos-inference", "inference"],
            "svc:aos-inference",
            GoalUnit::Count,
        ),
    ];
    let lowered = text.to_lowercase();
    let mut best: Option<(&'static str, GoalUnit, usize)> = None;
    for (keys, sensor, unit) in TABLE {
        for key in keys.iter() {
            if let Some(pos) = lowered.find(key) {
                match best {
                    Some((_, _, best_pos)) if best_pos <= pos => {}
                    _ => best = Some((sensor, *unit, pos)),
                }
            }
        }
    }
    best
}

/// 比较词 → aos-goald 运算符；无比较词按传感器语义给缺省（剩余类盯下限，其余盯上限）
fn goal_op(text: &str, sensor: &str) -> String {
    const LE: &[&str] = &["小于等于", "低于等于", "不超过", "不高于", "≤", "<="];
    const GE: &[&str] = &["大于等于", "不低于", "不少于", "至少", "≥", ">="];
    const NE: &[&str] = &["不等于", "不是", "不为", "!="];
    const LT: &[&str] = &["小于", "少于", "低于", "不足", "不到", "不够", "以下", "<"];
    const GT: &[&str] = &["大于", "超过", "高于", "超出", "多于", "以上", ">"];
    if NE.iter().any(|key| text.contains(key)) {
        return "!=".to_string();
    }
    if LE.iter().any(|key| text.contains(key)) {
        return "<=".to_string();
    }
    if GE.iter().any(|key| text.contains(key)) {
        return ">=".to_string();
    }
    if LT.iter().any(|key| text.contains(key)) {
        return "<".to_string();
    }
    if GT.iter().any(|key| text.contains(key)) {
        return ">".to_string();
    }
    match sensor {
        "disk_free_mb" | "mem_avail_mb" => "<",
        s if s.starts_with("svc:") || s.starts_with("http:") => "==",
        _ => ">",
    }
    .to_string()
}

/// 从文本里取第一个数字（允许一个小数点），返回 (值, 数字结束后的字节偏移)
fn first_number(text: &str) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            return text[start..i].parse::<f64>().ok().map(|value| (value, i));
        }
        i += 1;
    }
    None
}

/// 取数字后面的单位词（最长匹配优先：mb/min/gb 先于 m/g）
fn unit_after(rest: &str) -> String {
    let lowered = rest.trim_start().to_lowercase();
    const UNITS: &[&str] = &[
        "gb", "mb", "kb", "min", "小时", "分钟", "秒", "℃", "%", "度", "个", "天", "h", "g", "m",
        "s", "k",
    ];
    for unit in UNITS {
        if lowered.starts_with(unit) {
            return (*unit).to_string();
        }
    }
    String::new()
}

/// 阈值换算到 aos-goald 内部单位（MB/GB、百分比、负载×100、秒/分钟/小时/天）
fn goal_threshold(value: f64, unit: &str, kind: GoalUnit) -> i64 {
    let scaled = match kind {
        GoalUnit::Mb => match unit {
            "gb" | "g" => value * 1024.0,
            "kb" | "k" => value / 1024.0,
            _ => value,
        },
        GoalUnit::Load => value * 100.0,
        GoalUnit::Seconds => match unit {
            "分钟" | "min" => value * 60.0,
            "小时" | "h" => value * 3600.0,
            "天" => value * 86400.0,
            _ => value,
        },
        GoalUnit::Percent | GoalUnit::Temp | GoalUnit::Count => value,
    };
    scaled.round() as i64
}

/// 时间长度换算（只认时间单位；「持续低于 200MB」这种阈值表达不算时长）
fn duration_seconds(value: f64, unit: &str) -> Option<i64> {
    let scaled = match unit {
        "秒" | "s" => value,
        "分钟" | "min" => value * 60.0,
        "小时" | "h" => value * 3600.0,
        "天" => value * 86400.0,
        _ => return None,
    };
    Some(scaled.round() as i64)
}

/// 「持续 10 秒 / 连续 2 分钟」→ for_s（去抖窗口）
fn goal_for_seconds(text: &str) -> i64 {
    for marker in ["持续", "连续"] {
        if let Some(pos) = text.find(marker) {
            let rest = &text[pos + marker.len()..];
            if let Some((value, end)) = first_number(rest) {
                let unit = unit_after(&rest[end..]);
                if let Some(seconds) = duration_seconds(value, &unit) {
                    return seconds;
                }
            }
        }
    }
    0
}

/// 「每小时 / 每 5 分钟 / 每天」→ cooldown_s；缺省 600s
fn goal_cooldown_seconds(text: &str) -> i64 {
    const DEFAULT_COOLDOWN_S: i64 = 600;
    let Some(pos) = text.find('每') else {
        return DEFAULT_COOLDOWN_S;
    };
    let rest = text[pos + '每'.len_utf8()..].trim_start();
    for (word, seconds) in [
        ("小时", 3600i64),
        ("分钟", 60),
        ("天", 86400),
        ("周", 604800),
        ("秒", 1),
    ] {
        if rest.starts_with(word) {
            return seconds;
        }
    }
    if let Some((value, end)) = first_number(rest) {
        let unit = unit_after(&rest[end..]);
        if let Some(seconds) = duration_seconds(value, &unit) {
            return seconds;
        }
    }
    DEFAULT_COOLDOWN_S
}

/// 从「取消提醒 goal-xxx」里取 id（含 - 或 _ 的 ASCII 标识符）
fn ascii_id_token(text: &str) -> Option<String> {
    text.split(|ch: char| {
        ch.is_whitespace()
            || matches!(ch, '，' | '。' | '：' | ':' | ',' | '！' | '!' | '"' | '「' | '」' | '“' | '”')
    })
    .find(|token| {
        token.len() >= 3
            && token
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            && (token.contains('-') || token.contains('_'))
    })
    .map(str::to_string)
}

fn goal_sensor_abbrev(sensor: &str) -> &'static str {
    match sensor {
        "disk_free_mb" => "disk-free",
        "disk_used_pct" => "disk-used",
        "mem_avail_mb" => "mem-avail",
        "load1_c" => "load",
        "temp_c" => "temp",
        "body_temp_c" => "body-temp",
        "body_hum_pct" => "body-hum",
        "procs" => "procs",
        "svc:aos-inference" => "svc-infer",
        "http:4096/global/health" => "infer-health",
        _ => "uptime",
    }
}

fn goal_op_word(op: &str) -> &'static str {
    match op {
        "<" => "lt",
        "<=" => "le",
        ">" => "gt",
        ">=" => "ge",
        "==" => "eq",
        _ => "ne",
    }
}

/// 自然语言 → 长期目标指令。非目标话术一律返回 None（继续后面的路由，fail-closed）。
pub fn extract_goal(prompt: &str) -> Option<GoalCommand> {
    let text = prompt.trim();
    if text.is_empty() {
        return None;
    }
    let nouns = ["提醒", "目标", "规则", "监测", "监控", "守护"];

    // 1) 列表：「查看提醒列表」「有哪些监测规则」
    let list_verbs = [
        "有哪些", "列表", "列出", "列一下", "查看", "看看", "所有", "清单", "有什么", "多少",
    ];
    if nouns.iter().any(|noun| text.contains(noun))
        && list_verbs.iter().any(|verb| text.contains(verb))
    {
        return Some(GoalCommand::List);
    }

    // 2) 取消：「取消提醒 goal-disk-free-lt-200」（无明确 id 不猜，交给后续路由）
    let remove_verbs = ["取消", "删除", "删掉", "移除", "去掉"];
    if remove_verbs.iter().any(|verb| text.contains(verb))
        && nouns.iter().any(|noun| text.contains(noun))
    {
        return ascii_id_token(text).map(|id| GoalCommand::Remove {
            reply: format!("已取消长期目标「{id}」（aos-goald 规则与冷却状态一并移除）。"),
            id,
        });
    }

    // 3) 新增：必须有意图词 + 传感器 + 数字阈值
    let intent = [
        "提醒", "通知", "告警", "报警", "预警", "监测", "监控", "盯着", "守护", "关注",
    ];
    if !intent.iter().any(|word| text.contains(word)) {
        return None;
    }
    let (sensor, kind, sensor_pos) = goal_sensor(text)?;
    // 阈值优先取传感器短语之后的第一个数字（避免「每天 9 点磁盘低于 200MB」误取 9）
    let tail = &text[sensor_pos..];
    let (value, end) = first_number(tail).or_else(|| first_number(text))?;
    let unit = unit_after(&tail[end..]);
    let threshold = goal_threshold(value, &unit, kind);
    let op = goal_op(text, sensor);
    let for_s = goal_for_seconds(text);
    let cooldown_s = goal_cooldown_seconds(text);
    let action = if ["只记录", "记日志", "日志里", "log"].iter().any(|word| text.contains(word)) {
        "log".to_string()
    } else {
        "notify".to_string()
    };
    let id = format!(
        "goal-{}-{}-{}",
        goal_sensor_abbrev(sensor),
        goal_op_word(&op),
        threshold
    );
    let message: String = text.replace(['\n', '\r'], " ").chars().take(100).collect();
    let reply = format!(
        "已设置长期目标「{id}」：{sensor} {op} {threshold}（持续 {for_s}s 才触发，冷却 {cooldown_s}s，动作 {action}）。aos-goald 会持续监测并在触发时写通知；未调用模型。"
    );
    Some(GoalCommand::Add {
        id,
        sensor: sensor.to_string(),
        op,
        threshold,
        for_s,
        cooldown_s,
        action,
        message,
        reply,
    })
}

/// 从文本里切出连续的 ASCII 标识符片段（字母/数字/`-` `_` `.` `:` `/`）。
/// 中文/空白/标点天然作为分隔符，因此「授权 goal-x 使用 disk_free_mb」与
/// 「授权goal-x使用disk_free_mb」都能切出 `goal-x`、`disk_free_mb`。
fn ascii_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        let allowed = ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':' | '/');
        if allowed {
            current.push(ch);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// 是否像规则 id：`goal-` 前缀优先；否则允许含 `-` 的 ASCII 规则名（如 QEMU 用的 `f-rule`）
fn is_rule_token(token: &str) -> bool {
    if token.starts_with("goal-") && token.len() > 5 {
        return true;
    }
    token.len() >= 3
        && token.contains('-')
        && !token.starts_with('-')
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// 是否像能力名：允许 `[A-Za-z0-9_.:-]`，另加 HTTP 探针路径里的 `/`（如 `http:4096/global/health`）
fn is_cap_token(token: &str) -> bool {
    !token.is_empty()
        && token.chars().next().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-' | '/'))
}

/// 自然语言 → 能力/授权指令。非能力/授权话术一律返回 None（继续后面的路由，fail-closed）。
///
/// 注意：不得劫持长期目标话术（「提醒我…」「查看提醒列表」「取消提醒 goal-xxx」）：
/// 列表必须同时含意图词与能力词；释放/授权必须含相应动词 + 规则 id。
pub fn extract_cap(prompt: &str) -> Option<CapCommand> {
    let text = prompt.trim();
    if text.is_empty() {
        return None;
    }
    let lowered = text.to_lowercase();

    // 1) 列表：「查看能力」「能力清单」「授权情况」「有哪些授权」
    let intent_words = [
        "查看", "看看", "有哪些", "列出", "清单", "状态", "多少", "显示", "情况",
    ];
    let cap_words = ["能力", "授权", "租约", "权限", "capability", "leases"];
    if intent_words.iter().any(|word| text.contains(word))
        && cap_words.iter().any(|word| lowered.contains(word))
    {
        return Some(CapCommand::List);
    }

    let tokens = ascii_tokens(text);
    // 规则 id：优先 `goal-` 前缀；否则取含 `-` 的 ASCII 规则名
    let rule = tokens
        .iter()
        .find(|token| token.starts_with("goal-") && token.len() > 5)
        .or_else(|| tokens.iter().find(|token| is_rule_token(token)))
        .cloned();

    // 2) 释放：「释放授权 goal-xxx」「撤销 goal-xxx 的授权」「释放 goal-xxx 的能力」
    let release_verbs = ["释放", "撤销", "收回", "取消授权", "解除"];
    if release_verbs.iter().any(|verb| text.contains(verb)) {
        if let Some(rule) = rule {
            return Some(CapCommand::Release {
                reply: format!(
                    "已释放长期目标「{rule}」的能力授权（引用计数归零的租约已撤销）。"
                ),
                rule,
            });
        }
    }

    // 3) 授权：「授权 goal-xxx 使用 disk_free_mb」「授权 disk_free_mb 给 goal-xxx」
    //    「授权 goal-xxx disk_free_mb」三种语序
    let grant_verbs = ["授权", "许可", "允许", "授予"];
    if grant_verbs.iter().any(|verb| text.contains(verb)) {
        if let Some(rule) = rule {
            let cap = tokens
                .iter()
                .find(|token| {
                    **token != rule && !token.starts_with("goal-") && is_cap_token(token)
                })
                .cloned();
            if let Some(cap) = cap {
                return Some(CapCommand::Grant {
                    reply: format!(
                        "已授权长期目标「{rule}」使用能力 {cap}（写入租约与 will 账本审计）。"
                    ),
                    rule,
                    cap,
                });
            }
        }
    }

    None
}

/// G5 连接词：切分「先…然后…再…最后…」序列。长词在前，避免子串抢占。
const PLAN_JOINERS: &[&str] = &["然后", "接着", "随后", "最后", "之后", "先", "再"];

/// G5 动词 → `aos-plan` 的 step kind（首批四类，一一对应）。
const PLAN_VERBS: &[(&[&str], &str)] = &[
    (&["设规则", "加规则", "设置规则", "建规则", "添加规则"], "goal-rule"),
    (&["执行技能", "用技能", "跑技能", "调用技能", "运行技能"], "skill-direct"),
    (&["改配方", "应用配方", "执行配方", "套用配方"], "recipe-apply"),
    (&["提醒我", "通知我", "发通知", "提醒", "通知"], "notify"),
];

/// plan 字段清洗：禁 tab/nl/`|`/控制字符，去掉首尾空白与中文标点，限长（C 侧 ≤255 字节）。
fn plan_clean(text: &str, cap: usize) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r' | '|') && !c.is_control())
        .take(cap)
        .collect();
    cleaned
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '，' | '、' | '；' | ';' | ',' | '。' | '：')
        })
        .to_string()
}

/// 按连接词把话术切成段（保留出现顺序）；返回空表示不是多步话术。
fn plan_segments(text: &str) -> Vec<String> {
    let mut marks: Vec<(usize, &str)> = Vec::new();
    for word in PLAN_JOINERS {
        let mut off = 0usize;
        while off < text.len() {
            let Some(rel) = text[off..].find(word) else { break };
            let pos = off + rel;
            if !marks.iter().any(|(p, w)| pos >= *p && pos < *p + w.len()) {
                marks.push((pos, word));
            }
            off = pos + word.len();
        }
    }
    marks.sort_by_key(|(pos, _)| *pos);
    let mut segments = Vec::new();
    for (i, (pos, word)) in marks.iter().enumerate() {
        let start = pos + word.len();
        let end = marks.get(i + 1).map(|(p, _)| *p).unwrap_or(text.len());
        if start < end {
            segments.push(plan_clean(&text[start..end], 96));
        }
    }
    segments
}

/// 从段里取 ASCII 动作参数（保留 `>`/`<`/`=`/空格，供 goal-rule 的 `--op` 等使用）。
fn plan_ascii_args(segment: &str) -> String {
    let start = segment.find("--").unwrap_or(segment.len());
    segment[start..]
        .chars()
        .filter(|c| c.is_ascii() && !matches!(c, '\t' | '\n' | '\r' | '|'))
        .take(200)
        .collect::<String>()
        .trim()
        .to_string()
}

/// 段 → 一步。必须恰好命中一类已知动词；目标缺失/歧义一律 None（fail-closed）。
fn plan_step(segment: &str) -> Option<PlanStep> {
    let matched: Vec<&str> = PLAN_VERBS
        .iter()
        .filter(|(words, _)| words.iter().any(|word| segment.contains(word)))
        .map(|(_, kind)| *kind)
        .collect();
    if matched.len() != 1 {
        return None;
    }
    let kind = matched[0];
    let tokens = ascii_tokens(segment);
    let (target, verify) = match kind {
        "goal-rule" => {
            let args = plan_ascii_args(segment);
            if !args.contains("--id") || !args.contains("--sensor") {
                return None;
            }
            let rule = tokens
                .iter()
                .find(|t| t.starts_with("--"))
                .and_then(|_| {
                    // `--id <name>` 的下一个 token 即规则 id
                    tokens.windows(2).find(|w| w[0].as_str() == "--id").map(|w| w[1].clone())
                })
                .unwrap_or_default();
            (args, if rule.is_empty() { "none".to_string() } else { format!("goal-present:{rule}") })
        }
        "skill-direct" => {
            let name = tokens.iter().find(|t| !t.starts_with("--"))?.clone();
            (name, "none".to_string())
        }
        "recipe-apply" => {
            let args = plan_ascii_args(segment);
            if args.is_empty() {
                (tokens.first()?.clone(), "none".to_string())
            } else {
                (args, "none".to_string())
            }
        }
        "notify" => {
            let mut message = segment.to_string();
            for (words, _) in PLAN_VERBS {
                for word in *words {
                    if let Some(pos) = message.find(word) {
                        message = message[pos + word.len()..].to_string();
                        break;
                    }
                }
            }
            let message = plan_clean(&message, 60);
            if message.is_empty() {
                return None;
            }
            (message, "none".to_string())
        }
        _ => return None,
    };
    let target = plan_clean(&target, 200);
    if target.is_empty() {
        return None;
    }
    Some(PlanStep { kind, target, verify })
}

/// 确定性短 id（FNV-1a 低 32 位）；同一话术 → 同一计划 id，便于门禁复现与幂等。
fn plan_id(prompt: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in prompt.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("p{:08x}", (hash & 0xffff_ffff) as u32)
}

/// G5 多步计划解析：确定性中文语序枚举，非 LLM 理解（设计 §2.3）。
///
/// 2..=4 步、每段恰好一类已知动词、目标可解析时才返回 `Route::PlanRun`；
/// 其余（单步 / >4 步 / 未知动词 / 歧义 / 目标不明）一律 `None`，继续后续路由。
pub fn extract_plan(prompt: &str) -> Option<Route> {
    let text = prompt.trim();
    let segments = plan_segments(text);
    // 首段之前还必须有引导词「先」：避免把「然后…再…」当计划
    if segments.len() < 2 || segments.len() > 4 || !text.starts_with('先') {
        return None;
    }
    let mut steps = Vec::new();
    for segment in &segments {
        steps.push(plan_step(segment)?);
    }
    let id = plan_id(text);
    let title = plan_clean(text, 60);
    if title.is_empty() {
        return None;
    }
    let kinds = steps.iter().map(|s| s.kind).collect::<Vec<_>>().join(" → ");
    let reply = format!(
        "已生成多步计划「{title}」（{id}）：{} 步（{kinds}）；交由 aos-plan 逐项执行并验证，未调用模型。",
        steps.len()
    );
    Some(Route::PlanRun { id, title, steps, reply })
}

/// 组装给 LLM 的相关切片（不放全量）
fn build_context(knowledge: &KnowledgeStore) -> String {
    let mut block = String::new();
    if let Some(mind) = &knowledge.mind {
        let mut facts = Vec::new();
        for name in ["theme", "dark", "locale", "generation"] {
            if let Some(value) = mind.field(name) {
                facts.push(format!("{name}={value}"));
            }
        }
        if !facts.is_empty() {
            block.push_str(&format!("[这台机器] {}\n", facts.join(", ")));
        }
        if mind.system.observed() {
            block.push_str(&format!("[系统状态] {}\n", mind.system_summary()));
        }
    }
    if !knowledge.skills.is_empty() {
        block.push_str("[可用做法]\n");
        for skill in knowledge.skills.iter().take(3) {
            block.push_str(&format!(
                "- {}: {} ({}✓/{}✗, {:?})\n",
                skill.name, skill.description, skill.success, skill.failure, skill.status
            ));
        }
    }
    if !knowledge.experiences.is_empty() {
        block.push_str("[我记得]\n");
        for experience in knowledge.experiences.iter().take(3) {
            block.push_str(&format!(
                "- {}: {}（{}）\n",
                experience.subject, experience.situation, experience.outcome
            ));
        }
    }
    block
}

/// 把 `learn::context_block` 的输出转成人话答案；没有条目时返回 None
fn known_reply(block: &str) -> Option<String> {
    let mut items = Vec::new();
    for line in block.lines() {
        let line = line.trim();
        let Some(item) = line.strip_prefix("- ") else {
            continue;
        };
        let item = item.trim();
        if !item.is_empty() {
            items.push(item.to_string());
        }
    }
    if items.is_empty() {
        return None;
    }
    Some(format!("根据已沉淀的知识：\n{}", items.join("\n")))
}

/// 内置能力直达：mind 的低风险可写能力本身就是可执行技能来源。
///
/// 背景：全新系统里 `skills-drafts` 还没有沉淀出 theme 技能时，用户说
/// 「换成 Tokyo Night」会掉进 LLM 兜底——小模型只会闲聊，系统状态纹丝不动。
/// 能力表（`MindCapability`）已经声明了 `theme.set → theme.package`，这里只做
/// 意图映射，不硬编码写路径，也不绕过门③：
/// - 只认明确主题话术（含「主题 / theme」，或整句以「换成 / 换为 / 切换…」开头）；
/// - 仓库里若有同主题但非 active 的 skill（草稿 / 退役），仍按原门禁交给 LLM 澄清。
fn builtin_theme_direct(prompt: &str, knowledge: &KnowledgeStore) -> Option<Route> {
    let lowered = prompt.to_lowercase();
    let explicit = lowered.contains("主题") || lowered.contains("theme");
    let imperative = ["换成", "换为", "切换成", "切换到", "切换为"]
        .iter()
        .any(|verb| prompt.starts_with(verb));
    if !explicit && !imperative {
        return None;
    }
    let new_value = extract_value(prompt)?;
    let mind = knowledge.mind.as_ref()?;
    let capability = mind
        .capabilities
        .iter()
        .find(|cap| cap.name == "theme.set" && cap.risk == RiskLevel::Low)?;
    let will_path = capability.will_path?;
    let blocked = knowledge
        .skills
        .iter()
        .any(|skill| !skill.executable() && knowledge.will_path_for_skill(skill) == Some(will_path));
    if blocked {
        return None;
    }
    let skill = DistilledSkill {
        name: "theme.set".into(),
        description: "内置能力：切换主题包（theme.package）".into(),
        trigger: vec!["主题".into(), "theme".into()],
        risk: RiskLevel::Low,
        origin: "builtin".into(),
        status: SkillStatus::Active,
        success: 0,
        failure: 0,
        service_success: 0,
        service_failure: 0,
        tasks: 0,
        generalized: 0,
        source_generations: vec![],
        pitfalls: vec![],
        steps: vec![format!("WillPatch {}", will_path.as_str())],
    };
    let reply = format!(
        "已按内置能力「{}」直接执行：{} → {}（未调用模型）",
        skill.name,
        will_path.as_str(),
        new_value
    );
    Some(Route::DirectSkill {
        skill,
        will_path: will_path.as_str().to_string(),
        new_value,
        reply,
    })
}

/// 分类一条输入（生产入口：会读本地知识库的问答沉淀）
pub fn classify(prompt: &str, knowledge: &KnowledgeStore) -> Route {
    let known = crate::learn::context_block(prompt);
    classify_with_known(prompt, knowledge, known.as_deref())
}

/// 分类核心；`known` 为已沉淀问答块（便于单测注入，不依赖磁盘）
pub fn classify_with_known(
    prompt: &str,
    knowledge: &KnowledgeStore,
    known: Option<&str>,
) -> Route {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Route::Llm {
            context: build_context(knowledge),
        };
    }

    // 1) 纯知识查询：无副作用，优先直达
    if let Some(field) = query_field(prompt) {
        if let Some(reply) = answer_field(knowledge, field) {
            return Route::DirectAnswer { reply };
        }
    }

    // 2) 已激活低风险 skill + 可解析目标值 → 直达执行
    if let Some(skill) = knowledge.match_skill(prompt) {
        if let Some(new_value) = extract_value(prompt) {
            // 目标路径不再硬编码：取 mind 里该 skill 对应能力的 `will_path`
            // （见 aos-ipc/src/mind.rs `KnowledgeStore::will_path_for_skill`）。
            // 拿不到可用 will_path 就不直达，回退后续分支（通常是 LLM 兜底）。
            if let Some(will_path) = knowledge.will_path_for_skill(&skill) {
                let will_path = will_path.as_str().to_string();
                let reply = format!(
                    "已按技能「{}」直接执行：{} → {}（未调用模型）",
                    skill.name, will_path, new_value
                );
                return Route::DirectSkill {
                    skill: skill.clone(),
                    will_path,
                    new_value,
                    reply,
                };
            }
        }
    }

    // 2b) 内置能力直达：还没有沉淀出对应 skill 时，能力表本身就是技能来源
    if let Some(route) = builtin_theme_direct(prompt, knowledge) {
        return route;
    }

    // 3) 已知坑：警告并引用账本证据
    if let Some(pitfall) = knowledge.match_pitfall(prompt) {
        let generations = pitfall
            .evidence
            .iter()
            .map(|event| event.generation.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Route::Pitfall {
            reply: format!(
                "上次类似操作被回滚（generation {}）。先确认再执行。原因：{}",
                generations, pitfall.situation
            ),
        };
    }

    // 3b) G5 多步计划（确定性解析）：放在直达/已知坑之后、单步提取器之前，
    //     避免「先设规则…再提醒我」被 extract_goal/extract_cap 拆成单步；
    //     ≥2 步才命中，单步话术不抢原有路由（见 extract_plan 单测）。
    if let Some(route) = extract_plan(prompt) {
        return route;
    }

    // 4) 能力/授权（包 F）：查看/授权/释放走 aos-caps（不调用模型）。
    //    必须放在回滚与 extract_goal 之前：「撤销 goal-disk-free-lt-200 的授权」里的
    //    `200` 会被回滚解析误当 generation；extract_cap 只在命中能力词/授权动词 +
    //    规则 id 时返回，「回滚到第 3 代」「提醒我…」「查看提醒列表」「取消提醒 goal-xxx」
    //    都不会命中（见单测）。
    if let Some(command) = extract_cap(prompt) {
        return Route::Capability { command };
    }

    // 4b) 回滚指令：一句话改系统且可回滚（账本追加新条目，不删改历史）
    if let Some(to_generation) = extract_rollback_target(prompt) {
        return Route::Rollback {
            to_generation,
            reply: format!("已回滚到 generation {to_generation}（账本追加新条目，可再回滚）。"),
        };
    }

    // 5) 长期目标（主动监测）：一句话让 OS 主体自己盯，执行器写 aos-goald（不调用模型）
    if let Some(command) = extract_goal(prompt) {
        return Route::Goal { command };
    }

    // 6) 已沉淀问答：把上次学到的答案直接带回
    if let Some(reply) = known.and_then(known_reply) {
        return Route::KnownAnswer { reply };
    }

    // 7) 兜底：LLM 逻辑单元
    Route::Llm {
        context: build_context(knowledge),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aos_ipc::mind::{
        AgentIdentity, Capability, ConfigView, EventRef, ExpLayer, ExpLifecycle, Experience,
        ExperienceKind, MachineMind, RiskLevel, SkillStatus, Verdict, MIND_VERSION,
    };
    use aos_ipc::will::WillPath;

    fn mind() -> MachineMind {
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
            system: Default::default(),
            observed_at: "2026-12-09T00:00:00Z".into(),
            generation: 5,
        }
    }

    fn skill(status: SkillStatus) -> DistilledSkill {
        DistilledSkill {
            name: "aos-theme-package".into(),
            description: "变更 theme.package 并核对生效。当用户要求修改该配置时使用。".into(),
            trigger: vec!["换主题".into(), "切换主题".into(), "theme".into()],
            risk: RiskLevel::Low,
            origin: "human".into(),
            status,
            success: 3,
            failure: 0,
            service_success: 0,
            service_failure: 0,
            tasks: 0,
            generalized: 0,
            source_generations: vec![1, 2, 3],
            pitfalls: vec![],
            steps: vec!["WillPatch theme.package".into()],
        }
    }

    fn pitfall() -> Experience {
        Experience {
            id: "p1".into(),
            layer: ExpLayer::Reflection,
            kind: ExperienceKind::Pitfall,
            subject: "theme.package".into(),
            situation: "目标主题包不存在导致回滚".into(),
            action: "patch theme.package".into(),
            outcome: "被回滚".into(),
            boundary: String::new(),
            evidence: vec![EventRef {
                generation: 9,
                verdict: Verdict::Rollback,
                ts: "2026-12-09T00:00:00Z".into(),
            }],
            effect_score: -1.0,
            upvotes: 0,
            downvotes: 1,
            lifecycle: ExpLifecycle::Candidate,
            valid_from_generation: 9,
            last_hit_generation: 9,
            confidence: 0.0,
            ts: "2026-12-09T00:00:00Z".into(),
        }
    }

    #[test]
    fn pure_query_answers_without_llm() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("当前主题是什么？", &knowledge, None);
        match route {
            Route::DirectAnswer { reply } => {
                assert!(reply.contains("Nord"), "回复应含主题名: {reply}");
                assert!(reply.contains("generation 5"), "回复应含 generation: {reply}");
            }
            other => panic!("应为 DirectAnswer，实际 {other:?}"),
        }
    }

    #[test]
    fn status_query_dumps_multiple_fields() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("机器状态怎么样", &knowledge, None);
        match route {
            Route::DirectAnswer { reply } => {
                assert!(reply.contains("theme=Nord"));
                assert!(reply.contains("locale=zh"));
            }
            other => panic!("应为 DirectAnswer，实际 {other:?}"),
        }
    }

    #[test]
    fn query_without_mind_falls_back_to_llm() {
        let knowledge = KnowledgeStore::empty();
        let route = classify_with_known("当前主题是什么？", &knowledge, None);
        assert!(matches!(route, Route::Llm { .. }));
    }

    #[test]
    fn active_skill_direct_executes_with_parsed_value() {
        let knowledge =
            KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Active)]);
        let route = classify_with_known("帮我换主题成 Tokyo Night", &knowledge, None);
        match route {
            Route::DirectSkill {
                will_path,
                new_value,
                ..
            } => {
                assert_eq!(will_path, "theme.package");
                assert_eq!(new_value, "Tokyo Night");
            }
            other => panic!("应为 DirectSkill，实际 {other:?}"),
        }
    }

    #[test]
    fn builtin_theme_capability_direct_executes_without_distilled_skill() {
        // 全新机器：skills-drafts 为空，但 mind 已声明 theme.set 能力
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        for prompt in [
            "换成 Tokyo Night",
            "帮我换主题成 Tokyo Night。",
            "主题改成 Nord",
        ] {
            match classify_with_known(prompt, &knowledge, None) {
                Route::DirectSkill {
                    skill,
                    will_path,
                    new_value,
                    ..
                } => {
                    assert_eq!(skill.name, "theme.set");
                    assert_eq!(will_path, "theme.package");
                    let expect = if prompt.contains("改成") { "Nord" } else { "Tokyo Night" };
                    assert_eq!(new_value, expect);
                }
                other => panic!("「{prompt}」应走内置能力直达，实际 {other:?}"),
            }
        }
        // 无主题意图的“改成”不得被抢（亮度/铃声音量等留给各自路由或 LLM）
        assert!(!matches!(
            classify_with_known("把亮度改成 80", &knowledge, None),
            Route::DirectSkill { .. }
        ));
        // 缺目标值不直达
        assert!(!matches!(
            classify_with_known("换主题", &knowledge, None),
            Route::DirectSkill { .. }
        ));
    }

    #[test]
    fn builtin_theme_does_not_bypass_draft_skill_gate() {
        let knowledge =
            KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Draft)]);
        let route = classify_with_known("换成 Tokyo Night", &knowledge, None);
        assert!(
            !matches!(route, Route::DirectSkill { .. }),
            "草稿技能存在时内置能力不得绕过门③: {route:?}"
        );
    }

    #[test]
    fn draft_skill_is_not_executed() {
        let knowledge =
            KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Draft)]);
        let route = classify_with_known("帮我换主题成 Tokyo Night", &knowledge, None);
        assert!(
            !matches!(route, Route::DirectSkill { .. }),
            "草稿不得直达执行: {route:?}"
        );
    }

    /// 缺口 4：skill 直达的目标路径必须来自 mind 的 `Capability.will_path`，
    /// 不是硬编码常量。mind 里没有对应能力时不得直达（回退 LLM）。
    #[test]
    fn active_skill_without_capability_does_not_direct_execute() {
        let mut bare = mind();
        bare.capabilities.clear();
        let knowledge =
            KnowledgeStore::from_parts(Some(bare), vec![], vec![skill(SkillStatus::Active)]);
        let route = classify_with_known("帮我换主题成 Tokyo Night", &knowledge, None);
        assert!(
            !matches!(route, Route::DirectSkill { .. }),
            "无 will_path 能力时不得直达: {route:?}"
        );
    }

    /// 缺口 4：能力声明了 will_path 才直达，且直达路径等于能力里的值。
    #[test]
    fn direct_execute_uses_capability_will_path() {
        let knowledge =
            KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Active)]);
        let route = classify_with_known("帮我换主题成 Tokyo Night", &knowledge, None);
        match route {
            Route::DirectSkill {
                will_path,
                new_value,
                ..
            } => {
                // mind() 里的能力 `theme.set` 声明 will_path = Some(ThemePackage)
                assert_eq!(will_path, WillPath::ThemePackage.as_str());
                assert_eq!(new_value, "Tokyo Night");
            }
            other => panic!("应为 DirectSkill，实际 {other:?}"),
        }
    }

    #[test]
    fn skill_without_value_falls_back_to_llm() {
        let knowledge =
            KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Active)]);
        let route = classify_with_known("换主题", &knowledge, None);
        assert!(
            !matches!(route, Route::DirectSkill { .. }),
            "无目标值不应执行: {route:?}"
        );
    }

    #[test]
    fn pitfall_warns_with_evidence_generation() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![pitfall()], vec![]);
        let route = classify_with_known("帮我换主题", &knowledge, None);
        match route {
            Route::Pitfall { reply } => assert!(reply.contains("generation 9"), "证据: {reply}"),
            other => panic!("应为 Pitfall，实际 {other:?}"),
        }
    }

    #[test]
    fn unrelated_prompt_goes_to_llm_with_context() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("帮我写一个排序算法", &knowledge, None);
        match route {
            Route::Llm { context } => assert!(context.contains("[这台机器]"), "context: {context}"),
            other => panic!("应为 Llm，实际 {other:?}"),
        }
    }

    #[test]
    fn known_answer_route_carries_learned_reply() {
        let knowledge = KnowledgeStore::empty();
        let block = "[已知知识]\n- 备份配置：把 ~/.config/aos 复制到备份目录\n[回答时优先用已知知识，不必重复检索]\n";
        let route = classify_with_known("怎么备份配置", &knowledge, Some(block));
        match route {
            Route::KnownAnswer { reply } => {
                assert!(reply.contains("备份配置"), "reply: {reply}");
                assert!(
                    !reply.contains("[已知知识]"),
                    "不应把包装行原样吐给用户: {reply}"
                );
            }
            other => panic!("应为 KnownAnswer，实际 {other:?}"),
        }
    }

    #[test]
    fn empty_known_block_falls_through_to_llm() {
        let knowledge = KnowledgeStore::empty();
        let route = classify_with_known("怎么备份配置", &knowledge, Some("[已知知识]\n[尾注]\n"));
        assert!(matches!(route, Route::Llm { .. }));
    }

    /// 对照门 C2（长篇写作案例系统坑 6 的 AOS 版防御）：知识在内存里，就必须
    /// 真的装进 LLM 兜底 context，不能"表面已加载、实际没装进提示词"。
    /// 构造含 mind + 2 skill + 2 experience 的完整知识库，断言 build_context
    /// 输出包含全部关键块；任一块被静默切掉即红。
    #[test]
    fn context_assembly_includes_all_loaded_blocks() {
        let second_skill = DistilledSkill {
            name: "aos-locale-set".into(),
            ..skill(SkillStatus::Active)
        };
        let second_exp = Experience {
            id: "p2".into(),
            subject: "locale".into(),
            ..pitfall()
        };
        let knowledge = KnowledgeStore::from_parts(
            Some(mind()),
            vec![pitfall(), second_exp],
            vec![skill(SkillStatus::Active), second_skill],
        );
        let context = build_context(&knowledge);

        // 陈述性：4 个字段一个都不能少（generation 是账本代数，压缩中最易丢）
        assert!(context.contains("[这台机器]"), "缺机器状态块: {context}");
        for fact in ["theme=Nord", "dark=true", "locale=zh", "generation=5"] {
            assert!(context.contains(fact), "缺字段 {fact}: {context}");
        }
        // 程序性：两条 skill 都要在
        assert!(context.contains("[可用做法]"), "缺 skill 块: {context}");
        assert!(context.contains("aos-theme-package"), "缺 skill 1: {context}");
        assert!(context.contains("aos-locale-set"), "缺 skill 2: {context}");
        // 情节性：两条 experience 都要在
        assert!(context.contains("[我记得]"), "缺 experience 块: {context}");
        assert!(context.contains("theme.package"), "缺 experience 1: {context}");
        assert!(context.contains("locale"), "缺 experience 2: {context}");
    }

    #[test]
    fn only_llm_route_requires_engine() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let direct = classify_with_known("当前主题是什么", &knowledge, None);
        assert!(!requires_engine(&direct), "系统状态问句不依赖引擎");

        let known = classify_with_known("怎么备份配置", &knowledge, Some("[已知知识]\n- x：y\n"));
        assert!(!requires_engine(&known), "已沉淀问答不依赖引擎");

        let llm = classify_with_known("写个排序算法", &knowledge, None);
        assert!(requires_engine(&llm), "只有兜底路由依赖引擎");
    }

    #[test]
    fn extract_value_handles_common_phrasings() {
        assert_eq!(extract_value("换成 Dracula").as_deref(), Some("Dracula"));
        assert_eq!(
            extract_value("帮我换主题成 Tokyo Night。").as_deref(),
            Some("Tokyo Night")
        );
        assert_eq!(extract_value("切换主题为 Nord 吧").as_deref(), Some("Nord"));
        assert_eq!(extract_value("今天天气不错"), None);
    }

    /// 缺口 6：一句话回滚 —— 显式 generation 的指令应走 Rollback 直达路由
    #[test]
    fn rollback_instruction_routes_to_rollback() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("回滚到第 3 代", &knowledge, None);
        match route {
            Route::Rollback { to_generation, .. } => assert_eq!(to_generation, 3),
            other => panic!("应为 Rollback，实际 {other:?}"),
        }
    }

    /// 缺口 6：没有具体 generation 的回滚话术不猜，fail-closed 交 LLM 澄清
    #[test]
    fn rollback_without_generation_falls_through() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("帮我回滚一下", &knowledge, None);
        assert!(
            !matches!(route, Route::Rollback { .. }),
            "无 generation 不应回滚: {route:?}"
        );
    }

    /// 缺口 6：非回滚话术不得误触发（负控）
    #[test]
    fn non_rollback_prompt_is_not_rollback() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("第 3 个问题怎么解决", &knowledge, None);
        assert!(
            !matches!(route, Route::Rollback { .. }),
            "无回滚动词不得触发回滚: {route:?}"
        );
    }

    #[test]
    fn extract_rollback_target_parses_common_phrasings() {
        assert_eq!(extract_rollback_target("回滚到第 3 代"), Some(3));
        assert_eq!(extract_rollback_target("回滚 generation 12"), Some(12));
        assert_eq!(extract_rollback_target("撤销到 #7"), Some(7));
        assert_eq!(
            extract_rollback_target("回滚到第 0 代"),
            None,
            "0 不是合法 generation"
        );
        assert_eq!(extract_rollback_target("回滚一下"), None);
        assert_eq!(extract_rollback_target("今天天气不错"), None);
    }

    // ===== 长期目标（自然语言 → aos-goald 规则） =====

    fn goal_command(prompt: &str) -> GoalCommand {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        match classify_with_known(prompt, &knowledge, None) {
            Route::Goal { command } => command,
            other => panic!("「{prompt}」应为 Goal，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_disk_free_nl_creates_rule() {
        match goal_command("提醒我：磁盘剩余少于 200MB 时通知我") {
            GoalCommand::Add {
                id,
                sensor,
                op,
                threshold,
                for_s,
                cooldown_s,
                action,
                ..
            } => {
                assert_eq!(id, "goal-disk-free-lt-200");
                assert_eq!(sensor, "disk_free_mb");
                assert_eq!(op, "<");
                assert_eq!(threshold, 200);
                assert_eq!(for_s, 0);
                assert_eq!(cooldown_s, 600);
                assert_eq!(action, "notify");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_unit_conversions_match_goald_units() {
        match goal_command("内存低于 1GB 时提醒我") {
            GoalCommand::Add { sensor, op, threshold, .. } => {
                assert_eq!(sensor, "mem_avail_mb");
                assert_eq!(op, "<");
                assert_eq!(threshold, 1024, "GB 应换算为 MiB");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("磁盘使用率超过 80% 提醒我") {
            GoalCommand::Add { sensor, op, threshold, .. } => {
                assert_eq!(sensor, "disk_used_pct");
                assert_eq!(op, ">");
                assert_eq!(threshold, 80);
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("负载超过 4 提醒我") {
            GoalCommand::Add { sensor, op, threshold, .. } => {
                assert_eq!(sensor, "load1_c");
                assert_eq!(op, ">");
                assert_eq!(threshold, 400, "负载阈值按 aos-goald 的 ×100 内部单位");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("运行时间超过 1 小时提醒我") {
            GoalCommand::Add { sensor, op, threshold, .. } => {
                assert_eq!(sensor, "uptime_s");
                assert_eq!(op, ">");
                assert_eq!(threshold, 3600);
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_service_and_http_sensors_parse() {
        match goal_command("推理服务状态低于 1 时提醒我") {
            GoalCommand::Add {
                id, sensor, op, threshold, ..
            } => {
                assert_eq!(sensor, "svc:aos-inference");
                assert_eq!(op, "<");
                assert_eq!(threshold, 1);
                assert_eq!(id, "goal-svc-infer-lt-1");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("推理健康状态不等于 200 时提醒我") {
            GoalCommand::Add {
                id, sensor, op, threshold, ..
            } => {
                assert_eq!(sensor, "http:4096/global/health");
                assert_eq!(op, "!=");
                assert_eq!(threshold, 200);
                assert_eq!(id, "goal-infer-health-ne-200");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_balcony_body_temp_and_humidity_parse() {
        // VISION §9 终局场景：「以后阳台温度超过 35℃，就通过手机提醒我」
        match goal_command("以后阳台温度超过 35℃，就通过手机提醒我") {
            GoalCommand::Add {
                id,
                sensor,
                op,
                threshold,
                cooldown_s,
                action,
                ..
            } => {
                assert_eq!(sensor, "body_temp_c", "阳台温度应指向 ESP32 身体上报的外部温度");
                assert_eq!(op, ">");
                assert_eq!(threshold, 35);
                assert_eq!(id, "goal-body-temp-gt-35");
                assert_eq!(cooldown_s, 600);
                assert_eq!(action, "notify");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        // 不带「阳台/环境」前缀的「温度」仍指本机热区 temp_c（不劫持原有语义）
        match goal_command("温度超过 80 度提醒我") {
            GoalCommand::Add { sensor, threshold, .. } => {
                assert_eq!(sensor, "temp_c");
                assert_eq!(threshold, 80);
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("环境湿度超过 80% 时提醒我") {
            GoalCommand::Add { id, sensor, op, threshold, .. } => {
                assert_eq!(sensor, "body_hum_pct");
                assert_eq!(op, ">");
                assert_eq!(threshold, 80);
                assert_eq!(id, "goal-body-hum-gt-80");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_debounce_and_cooldown_are_parsed() {
        match goal_command("磁盘剩余少于 200MB 持续 10 秒提醒我") {
            GoalCommand::Add { for_s, threshold, .. } => {
                assert_eq!(for_s, 10, "持续 10 秒应进 for_s");
                assert_eq!(threshold, 200, "阈值仍是 200 而非 10");
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
        match goal_command("内存低于 100MB 每小时提醒我") {
            GoalCommand::Add { cooldown_s, for_s, .. } => {
                assert_eq!(cooldown_s, 3600, "每小时 → 3600s 冷却");
                assert_eq!(for_s, 0);
            }
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_list_and_remove_intents() {
        assert_eq!(goal_command("查看提醒列表"), GoalCommand::List);
        assert_eq!(goal_command("有哪些监测规则"), GoalCommand::List);
        match goal_command("取消提醒 goal-disk-free-lt-200") {
            GoalCommand::Remove { id, .. } => assert_eq!(id, "goal-disk-free-lt-200"),
            other => panic!("应为 Remove，实际 {other:?}"),
        }
    }

    #[test]
    fn goal_route_is_direct_and_never_needs_engine() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("磁盘剩余少于 200MB 提醒我", &knowledge, None);
        assert!(route.is_direct(), "长期目标不应调用模型: {route:?}");
        assert!(!requires_engine(&route));
    }

    // ===== 能力/授权（包 F：自然语言 → aos-caps） =====

    fn cap_command(prompt: &str) -> CapCommand {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        match classify_with_known(prompt, &knowledge, None) {
            Route::Capability { command } => command,
            other => panic!("「{prompt}」应为 Capability，实际 {other:?}"),
        }
    }

    #[test]
    fn cap_list_intents_route_to_capability() {
        assert_eq!(cap_command("查看能力"), CapCommand::List);
        assert_eq!(cap_command("能力清单"), CapCommand::List);
        assert_eq!(cap_command("授权情况"), CapCommand::List);
        assert_eq!(cap_command("有哪些授权"), CapCommand::List);
        assert_eq!(cap_command("显示租约"), CapCommand::List);
    }

    #[test]
    fn cap_grant_supports_three_word_orders() {
        for (prompt, rule, cap) in [
            ("授权 goal-disk-free-lt-200 使用 disk_free_mb", "goal-disk-free-lt-200", "disk_free_mb"),
            ("授权 disk_free_mb 给 goal-disk-free-lt-200", "goal-disk-free-lt-200", "disk_free_mb"),
            ("授权 goal-disk-free-lt-200 disk_free_mb", "goal-disk-free-lt-200", "disk_free_mb"),
            ("授权 goal-body-temp 使用 body_temp_c", "goal-body-temp", "body_temp_c"),
            ("授权 goal-x 使用 svc:aos-inference", "goal-x", "svc:aos-inference"),
            ("授权 goal-x 使用 http:4096/global/health", "goal-x", "http:4096/global/health"),
            ("授权 goal-x 使用 notify.phone-lan", "goal-x", "notify.phone-lan"),
            // QEMU 门禁用例：非 goal- 前缀但含 '-' 的规则名同样可解析
            ("授权 f-rule 使用 disk_free_mb", "f-rule", "disk_free_mb"),
        ] {
            match cap_command(prompt) {
                CapCommand::Grant {
                    rule: got_rule,
                    cap: got_cap,
                    reply,
                } => {
                    assert_eq!(got_rule, rule, "「{prompt}」rule");
                    assert_eq!(got_cap, cap, "「{prompt}」cap");
                    assert!(reply.contains(rule) && reply.contains(cap), "reply: {reply}");
                }
                other => panic!("「{prompt}」应为 Grant，实际 {other:?}"),
            }
        }
    }

    #[test]
    fn cap_release_phrasings_route_to_release() {
        for prompt in [
            "释放授权 goal-disk-free-lt-200",
            "撤销 goal-disk-free-lt-200 的授权",
            "取消授权 goal-disk-free-lt-200",
            "解除 goal-disk-free-lt-200 的能力",
            "收回 goal-disk-free-lt-200 的授权",
        ] {
            match cap_command(prompt) {
                CapCommand::Release { rule, reply } => {
                    assert_eq!(rule, "goal-disk-free-lt-200", "「{prompt}」");
                    assert!(reply.contains("goal-disk-free-lt-200"), "reply: {reply}");
                }
                other => panic!("「{prompt}」应为 Release，实际 {other:?}"),
            }
        }
    }

    /// 不劫持既有长期目标话术：提醒类仍走 Goal，不误入 Capability
    #[test]
    fn cap_does_not_hijack_goal_phrasings() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        for prompt in [
            "提醒我：内存低于 100MB 时通知我",
            "查看提醒列表",
            "取消提醒 goal-disk-free-lt-200",
            "有哪些监测规则",
            "磁盘剩余少于 200MB 提醒我",
        ] {
            assert_eq!(
                extract_cap(prompt),
                None,
                "「{prompt}」不应被 extract_cap 命中"
            );
            let route = classify_with_known(prompt, &knowledge, None);
            assert!(
                !matches!(route, Route::Capability { .. }),
                "「{prompt}」不应误入 Capability: {route:?}"
            );
        }
        match goal_command("取消提醒 goal-disk-free-lt-200") {
            GoalCommand::Remove { id, .. } => assert_eq!(id, "goal-disk-free-lt-200"),
            other => panic!("应为 Remove，实际 {other:?}"),
        }
        match goal_command("提醒我：内存低于 100MB 时通知我") {
            GoalCommand::Add { id, .. } => assert_eq!(id, "goal-mem-avail-lt-100"),
            other => panic!("应为 Add，实际 {other:?}"),
        }
    }

    #[test]
    fn unrelated_prompts_are_not_capability() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        for prompt in [
            "这个能力很重要",
            "今天天气不错",
            "帮我写一个排序算法",
            "授权是什么意思",
            "帮我回滚一下",
        ] {
            assert_eq!(extract_cap(prompt), None, "「{prompt}」不应命中 extract_cap");
            let route = classify_with_known(prompt, &knowledge, None);
            assert!(
                !matches!(route, Route::Capability { .. }),
                "「{prompt}」不应误入 Capability: {route:?}"
            );
        }
    }

    #[test]
    fn cap_route_is_direct_and_never_needs_engine() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        let route = classify_with_known("查看能力", &knowledge, None);
        assert!(route.is_direct(), "能力查询不应调用模型: {route:?}");
        assert!(!requires_engine(&route));
    }

    #[test]
    fn non_goal_prompts_are_not_hijacked() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![]);
        for prompt in [
            "今天天气不错",
            "当前主题是什么？",
            "第 3 个问题怎么解决",
            "帮我回滚一下",
            "磁盘现在剩多少",
        ] {
            let route = classify_with_known(prompt, &knowledge, None);
            assert!(
                !matches!(route, Route::Goal { .. }),
                "「{prompt}」不应误入长期目标路由: {route:?}"
            );
        }
    }

    // ===== G5 多步计划（extract_plan）=====

    const RULE_ARGS: &str = "--sensor uptime_s --op > --threshold 0 --action log --id pr1";

    #[test]
    fn plan_route_parses_two_steps_with_verify() {
        let prompt = format!("先设规则 {RULE_ARGS}，然后提醒我 全部完成");
        let route = extract_plan(&prompt).expect("两步计划应解析");
        let Route::PlanRun { id, title, steps, reply } = route else {
            panic!("应为 PlanRun，实际 {route:?}");
        };
        assert!(id.starts_with('p') && id.len() <= 23, "账本合法 id: {id}");
        assert!(title.contains("先设规则"));
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].kind, "goal-rule");
        assert!(steps[0].target.contains("--sensor") && steps[0].target.contains("--id pr1"));
        assert_eq!(steps[0].verify, "goal-present:pr1");
        assert_eq!(steps[1].kind, "notify");
        assert_eq!(steps[1].target, "全部完成");
        assert_eq!(steps[1].verify, "none");
        assert!(reply.contains("2 步") && reply.contains("未调用模型"));
        assert!(route_direct(&Route::PlanRun { id, title, steps, reply }));
    }

    #[test]
    fn plan_route_enumerates_four_kinds_and_max_four_steps() {
        let prompt = format!(
            "先设规则 {RULE_ARGS}，然后执行技能 net-skill，再改配方 --recipe demo，最后提醒我 收工"
        );
        let Route::PlanRun { steps, .. } = extract_plan(&prompt).expect("四步计划应解析") else {
            panic!("应为 PlanRun");
        };
        assert_eq!(
            steps.iter().map(|s| s.kind).collect::<Vec<_>>(),
            ["goal-rule", "skill-direct", "recipe-apply", "notify"]
        );
        assert_eq!(steps[1].target, "net-skill");
        assert_eq!(steps[2].target, "--recipe demo");
        assert_eq!(steps[3].target, "收工");

        // >4 步：fail-closed，回退 LLM
        let five = format!(
            "先设规则 {RULE_ARGS}，然后执行技能 net-skill，再改配方 --recipe demo，接着提醒我 甲，最后提醒我 乙"
        );
        assert!(extract_plan(&five).is_none(), ">4 步不得生成计划");
        // 回退后由后续单步提取器接管（本例 --sensor/--threshold 命中 extract_goal→Goal），
        // 关键保证是不生成计划；不强求落到 LLM 兜底。
        assert!(
            !matches!(
                classify_with_known(&five, &KnowledgeStore::empty(), None),
                Route::PlanRun { .. }
            ),
            ">4 步话术不得进入 PlanRun"
        );
    }

    #[test]
    fn plan_parse_is_fail_closed_on_ambiguous_or_unknown_verbs() {
        let cases: Vec<String> = vec![
            "先设规则 无参数，然后提醒我 完成".to_string(), // goal-rule 缺 --sensor/--id
            "先打开应用 相机，然后关掉 蓝牙".to_string(),   // 未知动词
            format!("先设规则 {RULE_ARGS} 并提醒我 注意，然后执行技能 sk1"), // 一段两类动词
            "然后提醒我 一，再提醒我 二".to_string(),       // 无引导词「先」
            "只提醒我 一次".to_string(),                     // 单步
            format!("先设规则 {RULE_ARGS}"),                 // 单段
        ];
        for prompt in &cases {
            assert!(
                extract_plan(prompt).is_none(),
                "歧义/未知/单步话术不得生成计划：{prompt}"
            );
        }
        // 缺参数不抢 LLM 兜底
        let route = classify_with_known(
            "先设规则 无参数，然后提醒我 完成",
            &KnowledgeStore::empty(),
            None,
        );
        assert!(matches!(route, Route::Llm { .. }), "应回退 LLM: {route:?}");
    }

    #[test]
    fn plan_parse_does_not_hijack_direct_skill_or_goal_routes() {
        let knowledge = KnowledgeStore::from_parts(Some(mind()), vec![], vec![skill(SkillStatus::Active)]);
        // 单步直达：仍是 DirectSkill
        let route = classify_with_known("帮我换主题成 Tokyo Night", &knowledge, None);
        assert!(matches!(route, Route::DirectSkill { .. }), "直达不应被抢: {route:?}");
        // 单步长期目标：仍是 Goal（含「提醒」意图词）
        let route = classify_with_known("磁盘剩余少于 200MB 提醒我", &knowledge, None);
        assert!(!matches!(route, Route::PlanRun { .. }), "单步不得入 PlanRun: {route:?}");
    }

    #[test]
    fn plan_id_is_deterministic_and_sanitised() {
        let prompt = format!("先设规则 {RULE_ARGS}，然后提醒我 完成");
        let a = extract_plan(&prompt).unwrap();
        let b = extract_plan(&prompt).unwrap();
        assert_eq!(a, b, "同一话术必须得到同一计划");
        let dirty = format!("先设规则 {RULE_ARGS}，然后提醒我 带|竖线\n与\t制表符");
        let Route::PlanRun { title, steps, .. } = extract_plan(&dirty).expect("清洗后仍可解析") else {
            panic!("应为 PlanRun");
        };
        assert!(!title.contains('|') && !title.contains('\n') && !title.contains('\t'));
        assert!(steps.iter().all(|s| !s.target.contains('|')));
    }

    fn route_direct(route: &Route) -> bool {
        route.is_direct() && !requires_engine(route)
    }

    #[test]
    fn system_metrics_queries_answer_from_real_snapshot() {
        let mut m = mind();
        m.system = aos_ipc::mind::SystemView {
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
        let knowledge = KnowledgeStore::from_parts(Some(m), vec![], vec![]);
        for (prompt, needle) in [
            ("内存还剩多少", "可用 5000 MB / 共 7600 MB"),
            ("磁盘还剩多少空间", "已用 85%"),
            ("系统负载怎么样", "12 核，1 分钟负载 0.42"),
            ("运行多久了", "1 小时 2 分"),
            ("主机名是什么", "aos-base"),
            ("内核是什么版本", "6.18.67"),
            ("用的什么模型", "Qwen3-0.6B-Q4_K_M"),
            ("有哪些服务在运行", "aos-comp-headless、aos-agent-chat"),
            ("你有什么能力", "17 项能力，16 项可用"),
        ] {
            match classify_with_known(prompt, &knowledge, None) {
                Route::DirectAnswer { reply } => {
                    assert!(reply.contains(needle), "{prompt} 回复缺 {needle}: {reply}");
                    assert!(!reply.contains('='), "{prompt} 回复不应带原始字段名: {reply}")
                }
                other => panic!("「{prompt}」应为 DirectAnswer，实际 {other:?}"),
            }
        }
        // 机器状态同时带出运行态汇总
        match classify_with_known("机器状态怎么样", &knowledge, None) {
            Route::DirectAnswer { reply } => {
                assert!(reply.contains("theme=Nord"));
                assert!(reply.contains("主机 aos-base"), "status 应含运行态: {reply}");
            }
            other => panic!("应为 DirectAnswer，实际 {other:?}"),
        }
        // 长期目标话术不能被运行态查询抢走（仍走 Goal → aos-goald）
        assert!(
            matches!(
                classify_with_known("磁盘剩余少于 200MB 提醒我", &knowledge, None),
                Route::Goal { .. }
            ),
            "磁盘告警仍是长期目标"
        );
        assert!(
            matches!(
                classify_with_known("有哪些监测规则", &knowledge, None),
                Route::Goal { .. }
            ),
            "目标列表仍走 aos-goald"
        );
        // 能力清单仍走 Capability（不是 caps 计数）
        assert!(matches!(
            classify_with_known("查看能力", &knowledge, None),
            Route::Capability { .. }
        ));
    }

    #[test]
    fn llm_context_carries_system_summary_when_observed() {
        let mut m = mind();
        m.system = aos_ipc::mind::SystemView {
            hostname: "aos-base".into(),
            kernel: "6.18.67".into(),
            uptime_s: 3725,
            load1: "0.42".into(),
            cpus: 12,
            mem_total_mb: 7600,
            mem_avail_mb: 5000,
            model: "aos-strict/Qwen3-0.6B-Q4_K_M".into(),
            ..Default::default()
        };
        let knowledge = KnowledgeStore::from_parts(Some(m), vec![], vec![]);
        let ctx = build_context(&knowledge);
        assert!(ctx.contains("[这台机器] theme=Nord"), "ctx: {ctx}");
        assert!(ctx.contains("[系统状态] 主机 aos-base"), "ctx: {ctx}");
        assert!(ctx.contains("Qwen3-0.6B-Q4_K_M"), "ctx: {ctx}");
    }
}
