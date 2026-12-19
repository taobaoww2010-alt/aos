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
//! 5. 其余（歧义/新情况/需推理）→ 交给 LLM，只带相关切片。

use aos_ipc::mind::{DistilledSkill, KnowledgeStore, MindQuery};

/// 一条输入的处理路由
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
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
    const RULES: &[(&[&str], &str)] = &[
        (&["什么主题", "当前主题", "主题是什么", "用的是哪个主题", "theme"], "theme"),
        (&["什么语言", "当前语言", "语言是什么", "locale"], "locale"),
        (&["哪些skill", "哪些技能", "装了哪些技能", "skills"], "skills"),
        (&["你是谁", "什么身份", "identity"], "identity"),
        (&["generation", "第几代", "账本到哪"], "generation"),
        (&["显示模式", "分辨率", "display"], "display"),
        (&["机器状态", "系统状态", "当前状态", "status"], "status"),
    ];
    let lowered = prompt.to_lowercase();
    for (keywords, field) in RULES {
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
        return Some(format!("当前机器状态：{}", facts.join("，")));
    }
    let slice = knowledge.query(&MindQuery::Field(field.to_string()));
    slice
        .facts
        .first()
        .map(|fact| format!("当前 {fact}（generation {}）", slice.generation))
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

    // 4) 回滚指令：一句话改系统且可回滚（账本追加新条目，不删改历史）
    if let Some(to_generation) = extract_rollback_target(prompt) {
        return Route::Rollback {
            to_generation,
            reply: format!("已回滚到 generation {to_generation}（账本追加新条目，可再回滚）。"),
        };
    }

    // 5) 已沉淀问答：把上次学到的答案直接带回
    if let Some(reply) = known.and_then(known_reply) {
        return Route::KnownAnswer { reply };
    }

    // 6) 兜底：LLM 逻辑单元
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
}
