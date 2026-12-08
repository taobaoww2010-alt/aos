//! 知识库星图的数据源
//!
//! 现场快照 `agents/field.json` 给出星座（智能体）与最近条目；
//! `agents/<id>/knowledge.jsonl` 补齐每个星座的知识点。所有坐标都是
//! 归一化比例，屏幕尺寸变化时星图自动重排，不在 Rust 侧写死像素。
//!
//! 学科骨架来自 `taxonomy.json`（用户配置 → 镜像内置），渲染成最外层
//! 的学科星环：一级学科均分在环上，作为后续定向知识积累的挂载点。

use std::path::{Path, PathBuf};

use aos_shell_kit::i18n::Lang;
use serde::Deserialize;

use crate::{Discipline, StarCluster, StarDust, StarNode};

/// 单个星座最多展示的知识点
const PER_AGENT: usize = 12;
/// 背景星尘数量
const DUST_COUNT: usize = 110;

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
    recent: Vec<Item>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct Item {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    relevance: f32,
    #[serde(default)]
    accepted_at: String,
}

/// 学科骨架
#[derive(Debug, Clone, Deserialize, Default)]
struct Taxonomy {
    #[serde(default)]
    disciplines: Vec<TaxonomyItem>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct TaxonomyItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    en: String,
    #[serde(default)]
    children: Vec<String>,
}

/// 星图一帧所需的全部数据
pub struct View {
    pub nodes: Vec<StarNode>,
    pub clusters: Vec<StarCluster>,
    pub dust: Vec<StarDust>,
    pub disciplines: Vec<Discipline>,
    pub node_count: i32,
    pub agent_count: i32,
    pub discipline_count: i32,
    pub subdomain_count: i32,
    pub sync_time: String,
    pub field_label: String,
    pub signature: String,
}

/// 从状态目录读取星图；没有任何智能体时返回空星图（仍然显示星尘与刻度环）
pub fn load(state_dir: &Path, lang: Lang) -> View {
    let text = std::fs::read_to_string(state_dir.join("agents").join("field.json")).unwrap_or_default();
    let snapshot: Snapshot = serde_json::from_str(&text).unwrap_or_default();

    let mut nodes = Vec::new();
    let mut clusters = Vec::new();
    let agents = snapshot.agents.len().max(1);

    for (index, agent) in snapshot.agents.iter().enumerate() {
        let (cx, cy) = cluster_slot(index, agents);
        let name = if agent.name.trim().is_empty() {
            format!("AGENT-{index:02}")
        } else {
            agent.name.to_uppercase()
        };
        let count = if agent.knowledge > 0 {
            agent.knowledge
        } else {
            agent.recent.len()
        };
        clusters.push(StarCluster {
            name: name.as_str().into(),
            role: short_role(&agent.role, lang).into(),
            state: agent.state.as_str().into(),
            count: count as i32,
            x: cx,
            y: cy,
            phase: (index as f32) * 1.37,
            hot: matches!(agent.state.as_str(), "active" | "running"),
        });

        let mut items = agent.recent.clone();
        items.extend(read_knowledge(state_dir, &agent.name));
        // 按标题去重，保留最近出现的顺序
        let mut seen = Vec::new();
        for item in items {
            let title = item.title.trim().to_string();
            if title.is_empty() || seen.iter().any(|value| value == &title) {
                continue;
            }
            seen.push(title.clone());
            if seen.len() > PER_AGENT {
                break;
            }
            let seed = hash(&item.id) ^ hash(&title);
            let rel = item.relevance.clamp(0.0, 1.0);
            nodes.push(StarNode {
                title: title.as_str().into(),
                source: short_source(&item.source).into(),
                cluster_x: cx,
                cluster_y: cy,
                orbit: 0.22 + (seed % 60) as f32 / 100.0,
                phase: (seed % 628) as f32 / 100.0,
                speed: 0.020 + (seed % 34) as f32 / 1200.0,
                size: 1.4 + rel * 2.4,
                rel,
                hot: rel >= 0.55,
            });
        }
    }

    let node_count = nodes.len() as i32;
    let agent_count = snapshot.agents.len() as i32;
    let (disciplines, subdomain_count) = load_taxonomy(lang);
    let discipline_count = disciplines.len() as i32;
    let sync_time = short_time(&snapshot.updated_at).unwrap_or_else(|| "--:--".into());
    let field_label = if lang.is_en() {
        format!("FIELD SYNC {sync_time} · {node_count} ITEMS")
    } else {
        format!("星域同步 {sync_time} · {node_count} 条")
    };
    let signature = format!(
        "{}|{}|{}|{}|{}|{}",
        snapshot.updated_at,
        node_count,
        snapshot.agents.len(),
        discipline_count,
        subdomain_count,
        hash(&disciplines.iter().map(|d| d.name.as_str()).collect::<String>())
    );

    View {
        nodes,
        clusters,
        dust: dust(),
        disciplines,
        node_count,
        agent_count,
        discipline_count,
        subdomain_count,
        sync_time,
        field_label,
        signature,
    }
}

/// 学科骨架：用户配置优先，回退镜像内置 `/etc/aos/taxonomy.json`
fn taxonomy_path() -> Option<PathBuf> {
    let user = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir).join("aos").join("taxonomy.json")),
        _ => std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config").join("aos").join("taxonomy.json")),
    };
    if let Some(path) = user {
        if path.exists() {
            return Some(path);
        }
    }
    let system = PathBuf::from("/etc/aos/taxonomy.json");
    system.exists().then_some(system)
}

