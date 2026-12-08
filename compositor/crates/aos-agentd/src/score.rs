//! 人格化筛选
//!
//! 同一条资讯对不同智能体的价值不同：
//! - `interest` 越高，接受门槛越低，低相关也愿意看；
//! - `trust` 越高，对来源信任度要求越严；
//! - `risk` 越高，越容忍低信任来源与冲突。
//!
//! 结果只有三种：接受（进入知识库）、隔离（低信任/低相关）、冲突（同键不同摘要）。

use crate::config::{AgentConfig, Personality, SourceConfig};
use crate::feed::RawItem;

/// 一条资讯的判定
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 接受并写入知识库
    Accepted,
    /// 与已接受条目重复
    Duplicate,
    /// 低信任或低相关，隔离观察
    Quarantined,
    /// 同键但摘要不同，标记冲突
    Conflicted,
}

#[derive(Debug, Clone)]
pub struct Scored {
    pub relevance: f32,
    pub verdict: Verdict,
    pub reason: &'static str,
}

/// 来源信任门槛：信任越高、风险越低，要求来源越可靠
pub fn source_trust_threshold(personality: Personality) -> f32 {
    (0.25 + 0.45 * personality.trust - 0.25 * personality.risk).clamp(0.05, 0.95)
}

/// 相关性门槛：兴趣越高门槛越低
pub fn relevance_threshold(personality: Personality) -> f32 {
    (0.50 - 0.35 * personality.interest - 0.10 * personality.risk).clamp(0.05, 0.90)
}

/// 话题命中率：标题权重 1.0，摘要权重 0.6
///
/// 话题是「关注面」而不是「必须全中」：命中任意一个就说明这条资讯对上了
/// 这个智能体的兴趣，多命中几个再给少量奖励。早先按话题数归一化，
/// 话题一多就永远过不了门槛，导致一轮轮抓取全是 quarantined、知识库不增长。
pub fn relevance(item: &RawItem, agent: &AgentConfig) -> f32 {
    if agent.topics.is_empty() {
        // 没有明确话题时给一个中性值，交给来源信任与门槛决定
        return 0.4;
    }
    let title = item.title.to_lowercase();
    let summary = item.summary.to_lowercase();
    let mut best: f32 = 0.0;
    let mut hits = 0usize;
    for topic in &agent.topics {
        let topic = topic.trim().to_lowercase();
        if topic.is_empty() {
            continue;
        }
        let weight = if title.contains(&topic) {
            1.0
        } else if summary.contains(&topic) {
            0.6
        } else {
            continue;
        };
        hits += 1;
        best = best.max(weight);
    }
    if hits == 0 {
        return 0.0;
    }
    (best + 0.15 * (hits - 1) as f32).clamp(0.0, 1.0)
}

/// 只做「新条目」的基础判定；重复与冲突由存储层按 key 决定
pub fn evaluate(item: &RawItem, agent: &AgentConfig, source: &SourceConfig) -> Scored {
    let personality = agent.personality.normalized();
    let relevance = relevance(item, agent);

    if source.trust < source_trust_threshold(personality) {
        return Scored {
            relevance,
            verdict: Verdict::Quarantined,
            reason: "来源信任度不足",
        };
    }

    if relevance < relevance_threshold(personality) {
        return Scored {
            relevance,
            verdict: Verdict::Quarantined,
            reason: "与本智能体关注话题不相关",
        };
    }

    Scored {
        relevance,
        verdict: Verdict::Accepted,
        reason: "接受",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AgentConfig, SourceConfig};

    fn agent(interest: f32, trust: f32, risk: f32) -> AgentConfig {
        AgentConfig {
            id: "a".into(),
            name: "A".into(),
            role: String::new(),
            personality: Personality {
                interest,
                trust,
                rhythm: 0.5,
                risk,
            },
            topics: vec!["rust".into(), "kernel".into()],
            sources: Vec::new(),
        }
    }

    fn source(trust: f32) -> SourceConfig {
        SourceConfig {
            name: "s".into(),
            kind: None,
            path: String::new(),
            url: String::new(),
            trust,
        }
    }

    fn item(title: &str, summary: &str) -> RawItem {
        RawItem {
            title: title.into(),
            summary: summary.into(),
            link: String::new(),
            published: String::new(),
        }
    }

    #[test]
    fn 高相关标题被接受() {
        let scored = evaluate(
            &item("Rust 编译器优化", "无"),
            &agent(0.5, 0.5, 0.2),
            &source(0.8),
        );
        assert_eq!(scored.verdict, Verdict::Accepted);
        assert!(scored.relevance >= 0.5);
    }

    #[test]
    fn 低相关被隔离() {
        let scored = evaluate(
            &item("今日菜谱", "红烧肉做法"),
            &agent(0.2, 0.6, 0.1),
            &source(0.9),
        );
        assert_eq!(scored.verdict, Verdict::Quarantined);
        assert_eq!(scored.reason, "与本智能体关注话题不相关");
    }

    #[test]
    fn 低信任来源被隔离() {
        let scored = evaluate(
            &item("Rust 内核模块", "kernel"),
            &agent(0.9, 0.9, 0.1),
            &source(0.3),
        );
        assert_eq!(scored.verdict, Verdict::Quarantined);
        assert_eq!(scored.reason, "来源信任度不足");
    }

    #[test]
    fn 高兴趣降低相关门槛() {
        let cold = agent(0.1, 0.5, 0.1);
        let eager = agent(0.9, 0.5, 0.1);
        assert!(relevance_threshold(eager.personality) < relevance_threshold(cold.personality));
    }

    #[test]
    fn 高风险容忍低信任来源() {
        let cautious = agent(0.5, 0.5, 0.0);
        let bold = agent(0.5, 0.5, 1.0);
        assert!(
            source_trust_threshold(bold.personality) < source_trust_threshold(cautious.personality)
        );
    }

    #[test]
    fn 话题多也能命中单条() {
        // 回归：按话题数归一化时，六个话题只中一个 = 0.17，永远过不了门槛
        let mut a = agent(0.8, 0.6, 0.3);
        a.topics = vec![
            "rust".into(),
            "kernel".into(),
            "gpu".into(),
            "网络".into(),
            "安全".into(),
            "存储".into(),
        ];
        let scored = evaluate(&item("Rust 编译器优化", "无"), &a, &source(0.8));
        assert_eq!(scored.verdict, Verdict::Accepted);
        assert!(scored.relevance > relevance_threshold(a.personality));
    }

    #[test]
    fn 只命中摘要也算相关() {
        let a = agent(0.5, 0.5, 0.2);
        let scored = evaluate(&item("本周要闻", "kernel 调度器改动"), &a, &source(0.8));
        assert_eq!(scored.verdict, Verdict::Accepted);
    }

    #[test]
    fn 无话题时用中性相关度() {        let mut a = agent(0.5, 0.5, 0.2);
        a.topics.clear();
        let scored = evaluate(&item("任意", "任意"), &a, &source(0.9));
        assert_eq!(scored.relevance, 0.4);
    }
}
