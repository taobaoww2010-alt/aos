//! 读取 `aos-agentd` 的现场快照，映射成左栏星座与知识流。
//!
//! 快照文件：`<state>/agents/field.json`。左栏每 2 秒读一次，`updated_at`
//! 变化才重绘；文件缺失或损坏时保留 UI 里的演示星座，不影响系统监控。

use std::path::Path;

use aos_shell_kit::i18n::Lang;
use serde::Deserialize;

use crate::Agent;

/// 星座槽位（相对坐标 0..1），与设计稿一致；超过 4 个智能体时循环并轻微错位
const SLOTS: [(f32, f32); 4] = [(0.50, 0.45), (0.76, 0.27), (0.24, 0.78), (0.70, 0.66)];
/// 快照里每个智能体最多保留的条目数
const RECENT_LIMIT: usize = 5;

#[derive(Debug, Clone, Deserialize, Default)]
struct Snapshot {
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    agents: Vec<FieldAgent>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct FieldAgent {
    #[serde(default)]
    name: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    knowledge: usize,
    #[serde(default)]
    quarantined: usize,
    #[serde(default)]
    last_item: String,
    #[serde(default)]
    interest: f32,
    #[serde(default)]
    trust: f32,
    #[serde(default)]
    rhythm: f32,
    #[serde(default)]
    risk: f32,
    #[serde(default)]
    recent: Vec<Item>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct Item {
    #[serde(default)]
    title: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    relevance: f32,
    #[serde(default)]
    accepted_at: String,
}

/// 左栏需要的全部数据
pub struct FieldView {
    pub agents: Vec<Agent>,
    /// 知识流右上角：`12 IN · 3 Q`
    pub ingest: String,
    /// 知识流进度 0..1
    pub flow: f32,
    /// 最新一条资讯标题
    pub feed_title: String,
    /// 最新一条资讯的来源与相关性
    pub feed_meta: String,
    /// 快照更新时间，用于判断是否需要重绘
    pub updated_at: String,
    /// 知识总量与今日新增
    pub knowledge: usize,
    pub today: usize,
    /// 智能体数量（作为来源数）与运行 / 等待数量
    pub sources: usize,
    pub active: usize,
    pub waiting: usize,
    /// 第一个运行中智能体的任务与进度
    pub task: String,
    pub progress: f32,
}

impl FieldView {
    /// 重绘签名：agentd 只在摄入后写快照，`updated_at` 足够区分
    pub fn signature(&self) -> &str {
        &self.updated_at
    }
}

/// 从状态目录读取快照；没有可展示的智能体时返回 None
pub fn load(state_dir: &Path, lang: Lang) -> Option<FieldView> {
    let text = std::fs::read_to_string(state_dir.join("agents").join("field.json")).ok()?;
    parse(&text, lang)
}

pub fn parse(text: &str, lang: Lang) -> Option<FieldView> {
    let snapshot: Snapshot = serde_json::from_str(text).ok()?;
    if snapshot.agents.is_empty() {
        return None;
    }
    let en = lang.is_en();

    let mut agents = Vec::with_capacity(snapshot.agents.len());
    let mut total_knowledge = 0usize;
    let mut total_quarantined = 0usize;
    let mut latest: Option<(String, &FieldAgent, &Item)> = None;
    let mut today = 0usize;
    let mut active = 0usize;
    let mut waiting = 0usize;
    let mut task = String::new();
    let mut progress_sum = 0.0_f32;
    let day = chrono::Utc::now().format("%Y-%m-%d").to_string();

    for (index, agent) in snapshot.agents.iter().enumerate() {
        total_knowledge += agent.knowledge;
        total_quarantined += agent.quarantined;
        match agent.state.as_str() {
            "active" | "running" => {
                active += 1;
                if task.is_empty() {
                    task = agent.last_item.clone();
                }
            }
            "idle" | "waiting" => waiting += 1,
            _ => {}
        }
        progress_sum += (agent.knowledge as f32 / 40.0).clamp(0.0, 1.0);
        for item in agent.recent.iter().take(RECENT_LIMIT) {
            if item.accepted_at.starts_with(&day) {
                today += 1;
            }
            let newer = latest
                .as_ref()
                .map(|(at, _, _)| item.accepted_at > *at)
                .unwrap_or(true);
            if newer {
                latest = Some((item.accepted_at.clone(), agent, item));
            }
        }
        agents.push(to_agent(index, agent, lang));
    }

    let ingest = if total_quarantined > 0 {
        if en {
            format!("{total_knowledge} IN · {total_quarantined} Q")
        } else {
            format!("{total_knowledge} 入 · {total_quarantined} 隔离")
        }
    } else if en {
        format!("{total_knowledge} IN")
    } else {
        format!("{total_knowledge} 入")
    };

    let (feed_title, feed_meta) = match latest {
        Some((_, agent, item)) => (
            item.title.clone(),
            format!(
                "{} · {} · {}%",
                item.source,
                agent.name,
                (item.relevance.clamp(0.0, 1.0) * 100.0).round() as i32
            ),
        ),
        None => (
            if en {
                "waiting for next crawl".to_string()
            } else {
                "等待下一轮抓取".to_string()
            },
            if en {
                format!(
                    "{} agents · {}",
                    snapshot.agents.len(),
                    short_time(&snapshot.updated_at)
                )
            } else {
                format!(
                    "{} 个智能体 · {}",
                    snapshot.agents.len(),
                    short_time(&snapshot.updated_at)
                )
            },
        ),
    };

    let count = snapshot.agents.len();
    Some(FieldView {
        agents,
        flow: (total_knowledge as f32 / 40.0).clamp(0.05, 1.0),
        ingest,
        feed_title,
        feed_meta,
        updated_at: snapshot.updated_at,
        knowledge: total_knowledge,
        today,
        sources: count,
        active,
        waiting,
        task: if task.trim().is_empty() {
            if en {
                "waiting for first crawl".to_string()
            } else {
                "等待首轮抓取".to_string()
            }
        } else {
            task
        },
        progress: if count == 0 {
            0.0
        } else {
            progress_sum / count as f32
        },
    })
}

fn to_agent(index: usize, agent: &FieldAgent, lang: Lang) -> Agent {
    let en = lang.is_en();
    let (mut x, mut y) = SLOTS[index % SLOTS.len()];
    if index >= SLOTS.len() {
        // 超出设计槽位时向内错位，避免越界
        let lap = (index / SLOTS.len()) as f32;
        x = (x - lap * 0.02).clamp(0.1, 0.9);
        y = (y - lap * 0.02).clamp(0.1, 0.9);
    }

    let knowledge = agent.knowledge as f32;
    let context = (knowledge / 40.0).clamp(0.0, 1.0);
    let relevance = agent
        .recent
        .first()
        .map(|item| item.relevance.clamp(0.0, 1.0))
        .unwrap_or(0.0);

    let mut interest = agent.interest.clamp(0.0, 1.0);
    let mut trust = agent.trust.clamp(0.0, 1.0);
    let mut rhythm = agent.rhythm.clamp(0.0, 1.0);
    let mut risk = agent.risk.clamp(0.0, 1.0);
    if interest + trust + rhythm + risk <= 0.0 {
        // 旧快照没有性格字段，用中性值避免雷达塌缩
        interest = 0.5;
        trust = 0.5;
        rhythm = 0.5;
        risk = 0.5;
    }

    let task = if agent.last_item.trim().is_empty() {
        if en {
            "waiting for first crawl".to_string()
        } else {
            "等待首轮抓取".to_string()
        }
    } else {
        agent.last_item.clone()
    };

    let role = if agent.role.trim().is_empty() {
        (if en { "AGENT" } else { "智能体" }).to_string()
    } else {
        agent.role.to_uppercase()
    };

    Agent {
        name: agent.name.as_str().into(),
        role: role.as_str().into(),
        state: state_code(&agent.state),
        x,
        y,
        radius: (15.0 + knowledge / 8.0).clamp(15.0, 24.0),
        context,
        progress: context,
        tokens: relevance,
        task: task.as_str().into(),
        interest,
        trust,
        rhythm,
        risk,
        fs: false,
        net: false,
        exec: false,
    }
}

fn state_code(state: &str) -> i32 {
    match state {
        "risk" => 2,
        "dormant" => 3,
        "idle" => 1,
        _ => 0,
    }
}

/// `2026-11-17T06:40:52Z` → `06:40`
fn short_time(value: &str) -> String {
    value
        .get(11..16)
        .filter(|text| text.as_bytes().get(2) == Some(&b':'))
        .unwrap_or("--:--")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 映射星座与最新资讯() {
        let text = r#"
        {
          "updated_at": "2026-11-17T06:40:52Z",
          "agents": [
            {
              "name": "ATLAS", "role": "orchestrator", "state": "active",
              "knowledge": 12, "quarantined": 2,
              "last_item": "Rust 内存模型", "interest": 0.8, "trust": 0.6,
              "rhythm": 0.7, "risk": 0.3,
              "recent": [
                {"title": "Rust 内存模型", "source": "lwn", "relevance": 0.82,
                 "accepted_at": "2026-11-17T06:40:00Z"},
                {"title": "旧条目", "source": "notes", "relevance": 0.5,
                 "accepted_at": "2026-11-17T05:00:00Z"}
              ]
            },
            {
              "name": "SCOUT", "role": "researcher", "state": "dormant",
              "knowledge": 0
            }
          ]
        }"#;

        let view = parse(text, Lang::En).expect("快照应可解析");
        assert_eq!(view.agents.len(), 2);
        assert_eq!(view.agents[0].name, "ATLAS");
        assert_eq!(view.agents[0].state, 0);
        assert_eq!(view.agents[0].x, SLOTS[0].0);
        assert_eq!(view.agents[0].progress, 0.3);
        assert_eq!(view.agents[1].state, 3);
        // 旧快照没有性格字段时使用中性值
        assert_eq!(view.agents[1].interest, 0.5);
        assert_eq!(view.ingest, "12 IN · 2 Q");
        assert_eq!(view.feed_title, "Rust 内存模型");
        assert_eq!(view.feed_meta, "lwn · ATLAS · 82%");
        assert_eq!(view.signature(), "2026-11-17T06:40:52Z");
    }

    #[test]
    fn 空快照与损坏内容不覆盖演示星座() {
        assert!(parse("{}", Lang::Zh).is_none());
        assert!(parse("not json", Lang::Zh).is_none());

        let view = parse(
            r#"{"updated_at":"2026-11-17T06:40:52Z","agents":[{"name":"A"}]}"#,
            Lang::Zh,
        )
        .expect("最少字段也可解析");
        assert_eq!(view.feed_title, "等待下一轮抓取");
        assert_eq!(view.feed_meta, "1 个智能体 · 06:40");
        assert_eq!(view.agents[0].task, "等待首轮抓取");
    }
}
