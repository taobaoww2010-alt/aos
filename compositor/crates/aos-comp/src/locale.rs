//! 界面语言与输入法切换
//!
//! 语言选择写在 `$XDG_CONFIG_HOME/aos/locale`（默认 `~/.config/aos/locale`），
//! 与 `aos-shell-kit::i18n` 共用同一个文件，因此合成器与各 Shell 进程无需额外协议
//! 就能读到一致的状态；运行中的界面通过 IPC `LocaleChanged` 立即刷新。
//!
//! `Super+I` 同时把 fcitx5 切到中文或英文：中文调用 `fcitx5-remote -o` 激活输入法，
//! 英文调用 `-c` 关闭。命令缺失时只记日志，不影响语言持久化。

use std::path::{Path, PathBuf};

use aos_ipc::Event;
use tracing::{info, warn};

use crate::state::AosState;

/// 界面语言
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    Zh,
    En,
}

impl Locale {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "en" | "en_us" | "en-us" => Self::En,
            _ => Self::Zh,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }
}

/// 语言文件路径
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("aos/locale")
}

/// 读取语言文件，缺失或损坏时默认中文
pub fn load() -> Locale {
    read_from(&config_path())
}

/// 持久化语言
pub fn save(locale: Locale) {
    if let Err(error) = write_to(&config_path(), locale) {
        warn!(%error, "写入语言状态失败");
    }
}

fn read_from(path: &Path) -> Locale {
    std::fs::read_to_string(path)
        .map(|text| Locale::parse(&text))
        .unwrap_or_default()
}

fn write_to(path: &Path, locale: Locale) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, locale.as_str())
}

/// `Super+I`：翻转语言、广播、切换 fcitx5 激活态
pub fn toggle(state: &mut AosState) {
    let next = state.locale.toggled();
    state.locale = next;
    save(next);
    info!(lang = next.as_str(), "切换界面语言");
    state.ipc.broadcast(&Event::LocaleChanged {
        lang: next.as_str().to_string(),
    });
    apply_ime(next);
}

/// 按语言激活或停用 fcitx5
fn apply_ime(locale: Locale) {
    let arg = match locale {
        Locale::Zh => "-o",
        Locale::En => "-c",
    };
    match std::process::Command::new("fcitx5-remote")
        .arg(arg)
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => warn!(code = status.code(), "fcitx5-remote 返回非零"),
        Err(error) => warn!(%error, "fcitx5-remote 不可用"),
    }
}

/// 主题变化后重新生成并重载候选窗配色
pub fn sync_theme() {
    match std::process::Command::new("aos-ime").arg("theme").status() {
        Ok(status) if status.success() => {}
        Ok(status) => warn!(code = status.code(), "aos-ime theme 返回非零"),
        Err(error) => warn!(%error, "aos-ime 不可用，候选窗主题未更新"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_known_values() {
        assert_eq!(Locale::parse("zh"), Locale::Zh);
        assert_eq!(Locale::parse("EN\n"), Locale::En);
        assert_eq!(Locale::parse("en_US"), Locale::En);
        assert_eq!(Locale::parse("fr"), Locale::Zh);
        assert_eq!(Locale::parse(""), Locale::Zh);
    }

    #[test]
    fn toggle_alternates() {
        assert_eq!(Locale::Zh.toggled(), Locale::En);
        assert_eq!(Locale::En.toggled(), Locale::Zh);
    }

    #[test]
    fn write_and_read_roundtrip() {
        let dir = std::env::temp_dir().join(format!("aos-locale-{}", std::process::id()));
        let path = dir.join("locale");
        write_to(&path, Locale::En).unwrap();
        assert_eq!(read_from(&path), Locale::En);
        write_to(&path, Locale::Zh).unwrap();
        assert_eq!(read_from(&path), Locale::Zh);
        assert_eq!(read_from(&dir.join("missing")), Locale::Zh);
        let _ = std::fs::remove_dir_all(dir);
    }
}
