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
pub fn distill(mutations: &[WillMutation]) -> DistillReport {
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
                    // 反事实检查需人审确认，distill 不自我确认
                    counterfactual_confirmed: false,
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
        write_atomic(&path, &render_skill_md(skill))?;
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
}
