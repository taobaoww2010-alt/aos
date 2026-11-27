//! 命令注册表
//!
//! 菜单内容来自 `menu.toml`（默认 `/etc/aos/menu.toml`，可用 `AOS_MENU_CONFIG`
//! 覆盖）。文件缺失或解析失败时退回编译进二进制的同一份注册表，
//! 保证镜像里即使配置被误删，`Super+Space` 仍是可用的。
//!
//! 为了不引入额外依赖，这里只实现注册表用到的 TOML 子集：
//! `[menu]`、`[[section]]`、`[[section.item]]` 三种表，以及字符串、
//! 单引号字面量字符串和字符串数组三种值。
//!
//! ```toml
//! [menu]
//! title = "AOS // COMMAND"
//! subtitle = "SUPER+SPACE"
//!
//! [[section]]
//! label = "INSTALL"
//! hint = "应用"
//!
//! [[section.item]]
//! label = "CHROMIUM"
//! hint = "网页浏览器"
//! command = ["chromium-browser"]
//! ```
//!
//! 每个条目要么给 `command`（交给合成器 `Launch`），要么给 `ipc`
//! （`launcher` / `control` / `agent` / `theme` / `lock` / `notification`）。

use std::path::PathBuf;

/// 编译期内置的注册表，同时也是镜像里的默认配置
pub const DEFAULT_TOML: &str = include_str!("../../../../os/rootfs/etc/aos/menu.toml");

/// 注册表根
#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub menu: MenuMeta,
    pub sections: Vec<Section>,
}

/// 面板标题
#[derive(Debug, Clone)]
pub struct MenuMeta {
    pub title: String,
    pub subtitle: String,
}

impl Default for MenuMeta {
    fn default() -> Self {
        Self {
            title: "AOS // COMMAND".to_string(),
            subtitle: "SUPER+SPACE".to_string(),
        }
    }
}

/// 一组命令
#[derive(Debug, Clone, Default)]
pub struct Section {
    pub label: String,
    pub hint: String,
    /// 英文说明；缺失时沿用 `hint`
    pub hint_en: String,
    pub items: Vec<Item>,
}

/// 一条命令
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub label: String,
    pub hint: String,
    /// 英文说明；缺失时沿用 `hint`
    pub hint_en: String,
    /// 交给合成器 `Launch` 的命令行
    pub command: Vec<String>,
    /// 语义动作，取值见模块文档
    pub ipc: String,
}

/// 读取注册表；失败时退回内置版本
pub fn load() -> Registry {
    let path = std::env::var("AOS_MENU_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/aos/menu.toml"));

    if let Ok(text) = std::fs::read_to_string(&path) {
        match parse(&text) {
            Ok(registry) => return registry,
            Err(error) => eprintln!("命令注册表 {} 解析失败：{error}", path.display()),
        }
    }

    match parse(DEFAULT_TOML) {
        Ok(registry) => registry,
        Err(error) => {
            eprintln!("内置命令注册表无效：{error}");
            Registry::default()
        }
    }
}

/// 解析注册表 TOML 子集
pub fn parse(text: &str) -> Result<Registry, String> {
    let mut registry = Registry::default();
    let mut section: Option<Section> = None;
    let mut item: Option<Item> = None;
    let mut target = Target::Menu;

    for (index, raw) in text.lines().enumerate() {
        let lineno = index + 1;
        let line = strip_comment(raw);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(name) = line
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
        {
            flush_item(&mut section, &mut item);
            match name.trim() {
                "section" => {
                    flush_section(&mut registry, &mut section);
                    section = Some(Section::default());
                    target = Target::Section;
                }
                "section.item" => {
                    if section.is_none() {
                        return Err(format!("第 {lineno} 行：section.item 出现在 section 之前"));
                    }
                    item = Some(Item::default());
                    target = Target::Item;
                }
                other => return Err(format!("第 {lineno} 行：未知表 [[{other}]]")),
            }
            continue;
        }

        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            flush_item(&mut section, &mut item);
            flush_section(&mut registry, &mut section);
            match name.trim() {
                "menu" => target = Target::Menu,
                other => return Err(format!("第 {lineno} 行：未知表 [{other}]")),
            }
            continue;
        }

        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("第 {lineno} 行：缺少 = "))?;
        let key = key.trim();
        let value = value.trim();

        match target {
            Target::Menu => match key {
                "title" => registry.menu.title = parse_string(value, lineno)?,
                "subtitle" => registry.menu.subtitle = parse_string(value, lineno)?,
                other => return Err(format!("第 {lineno} 行：menu 不支持键 {other}")),
            },
            Target::Section => {
                let section = section
                    .as_mut()
                    .ok_or_else(|| format!("第 {lineno} 行：缺少 [[section]]"))?;
                match key {
                    "label" => section.label = parse_string(value, lineno)?,
                    "hint" => section.hint = parse_string(value, lineno)?,
                    "hint_en" => section.hint_en = parse_string(value, lineno)?,
                    // 保留 id 便于将来按名字定位，当前不参与渲染
                    "id" => {
                        parse_string(value, lineno)?;
                    }
                    other => return Err(format!("第 {lineno} 行：section 不支持键 {other}")),
                }
            }
            Target::Item => {
                let item = item
                    .as_mut()
                    .ok_or_else(|| format!("第 {lineno} 行：缺少 [[section.item]]"))?;
                match key {
                    "label" => item.label = parse_string(value, lineno)?,
                    "hint" => item.hint = parse_string(value, lineno)?,
                    "hint_en" => item.hint_en = parse_string(value, lineno)?,
                    "ipc" => item.ipc = parse_string(value, lineno)?,
                    "command" => item.command = parse_array(value, lineno)?,
                    other => return Err(format!("第 {lineno} 行：item 不支持键 {other}")),
                }
            }
        }
    }

    flush_item(&mut section, &mut item);
    flush_section(&mut registry, &mut section);

    registry.sections.retain_mut(|section| {
        section.items.retain(|item| {
            !item.label.is_empty() && (!item.command.is_empty() || !item.ipc.is_empty())
        });
        !section.label.is_empty() && !section.items.is_empty()
    });

    Ok(registry)
}

