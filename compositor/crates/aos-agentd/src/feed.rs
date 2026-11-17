//! 资讯抓取结果解析
//!
//! 不引入 HTTP/XML 依赖，按以下顺序尽力解析：
//! 1. JSON（JSON Feed：`items[]`，或顶层数组）
//! 2. RSS / Atom（扫描 `<item>` / `<entry>` 块，处理 CDATA 与常见实体）
//! 3. 纯文本（一行一条）
//!
//! 摘要统一去 HTML 标签、压缩空白、截断到约 280 字。

use serde_json::Value;

/// 单次抓取最多解析的条目数
const MAX_ITEMS: usize = 200;
/// 摘要截断长度
const SUMMARY_LIMIT: usize = 280;

/// 解析出来的一条资讯，尚未绑定来源与智能体
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawItem {
    pub title: String,
    pub summary: String,
    pub link: String,
    pub published: String,
}

pub fn parse(body: &str) -> Vec<RawItem> {
    let trimmed = body.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Some(items) = parse_json(trimmed) {
            if !items.is_empty() {
                return items;
            }
        }
    }

    let lower = trimmed.to_ascii_lowercase();
    if ["<rss", "<feed", "<item", "<entry"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        let items = parse_markup(trimmed);
        if !items.is_empty() {
            return items;
        }
    }

    parse_plain(trimmed)
}

fn parse_json(text: &str) -> Option<Vec<RawItem>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let array = match value.get("items").and_then(Value::as_array) {
        Some(items) => items,
        None => value.as_array()?,
    };

    let mut out = Vec::new();
    for item in array.iter().take(MAX_ITEMS) {
        let title = json_field(item, &["title"]);
        let summary = json_field(item, &["summary", "content_text", "content_html"]);
        let link = json_field(item, &["url", "external_url", "id"]);
        let published = json_field(item, &["date_published", "date_modified"]);

        let summary = if summary.is_empty() {
            title.clone()
        } else {
            summary
        };
        if title.is_empty() && summary.is_empty() {
            continue;
        }
        let title = if title.is_empty() {
            truncate(&summary, 80)
        } else {
            title
        };
        out.push(RawItem {
            title: clean(&title),
            summary: truncate(&clean(&summary), SUMMARY_LIMIT),
            link,
            published,
        });
    }
    Some(out)
}

fn json_field(item: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| item.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn parse_markup(body: &str) -> Vec<RawItem> {
    let lower = body.to_ascii_lowercase();
    let mut out = Vec::new();

    for tag in ["item", "entry"] {
        for (start, end) in block_ranges(&lower, tag) {
            let block = &body[start..end];
            let title = tag_text(block, "title").unwrap_or_default();
            let raw_summary = tag_text(block, "content:encoded").unwrap_or_else(|| {
                tag_text(block, "description")
                    .or_else(|| tag_text(block, "summary"))
                    .or_else(|| tag_text(block, "content"))
                    .unwrap_or_default()
            });
            let link = tag_text(block, "link")
                .filter(|value| !value.is_empty())
                .or_else(|| attr_value(block, "link", "href"))
                .unwrap_or_default();
            let published = tag_text(block, "pubdate").unwrap_or_else(|| {
                tag_text(block, "published")
                    .or_else(|| tag_text(block, "updated"))
                    .or_else(|| tag_text(block, "dc:date"))
                    .unwrap_or_default()
            });

            let summary = if raw_summary.is_empty() {
                title.clone()
            } else {
                raw_summary
            };
            if title.is_empty() && summary.is_empty() {
                continue;
            }
            let title = if title.is_empty() {
                truncate(&summary, 80)
            } else {
                title
            };

            out.push(RawItem {
                title,
                summary: truncate(&summary, SUMMARY_LIMIT),
                link,
                published,
            });
            if out.len() >= MAX_ITEMS {
                return out;
            }
        }
    }

    out
}

/// 找出所有 `<tag>...</tag>` 的内容区间（左闭右开），大小写不敏感
fn block_ranges(lower: &str, tag: &str) -> Vec<(usize, usize)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut ranges = Vec::new();
    let mut pos = 0;

    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        let Some(gt_rel) = lower[after..].find('>') else {
            break;
        };
        let content_start = after + gt_rel + 1;
        if lower[start..content_start].trim_end().ends_with("/>") {
            pos = content_start;
            continue;
        }
        let Some(close_rel) = lower[content_start..].find(&close) else {
            break;
        };
        let content_end = content_start + close_rel;
        ranges.push((content_start, content_end));
        pos = content_end + close.len();
    }

    ranges
}

