//! 经验归纳与 skill 沉淀（可塑层设计文档 §6.2.2 / §6.2.3 / §6.3.3.1）。
//!
//! 输入是意志账本 `will.jsonl`（`aos_ipc::will::WillMutation`），输出三类结构化知识：
//! - 每个 subject 的 `Experience`（成功计数、Pitfall 证据）；
//! - 成功 >= 3 且失败 <= 1 时，生成 `DistilledSkill` 草稿；
//! - 每条经验过 `aos_ipc::mind::gate()` 四道门，未过者停在 `Candidate`。
//!
//! 关键原则（§6.2.2）：成败由**账本**判定，不由模型自述。本模块不调用任何 LLM，
//! 只把结构化证据整理成草稿；草稿进源码树必须经人审，agent 不自我批准。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use aos_ipc::mind::{
    gate, skills_draft_dir, DistilledSkill, EventRef, ExpLayer, ExpLifecycle, Experience,
    ExperienceKind, Gate, GateContext, GateResult, RiskLevel, SkillStatus, Verdict,
};
use aos_ipc::will::WillMutation;

use crate::store::{fnv1a_hex, now};

/// 生成 skill 草稿所需的最少成功次数
const MIN_SUCCESS: u32 = 3;
/// 允许生成草稿的最大失败次数
const MAX_FAILURE: u32 = 1;

/// 归纳结果
#[derive(Debug, Clone, Default)]
pub struct DistillReport {
    /// subject → 成功次数
    pub successes: BTreeMap<String, u32>,
    /// subject → 失败次数
    pub failures: BTreeMap<String, u32>,
    /// 归纳出的经验
    pub experiences: Vec<Experience>,
    /// 达到阈值、生成的 skill 草稿
    pub drafts: Vec<DistilledSkill>,
    /// 每条草稿的四道门判定（键为 skill 名）
    pub gates: BTreeMap<String, GateResult>,
}

/// 从账本条目归纳经验与 skill 草稿。
///
/// 判定口径（全部来自账本，可回溯）：
/// - `reason` 以 `rollback to generation` 开头 → 失败 + Pitfall；
/// - 其余带非空 `path` 的条目 → 该 path 的一次成功；
/// - 快照条目（path 为空）忽略。
///
/// 不读磁盘：`counterfactual_confirmed` 恒为 false（门② 恒 Hold），
/// 人工确认由 [`distill_with_state`] 读取 `APPROVED` 文件后再判定。
///
/// 生产入口是 [`distill_with_state`]；本函数保留为「不读磁盘」的纯函数版本，
/// 供单测与未来的离线分析使用，故此处显式允许未在生产路径调用。
#[allow(dead_code)]
pub fn distill(mutations: &[WillMutation]) -> DistillReport {
    distill_inner(mutations, None)
}

/// 带状态目录的归纳：额外读取人工确认标记，确认过的 subject 门② 放行。
///
/// 这是门② 唯一能被打开的方式——`APPROVED` 文件由人写下（见 [`approval_path`]）。
/// 没有该文件时与 [`distill`] 完全等价（门② 恒 Hold），不降低安全门槛。
pub fn distill_with_state(state_dir: &Path, mutations: &[WillMutation]) -> DistillReport {
    distill_inner(mutations, Some(state_dir))
}

