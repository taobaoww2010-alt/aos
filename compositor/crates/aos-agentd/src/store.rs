//! 知识库与现场快照
//!
//! - 每个智能体一个目录：`<state>/agents/<id>/knowledge.jsonl`（只追加，仅接受条目）
//! - 全局快照：`<state>/agents/field.json`，供未来左栏星座/知识流读取
//!
//! 去重键：优先资讯链接，其次规范化标题。同键不同摘要记为冲突，不写入知识库。

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::config::{AgentConfig, SourceConfig};
use crate::feed::RawItem;
use crate::score::{self, Verdict};

const KNOWLEDGE_FILE: &str = "knowledge.jsonl";
const FIELD_FILE: &str = "field.json";

/// 知识库条目（一行一个）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredItem {
    /// 条目 id（FNV-1a 十六进制）
    pub id: String,
    /// 去重键：`link:...` 或 `title:...`
    pub key: String,
    pub title: String,
    pub summary: String,
    pub link: String,
    pub source: String,
    pub published: String,
    pub relevance: f32,
    pub accepted_at: String,
}

/// 单条资讯的落库结果
#[derive(Debug, Clone)]
pub struct IngestResult {
    pub verdict: Verdict,
    pub reason: &'static str,
    /// 本次接收时生成的知识库条目标题（用于快照的 last_item）
    pub accepted_title: Option<String>,
}

pub struct AgentStore {
    dir: PathBuf,
    known: HashMap<String, StoredItem>,
}

impl AgentStore {
    /// 打开（必要时创建）某个智能体的知识库目录
    pub fn load(state_dir: &Path, agent_id: &str) -> Result<Self> {
        let dir = state_dir.join("agents").join(agent_id);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("创建知识库目录失败：{}", dir.display()))?;

        let mut known = HashMap::new();
        let path = dir.join(KNOWLEDGE_FILE);
        if let Ok(text) = std::fs::read_to_string(&path) {
            for (line_no, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<StoredItem>(line) {
                    Ok(item) => {
                        known.insert(item.key.clone(), item);
                    }
                    Err(err) => warn!(
                        path = %path.display(),
                        line = line_no + 1,
                        error = %err,
                        "跳过损坏的知识条目"
                    ),
                }
            }
        }

