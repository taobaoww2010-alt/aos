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
//! 4. 其余（歧义/新情况/需推理）→ 交给 LLM，只带相关切片。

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
            // 当前 WillPath 白名单只有 theme.package（aos-ipc/src/will.rs）
            let will_path = "theme.package".to_string();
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

    // 4) 已沉淀问答：把上次学到的答案直接带回
    if let Some(reply) = known.and_then(known_reply) {
        return Route::KnownAnswer { reply };
    }

    // 5) 兜底：LLM 逻辑单元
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
}
