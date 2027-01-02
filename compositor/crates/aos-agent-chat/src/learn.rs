//! 学习：把对话沉淀进知识库，并在下次提问时取回相关条目
//!
//! 知识库与 `aos-agentd` 共用同一份文件：
//! `<state>/agents/<id>/knowledge.jsonl`，一行一条，字段与抓取条目一致，
//! 只是 `source` 记为 `conversation`。这样星图会把「聊出来的知识」
//! 和「抓回来的资讯」画成同一片星域，agentd 下一轮摄入也会把它们算进快照。
//!
//! 检索不做向量化：中文按字符二元组、英文按词，算与问题的重合度。
//! 条目量只有几十到几百行，直接读文件足够。

use std::io::Write;
use std::path::PathBuf;

use serde_json::{json, Value};

/// 对话知识默认归到总控智能体
const AGENT: &str = "atlas";
/// 单条知识摘要上限
const SUMMARY_LIMIT: usize = 300;
/// 回答太短的（「好的」「收到」）不值得记
const MIN_ANSWER: usize = 24;

/// 知识/心智状态目录：由 `aos_ipc::mind::knowledge_dir()` 统一口径——生产为
/// `/var/lib/aos`（与 `mind/current.json` 投影、`agents/atlas/knowledge.jsonl`
/// 沉淀、技能草稿同一目录；`AOS_KNOWLEDGE_DIR` 可覆盖），开发机无该目录时
/// 退回 `$XDG_STATE_HOME/aos`。旧实现用 `knowledge_state_dir()` 会在
/// agent-runtime unit 下落进 `$XDG_STATE_HOME/aos` 影子目录，与投影/读取错位。
fn state_dir() -> PathBuf {
    aos_ipc::mind::knowledge_dir()
}

fn knowledge_path() -> PathBuf {
    state_dir().join("agents").join(AGENT).join("knowledge.jsonl")
}

/// FNV-1a，与 agentd 的条目 id 口径一致
fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 去掉代码块与多余空白，压成一行可直接朗读/阅读的摘要
fn summarise(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.is_empty() || trimmed.starts_with("::") {
            continue;
        }
        let line = trimmed.trim_start_matches(['#', '>', '-', '*', '+', '|', ' ']);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
        if out.chars().count() >= SUMMARY_LIMIT {
            break;
        }
    }
    out.chars().take(SUMMARY_LIMIT).collect()
}

fn normalise(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 相关性：问题与条目的字符重合度（中文友好），返回 0..=1
fn overlap(question: &str, entry: &str) -> f32 {
    let q = normalise(question);
    let e = normalise(entry);
    if q.is_empty() || e.is_empty() {
        return 0.0;
    }
    let mut hit = 0usize;
    let q_chars: Vec<char> = q.chars().collect();
    for window in q_chars.windows(2) {
        let pair: String = window.iter().collect();
        if e.contains(&pair) {
            hit += 1;
        }
    }
    let total = q_chars.len().saturating_sub(1).max(1);
    (hit as f32 / total as f32).min(1.0)
}

/// 读全部条目；损坏行直接跳过
fn entries() -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(knowledge_path()) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

/// 取与问题最相关的条目，拼成提示词前缀
pub fn context_block(question: &str) -> Option<String> {
    let mut scored: Vec<(f32, String, String)> = entries()
        .into_iter()
        .filter_map(|entry| {
            let title = entry.get("title")?.as_str()?.to_string();
            let summary = entry.get("summary")?.as_str()?.to_string();
            if title.trim().is_empty() {
                return None;
            }
            let score = overlap(question, &format!("{title} {summary}"));
            (score > 0.12).then_some((score, title, summary))
        })
        .collect();
    if scored.is_empty() {
        return None;
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(3);

    let mut block = String::from("[已知知识]\n");
    for (_, title, summary) in scored {
        let summary = summary.chars().take(120).collect::<String>();
        block.push_str("- ");
        block.push_str(title.trim());
        if !summary.trim().is_empty() {
            block.push_str("：");
            block.push_str(summary.trim());
        }
        block.push('\n');
    }
    block.push_str("[回答时优先用已知知识，不必重复检索]\n");
    Some(block)
}

/// 把一轮问答写进知识库；重复问题、过短回答与错误信息都跳过
pub fn remember(question: &str, answer: &str) -> bool {
    let question = question.trim();
    let summary = summarise(answer);
    if question.chars().count() < 2 || summary.chars().count() < MIN_ANSWER {
        return false;
    }
    let key = format!("chat:{}", normalise(question));
    if entries()
        .iter()
        .any(|entry| entry.get("key").and_then(Value::as_str) == Some(key.as_str()))
    {
        // 同一问题已经学过；将来若有更完整的回答可以再做覆盖
        return false;
    }

    let title: String = question.chars().take(80).collect();
    let record = json!({
        "id": fnv1a_hex(&key),
        "key": key,
        "title": title,
        "summary": summary,
        "link": "",
        "source": "conversation",
        "published": now(),
        "relevance": 1.0,
        "accepted_at": now(),
    });

    let path = knowledge_path();
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return false;
    };
    let _ = writeln!(file, "{record}");
    true
}

fn now() -> String {
    // 与 agentd 的 accepted_at 口径一致：RFC3339 UTC
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    rfc3339(secs)
}

/// epoch 秒 → `2026-11-28T07:12:07Z`，避免为一行时间引入 chrono
fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);

    // Howard Hinnant 的 civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 时间格式正确() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_764_313_927), "2025-11-28T07:12:07Z");
    }

    #[test]
    fn 摘要去掉代码块() {
        let text = "先看这里\n```sh\nrm -rf /\n```\n结论：不要删";
        let summary = summarise(text);
        assert!(!summary.contains("rm -rf"));
        assert!(summary.contains("结论"));
    }

    #[test]
    fn 相关问题得分更高() {
        let high = overlap("星图动画怎么实现的", "星图动画由宿主循环驱动");
        let low = overlap("星图动画怎么实现的", "今天午饭吃红烧肉");
        assert!(high > low);
    }
}