        Ok(Self { dir, known })
    }

    /// 已接受条目数
    pub fn len(&self) -> usize {
        self.known.len()
    }

    /// 最近接受的条目（新到旧，最多 `limit` 条）
    pub fn latest(&self, limit: usize) -> Vec<StoredItem> {
        let mut items: Vec<StoredItem> = self.known.values().cloned().collect();
        items.sort_by(|a, b| {
            b.accepted_at
                .cmp(&a.accepted_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        items.truncate(limit);
        items
    }

    pub fn ingest(
        &mut self,
        agent: &AgentConfig,
        source: &SourceConfig,
        item: &RawItem,
    ) -> Result<IngestResult> {
        let key = item_key(item);

        if let Some(existing) = self.known.get(&key) {
            if existing.summary == item.summary {
                return Ok(IngestResult {
                    verdict: Verdict::Duplicate,
                    reason: "与已接受条目重复",
                    accepted_title: None,
                });
            }
            return Ok(IngestResult {
                verdict: Verdict::Conflicted,
                reason: "同一来源键出现不同摘要",
                accepted_title: None,
            });
        }

        let scored = score::evaluate(item, agent, source);
        if scored.verdict != Verdict::Accepted {
            return Ok(IngestResult {
                verdict: scored.verdict,
                reason: scored.reason,
                accepted_title: None,
            });
        }

        let stored = StoredItem {
            id: fnv1a_hex(&key),
            key: key.clone(),
            title: item.title.clone(),
            summary: item.summary.clone(),
            link: item.link.clone(),
            source: source.name.clone(),
            published: item.published.clone(),
            relevance: scored.relevance,
            accepted_at: now(),
        };
        self.append(&stored)?;
        self.known.insert(key, stored);
        Ok(IngestResult {
            verdict: Verdict::Accepted,
            reason: scored.reason,
            accepted_title: Some(item.title.clone()),
        })
    }

    fn append(&self, item: &StoredItem) -> Result<()> {
        let path = self.dir.join(KNOWLEDGE_FILE);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("打开知识库失败：{}", path.display()))?;
        let line = serde_json::to_string(item)?;
        writeln!(file, "{line}")?;
        Ok(())
    }
}

/// 去重键：优先链接，其次规范化标题
pub fn item_key(item: &RawItem) -> String {
    let link = item.link.trim();
    if !link.is_empty() {
        return format!("link:{}", link.to_ascii_lowercase());
    }
    format!("title:{}", normalize_title(&item.title))
}

fn normalize_title(title: &str) -> String {
    title
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// FNV-1a 64 位，输出 16 位十六进制
pub fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 当前时间（UTC，秒级 RFC3339）
pub fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// 快照里的单个智能体
#[derive(Debug, Clone, Serialize)]
pub struct FieldAgent {
    pub id: String,
    pub name: String,
    pub role: String,
    /// active / idle / risk / dormant
    pub state: String,
    pub knowledge: usize,
    pub quarantined: usize,
    pub conflicts: usize,
    pub last_item: String,
    pub last_fetch: String,
    /// 性格四轴，UI 用于雷达与节奏展示
    pub interest: f32,
    pub trust: f32,
    pub rhythm: f32,
    pub risk: f32,
    /// 最近接受的条目（新到旧，最多 5 条）
    pub recent: Vec<StoredItem>,
}

#[derive(Debug, Serialize)]
struct FieldSnapshot<'a> {
    updated_at: String,
    agents: &'a [FieldAgent],
}

/// 原子写 `<state>/agents/field.json`
pub fn write_field(state_dir: &Path, agents: &[FieldAgent]) -> Result<()> {
    let dir = state_dir.join("agents");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("创建状态目录失败：{}", dir.display()))?;

    let snapshot = FieldSnapshot {
        updated_at: now(),
        agents,
    };
    let body = serde_json::to_vec_pretty(&snapshot)?;
    let tmp = dir.join("field.json.tmp");
    let path = dir.join(FIELD_FILE);
    std::fs::write(&tmp, body).with_context(|| format!("写入快照失败：{}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("替换快照失败：{}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Personality, SourceConfig};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aos-agentd-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn agent() -> AgentConfig {
        AgentConfig {
            id: "atlas".into(),
            name: "ATLAS".into(),
            role: "orchestrator".into(),
            personality: Personality {
                interest: 0.8,
                trust: 0.5,
                rhythm: 0.5,
                risk: 0.2,
            },
            topics: vec!["rust".into()],
            sources: Vec::new(),
        }
    }

    fn source() -> SourceConfig {
        SourceConfig {
            name: "feed".into(),
            kind: None,
            path: String::new(),
            url: String::new(),
            trust: 0.9,
        }
    }

    fn item(title: &str, summary: &str, link: &str) -> RawItem {
        RawItem {
            title: title.into(),
            summary: summary.into(),
            link: link.into(),
            published: String::new(),
        }
    }

    #[test]
    fn 接受去重与冲突() {
        let dir = temp_dir("store");
        let mut store = AgentStore::load(&dir, "atlas").unwrap();

        let first = store
            .ingest(&agent(), &source(), &item("Rust 发布", "v1", ""))
            .unwrap();
        assert_eq!(first.verdict, Verdict::Accepted);
        assert_eq!(store.len(), 1);

        let again = store
            .ingest(&agent(), &source(), &item("rust 发布", "v1", ""))
            .unwrap();
        assert_eq!(again.verdict, Verdict::Duplicate);

        let changed = store
            .ingest(&agent(), &source(), &item("Rust 发布", "v2", ""))
            .unwrap();
        assert_eq!(changed.verdict, Verdict::Conflicted);
        assert_eq!(store.len(), 1);

        let low = store
            .ingest(&agent(), &source(), &item("今日菜谱", "红烧肉", ""))
            .unwrap();
        assert_eq!(low.verdict, Verdict::Quarantined);
        assert_eq!(store.len(), 1);

        // 重新打开后仍能去重
        let mut reopened = AgentStore::load(&dir, "atlas").unwrap();
        assert_eq!(reopened.len(), 1);
        let dup = reopened
            .ingest(&agent(), &source(), &item("Rust 发布", "v1", ""))
            .unwrap();
        assert_eq!(dup.verdict, Verdict::Duplicate);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 链接优先作为键() {
        let a = item("标题甲", "摘要", "https://Example.com/x");
        let b = item("标题乙", "摘要", "https://example.com/x");
        assert_eq!(item_key(&a), item_key(&b));
        assert!(item_key(&a).starts_with("link:"));
    }

    #[test]
    fn 快照写入可解析() {
        let dir = temp_dir("field");
        let agents = vec![FieldAgent {
            id: "atlas".into(),
            name: "ATLAS".into(),
            role: "orchestrator".into(),
            state: "active".into(),
            knowledge: 3,
            quarantined: 1,
            conflicts: 0,
            last_item: "Rust 发布".into(),
            last_fetch: now(),
            interest: 0.8,
            trust: 0.5,
            rhythm: 0.5,
            risk: 0.2,
            recent: Vec::new(),
        }];
        write_field(&dir, &agents).unwrap();

        let path = dir.join("agents").join(FIELD_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["agents"][0]["knowledge"], 3);
        assert!(value["updated_at"].as_str().unwrap().ends_with('Z'));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