fn distill_inner(mutations: &[WillMutation], state_dir: Option<&Path>) -> DistillReport {
    let mut report = DistillReport::default();
    let mut success_generations: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut pitfalls: BTreeMap<String, Vec<Experience>> = BTreeMap::new();

    for mutation in mutations {
        if mutation.path.is_empty() {
            continue;
        }
        let subject = mutation.path.clone();
        if mutation.reason.starts_with("rollback to generation") {
            *report.failures.entry(subject.clone()).or_insert(0) += 1;
            let experience = Experience {
                id: fnv1a_hex(&format!("pitfall:{}:{}", subject, mutation.generation)),
                layer: ExpLayer::Reflection,
                kind: ExperienceKind::Pitfall,
                subject: subject.clone(),
                situation: mutation.reason.clone(),
                action: value_text(&mutation.new),
                outcome: "被回滚".to_string(),
                boundary: String::new(),
                evidence: vec![EventRef {
                    generation: mutation.generation,
                    verdict: Verdict::Rollback,
                    ts: now(),
                }],
                effect_score: -1.0,
                upvotes: 0,
                downvotes: 1,
                lifecycle: ExpLifecycle::Candidate,
                valid_from_generation: mutation.generation,
                last_hit_generation: mutation.generation,
                confidence: 0.0,
                ts: now(),
            };
            pitfalls
                .entry(subject.clone())
                .or_default()
                .push(experience.clone());
            report.experiences.push(experience);
        } else {
            *report.successes.entry(subject.clone()).or_insert(0) += 1;
            success_generations
                .entry(subject.clone())
                .or_default()
                .push(mutation.generation);
        }
    }

    // 每个 subject 一条成功经验，证据指向具体 generation
    for (subject, generations) in &success_generations {
        let successes = report.successes.get(subject).copied().unwrap_or(0);
        let failures = report.failures.get(subject).copied().unwrap_or(0);
        let confidence = if successes + failures == 0 {
            0.0
        } else {
            successes as f32 / (successes + failures) as f32
        };
        report.experiences.push(Experience {
            id: fnv1a_hex(&format!("success:{subject}")),
            layer: ExpLayer::Insight,
            kind: ExperienceKind::Success,
            subject: subject.clone(),
            situation: format!("{successes} 次成功变更"),
            action: format!("patch {subject}"),
            outcome: "成功".to_string(),
            boundary: boundary_for(subject),
            evidence: generations
                .iter()
                .map(|generation| EventRef {
                    generation: *generation,
                    verdict: Verdict::Ok,
                    ts: now(),
                })
                .collect(),
            effect_score: successes as f32 - failures as f32,
            upvotes: successes,
            downvotes: failures,
            lifecycle: ExpLifecycle::Candidate,
            valid_from_generation: generations.first().copied().unwrap_or(0),
            last_hit_generation: generations.last().copied().unwrap_or(0),
            confidence,
            ts: now(),
        });
    }

    // 达到阈值的 subject 生成 skill 草稿
    for (subject, generations) in &success_generations {
        let successes = report.successes.get(subject).copied().unwrap_or(0);
        let failures = report.failures.get(subject).copied().unwrap_or(0);
        if successes < MIN_SUCCESS || failures > MAX_FAILURE {
            continue;
        }
        let skill = DistilledSkill {
            name: format!("aos-{}", slug(subject)),
            description: format!(
                "变更 {subject} 并核对生效。当用户要求修改该配置时使用。"
            ),
            trigger: triggers_for(subject),
            risk: RiskLevel::Low,
            origin: "distilled".to_string(),
            // 草稿状态：未过人审前不可被直达器执行（四道门执行侧约束）
            status: SkillStatus::Draft,
            success: successes,
            failure: failures,
            service_success: 0,
            service_failure: 0,
            tasks: 0,
            generalized: 0,
            source_generations: generations.clone(),
            pitfalls: pitfalls
                .get(subject)
                .map(|items| items.iter().map(|item| item.situation.clone()).collect())
                .unwrap_or_default(),
            steps: vec![
                format!("提交 WillPatch {{ path: {subject}, new: <目标值> }}"),
                "等待 WillApplied.ok=true".to_string(),
                "核对 generation 递增且无回滚".to_string(),
            ],
        };

        // 四道门：MVP 无人工反事实确认 → 通常停在门②，诚实反映
        let success_experience = report
            .experiences
            .iter()
            .find(|item| item.subject == *subject && item.kind == ExperienceKind::Success);
        let result = match success_experience {
            Some(experience) => gate(
                experience,
                &GateContext {
                    // 账本里出现回滚即视为观察窗内回滚
                    rolled_back: failures > 0,
                    // 账本级验收代理：最后一次变更是成功（无后续回滚）
                    acceptance_passed: true,
                    // 门② 的反事实确认只认人工：`skills-drafts/<name>/APPROVED`
                    // 存在才算确认过。distill 本身永不自我确认（无 state_dir 时恒 false）。
                    counterfactual_confirmed: state_dir
                        .map(|dir| is_approved(dir, &skill.name))
                        .unwrap_or(false),
                    samples: successes as usize,
                    new_tasks_benefited: successes,
                },
            ),
            None => GateResult::Hold(Gate::Attribution),
        };
        report.gates.insert(skill.name.clone(), result);
        report.drafts.push(skill);
    }

    report
}

fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn slug(subject: &str) -> String {
    subject
        .chars()
        .map(|ch| if ch == '.' || ch == '/' { '-' } else { ch })
        .collect()
}

