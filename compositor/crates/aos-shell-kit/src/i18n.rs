//! 界面语言
//!
//! 与合成器共用 `$XDG_CONFIG_HOME/aos/locale`（默认 `~/.config/aos/locale`）：
//! 合成器 `Super+I` 写入，Shell 进程在每个 Tick 读取，变化时把 Slint 的
//! `Tr.en` 置位，界面上的双语字体立即切换，无需重启进程。

use std::path::PathBuf;

/// 界面语言
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Zh,
    En,
}

impl Lang {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "en" | "en_us" | "en-us" => Self::En,
            _ => Self::Zh,
        }
    }

    pub fn is_en(self) -> bool {
        matches!(self, Self::En)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

/// 语言文件路径（与 `aos-comp::locale` 保持一致）
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("aos/locale")
}

/// 读取当前语言，缺失或损坏时默认中文
pub fn current() -> Lang {
    read_from(&config_path())
}

/// 写入语言（供脚本与测试使用；正常切换由合成器完成）
pub fn set(lang: Lang) -> std::io::Result<()> {
    write_to(&config_path(), lang)
}

fn read_from(path: &std::path::Path) -> Lang {
    std::fs::read_to_string(path)
        .map(|text| Lang::parse(&text))
        .unwrap_or_default()
}

fn write_to(path: &std::path::Path, lang: Lang) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, lang.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_values() {
        assert_eq!(Lang::parse("zh"), Lang::Zh);
        assert_eq!(Lang::parse(" EN "), Lang::En);
        assert_eq!(Lang::parse("en_US"), Lang::En);
        assert_eq!(Lang::parse("other"), Lang::Zh);
        assert!(Lang::En.is_en());
        assert!(!Lang::Zh.is_en());
    }

    #[test]
    fn file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("aos-i18n-{}", std::process::id()));
        let path = dir.join("locale");
        write_to(&path, Lang::En).unwrap();
        assert_eq!(read_from(&path), Lang::En);
        write_to(&path, Lang::Zh).unwrap();
        assert_eq!(read_from(&path), Lang::Zh);
        assert_eq!(read_from(&dir.join("missing")), Lang::Zh);
        let _ = std::fs::remove_dir_all(dir);
    }
}