/// 读取学科骨架并均分到星环上；文件缺失时返回空环，星图照常显示
fn load_taxonomy(lang: Lang) -> (Vec<Discipline>, i32) {
    let Some(path) = taxonomy_path() else {
        return (Vec::new(), 0);
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Vec::new(), 0);
    };
    parse_taxonomy(&text, lang)
}

fn parse_taxonomy(text: &str, lang: Lang) -> (Vec<Discipline>, i32) {
    let taxonomy: Taxonomy = serde_json::from_str(text).unwrap_or_default();

    // 丢掉没有名字的条目，避免环上空出一个位置
    let entries: Vec<&TaxonomyItem> = taxonomy
        .disciplines
        .iter()
        .filter(|item| !item.name.trim().is_empty() || !item.en.trim().is_empty())
        .collect();
    let total = entries.len().max(1);
    let subdomains = entries.iter().map(|item| item.children.len()).sum::<usize>();
    let disciplines = entries
        .iter()
        .enumerate()
        .map(|(index, item)| Discipline {
            name: discipline_name(item, lang).into(),
            count: item.children.len() as i32,
            phase: index as f32 * std::f32::consts::TAU / total as f32,
        })
        .collect();
    (disciplines, subdomains as i32)
}

fn discipline_name(item: &TaxonomyItem, lang: Lang) -> String {
    if lang.is_en() && !item.en.trim().is_empty() {
        item.en.trim().to_string()
    } else {
        item.name.trim().to_string()
    }
}

/// 星座在屏幕上的归一化位置：围绕星域中心均分，水平方向放宽避免贴边
fn cluster_slot(index: usize, total: usize) -> (f32, f32) {
    let total = total.max(1) as f32;
    let angle = -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::TAU / total + 0.32;
    let x = 0.5 + angle.cos() * 0.20;
    let y = 0.46 + angle.sin() * 0.15;
    (x.clamp(0.12, 0.88), y.clamp(0.16, 0.78))
}

fn read_knowledge(state_dir: &Path, agent: &str) -> Vec<Item> {
    if agent.trim().is_empty() {
        return Vec::new();
    }
    let path = state_dir.join("agents").join(agent).join("knowledge.jsonl");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Item>(line).ok())
        .collect()
}

/// 背景星尘：固定种子的线性同余，保证每次启动星位一致
fn dust() -> Vec<StarDust> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) & 0xFFFF) as f32 / 65535.0
    };
    (0..DUST_COUNT)
        .map(|_| {
            let x = next();
            let y = next();
            let size = 0.8 + next() * 1.8;
            let alpha = 0.32 + next() * 0.62;
            let twinkle = next() * 6.28;
            StarDust {
                x,
                y,
                size,
                alpha,
                twinkle,
            }
        })
        .collect()
}

fn hash(text: &str) -> u64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        value ^= *byte as u64;
        value = value.wrapping_mul(0x1000_0000_01b3);
    }
    value
}

fn short_role(role: &str, lang: Lang) -> String {
    let role = role.trim();
    if role.is_empty() {
        return (if lang.is_en() { "AGENT" } else { "智能体" }).to_string();
    }
    role.chars().take(12).collect::<String>().to_uppercase()
}

fn short_source(source: &str) -> String {
    let source = source.trim();
    if source.is_empty() {
        "LOCAL".into()
    } else {
        source.chars().take(16).collect::<String>().to_uppercase()
    }
}

/// `2026-11-28T02:35:25Z` → `02:35`
fn short_time(value: &str) -> Option<String> {
    value
        .get(11..16)
        .filter(|text| text.as_bytes().get(2) == Some(&b':'))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 星座位置留在安全区内() {
        for index in 0..8 {
            let (x, y) = cluster_slot(index, 8);
            assert!((0.1..=0.9).contains(&x));
            assert!((0.1..=0.8).contains(&y));
        }
    }

    #[test]
    fn 星尘固定种子且数量稳定() {
        let first = dust();
        let second = dust();
        assert_eq!(first.len(), DUST_COUNT);
        assert_eq!(first[0].x, second[0].x);
        assert!((0.0..=1.0).contains(&first[0].x));
    }

    #[test]
    fn 时间截断只接受合法片段() {
        assert_eq!(short_time("2026-11-28T02:35:25Z").as_deref(), Some("02:35"));
        assert!(short_time("not-a-time").is_none());
    }

    #[test]
    fn 学科骨架均分到星环且跳过空条目() {
        let text = r#"{
            "disciplines": [
                { "name": "哲学", "en": "Philosophy", "children": ["伦理学", "逻辑学"] },
                { "name": "数学", "children": ["代数"] },
                { "name": "   ", "en": "" },
                { "name": "物理学", "children": ["力学", "光学", "热学"] }
            ]
        }"#;
        let (items, subs) = parse_taxonomy(text, Lang::Zh);
        assert_eq!(items.len(), 3);
        assert_eq!(subs, 6);
        assert_eq!(items[0].name.as_str(), "哲学");
        assert_eq!(items[0].phase, 0.0);
        assert!((items[1].phase - std::f32::consts::TAU / 3.0).abs() < 1e-5);

        let (english, _) = parse_taxonomy(text, Lang::En);
        assert_eq!(english[0].name.as_str(), "Philosophy");
    }
}