fn boundary_for(subject: &str) -> String {
    match subject {
        "theme.package" => "目标主题包必须已存在于 /usr/share/aos/themes".to_string(),
        _ => format!("{subject} 的写入受 WillPath 白名单与授权策略约束"),
    }
}

fn triggers_for(subject: &str) -> Vec<String> {
    let keywords = aos_ipc::mind::subject_keywords(subject);
    if keywords.is_empty() {
        return vec![subject.to_string()];
    }
    keywords.iter().map(|keyword| keyword.to_string()).collect()
}

/// 把草稿渲染成带 frontmatter 的 `SKILL.md`；能被 `aos_ipc::mind::parse_skill_md` 读回
pub fn render_skill_md(skill: &DistilledSkill) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    let _ = writeln!(out, "name: {}", skill.name);
    let _ = writeln!(out, "description: {}", skill.description);
    let _ = writeln!(out, "origin: {}", skill.origin);
    let _ = writeln!(out, "risk: {}", risk_str(skill.risk));
    let _ = writeln!(out, "status: {}", status_str(skill.status));
    let _ = writeln!(out, "success: {}", skill.success);
    let _ = writeln!(out, "failure: {}", skill.failure);
    let _ = writeln!(out, "trigger: {}", render_list(&skill.trigger));
    let _ = writeln!(
        out,
        "source_generations: {}",
        render_list(
            &skill
                .source_generations
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
        )
    );
    let _ = writeln!(out, "pitfalls: {}", render_list(&skill.pitfalls));
    let _ = writeln!(out, "steps: {}", render_list(&skill.steps));
    out.push_str("---\n");
    out.push_str("# 何时使用\n\n");
    out.push_str(&skill.description);
    out.push_str("\n\n# 步骤\n\n");
    for (index, step) in skill.steps.iter().enumerate() {
        let _ = writeln!(out, "{}. {}", index + 1, step);
    }
    out.push_str("\n# 约束\n\n- 只经意志网关写白名单路径；禁止写 /usr\n");
    out.push_str("\n# 验收\n\n- WillApplied.ok=true 且 generation 递增、无回滚\n");
    out
}

fn risk_str(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "low",
        RiskLevel::High => "high",
        RiskLevel::Forbidden => "forbidden",
    }
}

fn status_str(status: SkillStatus) -> &'static str {
    match status {
        SkillStatus::Draft => "draft",
        SkillStatus::Active => "active",
    }
}

fn render_list(items: &[String]) -> String {
    format!("[{}]", items.join(", "))
}

/// 草稿写入目录：`<state>/skills-drafts/<name>/SKILL.md`
pub fn draft_path(state_dir: &Path, skill: &DistilledSkill) -> PathBuf {
    skills_draft_dir(state_dir)
        .join(&skill.name)
        .join("SKILL.md")
}

/// 人工确认标记文件：`<state>/skills-drafts/<name>/APPROVED`
///
/// **这是 `counterfactual_confirmed` 的唯一可信来源。** `distill()` 永远
/// 不自我确认（门② 恒 Hold）；只有人（或人在场的人工流程）写下这个文件，
/// 才算「反事实检查已确认」。文件内容是一行自由文本（确认人 + 时间），
/// 本模块只判存在与否，不解析内容。
///
/// 用独立文件而不是往 `SKILL.md` 里塞字段，有两个原因：
/// 1. `SKILL.md` 由 `distill()` 每轮重写，人审信息必须能独立存活；
/// 2. 确认动作与渲染动作分离，确认记录本身可被审计（人什么时候确认的）。
pub fn approval_path(state_dir: &Path, name: &str) -> PathBuf {
    skills_draft_dir(state_dir).join(name).join(APPROVED_FILE)
}

/// 人工确认标记文件名
pub const APPROVED_FILE: &str = "APPROVED";

/// 该 skill 是否已获人工确认（存在 `APPROVED` 文件）
pub fn is_approved(state_dir: &Path, name: &str) -> bool {
    approval_path(state_dir, name).is_file()
}