/// 取第一个 `<tag>...</tag>` 的清洗后文本
fn tag_text(block: &str, tag: &str) -> Option<String> {
    let lower = block.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut pos = 0;

    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        let boundary_ok = matches!(
            lower.as_bytes().get(after),
            Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
        );
        if !boundary_ok {
            pos = after;
            continue;
        }
        let gt_rel = lower[after..].find('>')?;
        let content_start = after + gt_rel + 1;
        if lower[start..content_start].trim_end().ends_with("/>") {
            pos = content_start;
            continue;
        }
        let Some(close_rel) = lower[content_start..].find(&close) else {
            pos = content_start;
            continue;
        };
        let content_end = content_start + close_rel;
        let cleaned = clean(&block[content_start..content_end]);
        return if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        };
    }

    None
}

/// 取标签属性值，如 Atom 的 `<link href="..."/>`
fn attr_value(block: &str, tag: &str, attr: &str) -> Option<String> {
    let lower = block.to_ascii_lowercase();
    let open = format!("<{tag}");
    let mut pos = 0;

    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        let after = start + open.len();
        let gt_rel = lower[after..].find('>')?;
        let end = after + gt_rel;
        if let Some(value) = attr_in(&block[start..end], attr) {
            return Some(value);
        }
        pos = end + 1;
    }

    None
}

fn attr_in(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let index = lower.find(&needle)?;
    let rest = tag[index + needle.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let inner = &rest[1..];
        let end = inner.find(quote)?;
        Some(unescape_entities(inner[..end].trim()))
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

fn parse_plain(text: &str) -> Vec<RawItem> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_ITEMS)
        .map(|line| {
            let line = clean(line);
            RawItem {
                title: truncate(&line, 80),
                summary: truncate(&line, SUMMARY_LIMIT),
                link: String::new(),
                published: String::new(),
            }
        })
        .collect()
}

/// 解实体 → 去 HTML 标签 → 压空白
fn clean(raw: &str) -> String {
    let text = cdata_inner(raw).unwrap_or(raw);
    let text = strip_html(&unescape_entities(text));
    collapse(&text)
}

fn cdata_inner(raw: &str) -> Option<&str> {
    let start = raw.find("<![CDATA[")?;
    let rest = &raw[start + "<![CDATA[".len()..];
    let end = rest.find("]]>")?;
    Some(&rest[..end])
}

fn strip_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn unescape_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析_rss_的_cdata_与_html() {
        let body = r#"<?xml version="1.0"?>
        <rss version="2.0"><channel>
          <item>
            <title><![CDATA[Rust 1.90 发布]]></title>
            <description><![CDATA[<p>性能提升 &amp; 新 API</p>]]></description>
            <link>https://example.com/rust</link>
            <pubDate>Mon, 17 Nov 2026 10:00:00 GMT</pubDate>
          </item>
          <item>
            <title>Wayland 合成器笔记</title>
            <description>第一行&lt;br&gt;第二行</description>
            <link>https://example.com/wayland</link>
          </item>
        </channel></rss>"#;

        let items = parse(body);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Rust 1.90 发布");
        assert_eq!(items[0].summary, "性能提升 & 新 API");
        assert_eq!(items[0].link, "https://example.com/rust");
        assert!(items[0].published.contains("2026"));
        assert_eq!(items[1].summary, "第一行第二行");
    }

    #[test]
    fn 解析_atom_的_链接属性() {
        let body = r#"<feed xmlns="http://www.w3.org/2005/Atom">
          <entry>
            <title>内核调度</title>
            <summary>EEVDF 的细节</summary>
            <link href="https://example.com/kernel"/>
            <updated>2026-11-17T10:00:00Z</updated>
          </entry>
        </feed>"#;

        let items = parse(body);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "内核调度");
        assert_eq!(items[0].summary, "EEVDF 的细节");
        assert_eq!(items[0].link, "https://example.com/kernel");
    }

    #[test]
    fn 解析_json_feed() {
        let body = r#"{
          "version": "https://jsonfeed.org/version/1.1",
          "items": [
            { "title": "GPU 驱动", "summary": "<b>Mesa</b> 更新", "url": "https://example.com/mesa", "date_published": "2026-11-17T09:00:00Z" },
            { "content_text": "只有正文", "url": "https://example.com/only-body" }
          ]
        }"#;

        let items = parse(body);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].summary, "Mesa 更新");
        assert_eq!(items[1].title, "只有正文");
    }

    #[test]
    fn 纯文本按行处理() {
        let body = "第一行笔记\n\n  第二行   有空格 \n";
        let items = parse(body);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "第一行笔记");
        assert_eq!(items[1].summary, "第二行 有空格");
    }

    #[test]
    fn 截断不会切坏多字节字符() {
        let text = "中".repeat(300);
        let cut = truncate(&text, SUMMARY_LIMIT);
        assert_eq!(cut.chars().count(), SUMMARY_LIMIT + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn 空输入返回空列表() {
        assert!(parse("   \n\t ").is_empty());
    }
}