/// 当前正在填充的表
enum Target {
    Menu,
    Section,
    Item,
}

fn flush_item(section: &mut Option<Section>, item: &mut Option<Item>) {
    if let (Some(section), Some(item)) = (section.as_mut(), item.take()) {
        section.items.push(item);
    }
}

fn flush_section(registry: &mut Registry, section: &mut Option<Section>) {
    if let Some(section) = section.take() {
        registry.sections.push(section);
    }
}

/// 去掉行尾注释；引号内的 `#` 保留
fn strip_comment(line: &str) -> String {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        match quote {
            Some(current) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' && current == '"' {
                    escaped = true;
                } else if ch == current {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '#' => return line[..index].to_string(),
                _ => {}
            },
        }
    }
    line.to_string()
}

/// 解析一个字符串值
fn parse_string(value: &str, lineno: usize) -> Result<String, String> {
    if let Some(rest) = value.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => {
                    if chars.as_str().trim().is_empty() {
                        return Ok(out);
                    }
                    return Err(format!("第 {lineno} 行：字符串后有多余内容"));
                }
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => return Err(format!("第 {lineno} 行：不支持的转义 \\{other}")),
                    None => return Err(format!("第 {lineno} 行：字符串未结束")),
                },
                _ => out.push(ch),
            }
        }
        return Err(format!("第 {lineno} 行：字符串未结束"));
    }

    if let Some(rest) = value.strip_prefix('\'') {
        let Some(end) = rest.find('\'') else {
            return Err(format!("第 {lineno} 行：字符串未结束"));
        };
        if !rest[end + 1..].trim().is_empty() {
            return Err(format!("第 {lineno} 行：字符串后有多余内容"));
        }
        return Ok(rest[..end].to_string());
    }

    Err(format!("第 {lineno} 行：值必须是字符串"))
}

/// 解析字符串数组
fn parse_array(value: &str, lineno: usize) -> Result<Vec<String>, String> {
    let inner = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| format!("第 {lineno} 行：值必须是数组"))?;

    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in inner.chars() {
        match quote {
            Some(current_quote) => {
                current.push(ch);
                if escaped {
                    escaped = false;
                } else if ch == '\\' && current_quote == '"' {
                    escaped = true;
                } else if ch == current_quote {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                ',' => {
                    let part = current.trim();
                    if !part.is_empty() {
                        parts.push(part.to_string());
                    }
                    current.clear();
                }
                _ => current.push(ch),
            },
        }
    }
    if quote.is_some() {
        return Err(format!("第 {lineno} 行：数组中的字符串未结束"));
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }

    parts
        .iter()
        .map(|part| parse_string(part, lineno))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_registry_has_expected_sections() {
        let registry = parse(DEFAULT_TOML).expect("内置注册表应能解析");
        let labels: Vec<&str> = registry
            .sections
            .iter()
            .map(|section| section.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["INSTALL", "SETUP", "DEV", "UPDATE", "SHARE", "TRIGGER"]
        );
        assert!(registry
            .sections
            .iter()
            .all(|section| !section.items.is_empty()));
        assert_eq!(registry.menu.title, "AOS // COMMAND");
    }

    #[test]
    fn command_arrays_and_literal_strings() {
        let registry = parse(
            "[[section]]\nlabel = \"TRIGGER\"\n\
             [[section.item]]\nlabel = '截图'\ncommand = [\"aos-capture\", \"--full\"]\n\
             [[section.item]]\nlabel = \"外壳\"\ncommand = [\"sh\", \"-c\", 'echo \"a\" # 注释']\n",
        )
        .unwrap();
        let items = &registry.sections[0].items;
        assert_eq!(items[0].command, ["aos-capture", "--full"]);
        assert_eq!(items[1].command[2], "echo \"a\" # 注释");
    }

    #[test]
    fn hint_en_is_parsed() {
        let registry = parse(
            "[[section]]\nlabel = \"INSTALL\"\nhint = \"应用\"\nhint_en = \"Apps\"\n\
             [[section.item]]\nlabel = \"CHROMIUM\"\nhint = \"网页浏览器\"\n\
             hint_en = \"Web browser\"\ncommand = [\"chromium-browser\"]\n",
        )
        .unwrap();
        assert_eq!(registry.sections[0].hint_en, "Apps");
        assert_eq!(registry.sections[0].items[0].hint_en, "Web browser");
        let builtin = parse(DEFAULT_TOML).unwrap();
        assert!(builtin
            .sections
            .iter()
            .all(|section| !section.hint_en.is_empty()));
        assert!(builtin
            .sections
            .iter()
            .all(|section| section.items.iter().all(|item| !item.hint_en.is_empty())));
    }

    #[test]
    fn invalid_items_are_dropped() {
        let text = r#"
            [[section]]
            label = "TRIGGER"
            [[section.item]]
            label = "空条目"
            [[section.item]]
            label = "截图"
            command = ["aos-capture"]
            [[section]]
            label = "空分组"
        "#;
        let registry = parse(text).unwrap();
        assert_eq!(registry.sections.len(), 1);
        assert_eq!(registry.sections[0].items.len(), 1);
        assert_eq!(registry.sections[0].items[0].label, "截图");
        assert_eq!(registry.menu.title, "AOS // COMMAND");
    }
}