/// 写下人工确认标记（`APPROVED`）。内容记确认时间，供审计回溯。
///
/// 只写标记、不改 `SKILL.md`；提升为 `Active` 由 [`promote`] 做。
/// 两者分开是为了让「确认」这一动作可被独立审计，也便于测试单独断言。
pub fn approve(state_dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = approval_path(state_dir, name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_atomic(&path, &format!("approved_at: {}\n", now()))?;
    Ok(path)
}

/// 把草稿提升为可执行的 `Active`：**前提是已人工确认**。
///
/// fail-closed：未确认的草稿拒绝提升（返回 `Err`），绝不自我批准。
/// 提升写回同一个 `SKILL.md`，`status: active` —— `KnowledgeStore::load`
/// 读回后 `DistilledSkill::executable()` 才为真，直达器才会用它。
pub fn promote(state_dir: &Path, name: &str) -> io::Result<DistilledSkill> {
    if !is_approved(state_dir, name) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{name} 未获人工确认（缺 {APPROVED_FILE}），拒绝提升为 Active"),
        ));
    }
    let path = skills_draft_dir(state_dir).join(name).join("SKILL.md");
    let mut skill = aos_ipc::mind::parse_skill_md(&path).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("读不到 skill 草稿：{}", path.display()),
        )
    })?;
    // 只有低风险才能 Active：高风险即便人确认也不得直达（安全门槛不降）
    if skill.risk != RiskLevel::Low {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{name} 风险等级为 {:?}，不得提升为可直达的 Active",
                skill.risk
            ),
        ));
    }
    skill.status = SkillStatus::Active;
    write_atomic(&path, &render_skill_md(&skill))?;
    Ok(skill)
}

/// 落盘：经验写 `mind/experiences.jsonl`，草稿写 `skills-drafts/`，全部 temp+rename
pub fn write_report(state_dir: &Path, report: &DistillReport) -> io::Result<()> {
    let mind_dir = state_dir.join("mind");
    std::fs::create_dir_all(&mind_dir)?;

    let mut body = String::new();
    for experience in &report.experiences {
        let line = serde_json::to_string(experience)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        body.push_str(&line);
        body.push('\n');
    }
    write_atomic(&mind_dir.join("experiences.jsonl"), &body)?;

    for skill in &report.drafts {
        let path = draft_path(state_dir, skill);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // 已人工确认过的 skill 保留 Active：distill 每轮重写 SKILL.md，
        // 不能把人审结果打回 Draft（否则确认一次失效一次）。
        let mut skill = skill.clone();
        if is_approved(state_dir, &skill.name) {
            skill.status = SkillStatus::Active;
        }
        write_atomic(&path, &render_skill_md(&skill))?;
    }
    Ok(())
}

