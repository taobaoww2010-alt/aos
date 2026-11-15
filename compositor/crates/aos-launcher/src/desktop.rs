//! `.desktop` 文件扫描
//!
//! 只读取 `[Desktop Entry]` 组里启动器需要的字段，不引入额外的 ini 依赖。
//! 解析失败或字段不完整的条目直接跳过：桌面文件格式错误不应阻止启动器工作。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 一个可启动的应用条目
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    /// 已去掉字段码、可直接交给 `Command` 的参数列表
    pub exec: Vec<String>,
    pub comment: String,
}

/// 扫描所有应用目录，按名称去重并排序
pub fn scan() -> Vec<AppEntry> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in application_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }
            let Some(app) = parse_file(&path) else {
                continue;
            };
            // 同名应用优先保留靠前目录（用户目录优先）
            if seen.insert(app.name.clone()) {
                apps.push(app);
            }
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps
}

/// 按 XDG 规范返回应用目录，用户目录优先
fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local/share")));
    if let Some(dir) = data_home {
        dirs.push(dir.join("applications"));
    }

    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        dirs.push(Path::new(dir).join("applications"));
    }
    dirs
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn parse_file(path: &Path) -> Option<AppEntry> {
    let text = std::fs::read_to_string(path).ok()?;
    parse(&text)
}

/// 解析一份桌面文件内容
pub fn parse(text: &str) -> Option<AppEntry> {
    let mut in_entry = false;
    let mut name = None;
    let mut exec = None;
    let mut comment = String::new();
    let mut hidden = false;
    let mut no_display = false;
    let mut entry_type = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Type" => entry_type = Some(value.trim().to_string()),
            "Name" => name = Some(value.trim().to_string()),
            "Exec" => exec = Some(value.trim().to_string()),
            "Comment" => comment = value.trim().to_string(),
            "Hidden" => hidden = value.trim() == "true",
            "NoDisplay" => no_display = value.trim() == "true",
            _ => {}
        }
    }

    if entry_type.as_deref() != Some("Application") || hidden || no_display {
        return None;
    }
    let name = name.filter(|name| !name.is_empty())?;
    let command = exec.and_then(|exec| split_exec(&exec));
    let exec = command?;
    Some(AppEntry {
        name,
        exec,
        comment,
    })
}

/// 按 freedesktop 规则拆分 `Exec` 并去掉字段码
fn split_exec(exec: &str) -> Option<Vec<String>> {
    // (参数, 是否整体被引号包裹)；引号内的 `%` 不做字段码展开
    let mut args: Vec<(String, bool)> = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    let mut started = false;

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                quoted = true;
                started = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    if in_quotes && (next == '"' || next == '\\') {
                        current.push(next);
                    } else {
                        current.push('\\');
                        current.push(next);
                    }
                }
            }
            ' ' | '\t' if !in_quotes => {
                if started || !current.is_empty() {
                    if !current.is_empty() {
                        args.push((std::mem::take(&mut current), quoted));
                    }
                    started = false;
                    quoted = false;
                }
            }
            _ => {
                current.push(ch);
                started = true;
            }
        }
    }
    if !current.is_empty() {
        args.push((current, quoted));
    }

    let cleaned: Vec<String> = args
        .into_iter()
        .filter_map(|(arg, quoted)| {
            if quoted {
                Some(arg)
            } else {
                strip_field_codes(&arg)
            }
        })
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// 去掉 `%f` `%U` 等字段码；`%%` 还原成 `%`。
/// 如果整个参数只是字段码（例如单独的 `%F`），返回 `None` 表示丢弃。
fn strip_field_codes(arg: &str) -> Option<String> {
    let mut result = String::new();
    let mut chars = arg.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            result.push(ch);
            continue;
        }
        match chars.next() {
            Some('%') => result.push('%'),
            Some(_) => {}
            None => result.push('%'),
        }
    }
    if result.is_empty() {
        None
    } else {
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_entry() {
        let text = "\
[Desktop Entry]
Type=Application
Name=Files
Comment=浏览文件
Exec=nautilus --new-window %U
";
        let app = parse(text).unwrap();
        assert_eq!(app.name, "Files");
        assert_eq!(app.exec, vec!["nautilus", "--new-window"]);
        assert_eq!(app.comment, "浏览文件");
    }

    #[test]
    fn skips_hidden_and_nondisplay() {
        for flag in ["Hidden", "NoDisplay"] {
            let text = format!("[Desktop Entry]\nType=Application\nName=X\nExec=x\n{flag}=true\n");
            assert!(parse(&text).is_none());
        }
    }

    #[test]
    fn handles_quoted_arguments() {
        let text = "[Desktop Entry]\nType=Application\nName=X\nExec=sh -c \"echo %f\" %F\n";
        let app = parse(text).unwrap();
        assert_eq!(app.exec, vec!["sh", "-c", "echo %f"]);
    }

    #[test]
    fn keeps_literal_percent() {
        assert_eq!(strip_field_codes("100%%").as_deref(), Some("100%"));
        assert_eq!(strip_field_codes("%F"), None);
    }
}