fn write_atomic(path: &Path, body: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aos_ipc::mind::KnowledgeStore;
    use serde_json::json;

    fn mutation(generation: u64, path: &str, new: &str, reason: &str) -> WillMutation {
        WillMutation {
            generation,
            actor: "agent".to_string(),
            path: path.to_string(),
            old: json!(""),
            new: json!(new),
            reason: reason.to_string(),
            label: String::new(),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aos-distill-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn counts_success_and_pitfall_from_ledger() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Nord", "rollback to generation 1"),
        ];
        let report = distill(&mutations);
        assert_eq!(report.successes.get("theme.package"), Some(&2));
        assert_eq!(report.failures.get("theme.package"), Some(&1));
        let pitfall = report
            .experiences
            .iter()
            .find(|item| item.kind == ExperienceKind::Pitfall)
            .expect("应生成 Pitfall");
        assert_eq!(pitfall.evidence[0].generation, 3);
        assert_eq!(pitfall.evidence[0].verdict, Verdict::Rollback);
        assert!(report.drafts.is_empty(), "2 次成功不足 3 次，不应生成草稿");
    }

    #[test]
    fn three_successes_generate_draft_with_evidence() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let report = distill(&mutations);
        assert_eq!(report.drafts.len(), 1);
        let skill = &report.drafts[0];
        assert_eq!(skill.name, "aos-theme-package");
        assert_eq!(skill.success, 3);
        assert_eq!(skill.source_generations, vec![1, 2, 3]);
        assert_eq!(skill.risk, RiskLevel::Low);
        assert_eq!(skill.origin, "distilled");
    }

    #[test]
    fn gate_holds_without_human_counterfactual() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let report = distill(&mutations);
        let skill = &report.drafts[0];
        // 门② 需要人工反事实确认，distill 不自我确认 → 停在草稿层
        assert_eq!(
            report.gates.get(&skill.name),
            Some(&GateResult::Hold(Gate::Attribution))
        );
    }

    #[test]
    fn rendered_skill_md_round_trips_through_parser() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let report = distill(&mutations);
        let rendered = render_skill_md(&report.drafts[0]);
        let dir = temp_dir("render");
        let path = dir.join("SKILL.md");
        std::fs::write(&path, rendered).unwrap();
        let parsed = aos_ipc::mind::parse_skill_md(&path).expect("frontmatter 应可解析");
        assert_eq!(parsed.name, report.drafts[0].name);
        assert_eq!(parsed.success, 3);
        assert_eq!(parsed.source_generations, vec![1, 2, 3]);
        assert_eq!(parsed.risk, RiskLevel::Low);
        assert_eq!(parsed.status, SkillStatus::Draft, "草稿不得标为 active");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_report_is_loadable_by_knowledge_store() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
            mutation(4, "theme.package", "Nord", "rollback to generation 1"),
        ];
        let report = distill(&mutations);
        let dir = temp_dir("write");
        write_report(&dir, &report).unwrap();

        let store = KnowledgeStore::load(&dir);
        assert_eq!(store.skills.len(), 1, "草稿应能被知识库加载");
        assert!(!store.experiences.is_empty(), "经验应落盘");
        assert!(
            store.match_pitfall("换主题").is_some(),
            "Pitfall 应可被检索"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 缺口 3：无 APPROVED 时 distill_with_state 与 distill 等价（门② 恒 Hold）
    #[test]
    fn distill_with_state_still_holds_without_approval() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let dir = temp_dir("hold");
        let report = distill_with_state(&dir, &mutations);
        let skill = &report.drafts[0];
        assert_eq!(
            report.gates.get(&skill.name),
            Some(&GateResult::Hold(Gate::Attribution)),
            "未人审不得放行"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 缺口 3：人工确认（APPROVED）后门② 放行，且 skill 可被提升为 Active
    #[test]
    fn approved_skill_opens_gate_and_becomes_executable() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let dir = temp_dir("approve");
        // 先把草稿落盘，再人工确认
        let report = distill_with_state(&dir, &mutations);
        write_report(&dir, &report).unwrap();
        let name = report.drafts[0].name.clone();

        assert!(!is_approved(&dir, &name), "确认前不应有 APPROVED");
        approve(&dir, &name).unwrap();
        assert!(is_approved(&dir, &name), "确认后应有 APPROVED");

        // 确认后重跑归纳：门② 放行
        let report = distill_with_state(&dir, &mutations);
        assert_ne!(
            report.gates.get(&name),
            Some(&GateResult::Hold(Gate::Attribution)),
            "人审确认后门② 应放行"
        );

        // 提升为 Active 后可被直达器匹配（executable）
        let skill = promote(&dir, &name).unwrap();
        assert_eq!(skill.status, SkillStatus::Active);
        let store = KnowledgeStore::load(&dir);
        assert!(
            store
                .skills
                .iter()
                .any(|item| item.name == name && item.executable()),
            "提升后应可执行"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 缺口 3：未确认时 promote 必须拒绝（fail-closed，绝不自我批准）
    #[test]
    fn promote_without_approval_is_rejected() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let dir = temp_dir("promote-deny");
        let report = distill(&mutations);
        write_report(&dir, &report).unwrap();
        let name = report.drafts[0].name.clone();
        let error = promote(&dir, &name).expect_err("未确认不得提升");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 缺口 3：distill 重写 SKILL.md 时不得把已确认的 Active 打回 Draft
    #[test]
    fn write_report_keeps_approved_skill_active() {
        let mutations = vec![
            mutation(1, "theme.package", "Nord", "user requested"),
            mutation(2, "theme.package", "Dracula", "user requested"),
            mutation(3, "theme.package", "Gruvbox", "user requested"),
        ];
        let dir = temp_dir("keep-active");
        let report = distill(&mutations);
        write_report(&dir, &report).unwrap();
        let name = report.drafts[0].name.clone();
        approve(&dir, &name).unwrap();
        promote(&dir, &name).unwrap();

        // 再跑一轮（distill 的草稿 status 仍是 Draft），写回后应保留 Active
        let report = distill(&mutations);
        write_report(&dir, &report).unwrap();
        let parsed = aos_ipc::mind::parse_skill_md(&draft_path(&dir, &report.drafts[0]))
            .expect("草稿应可解析");
        assert_eq!(parsed.status, SkillStatus::Active, "已确认状态不得被打回");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
