//! 主题包（`theme.toml`）解析与内置主题
//!
//! 主题包同时描述深色与浅色两套配色，以及字体、尺寸、壁纸和终端 ANSI 配色。
//! 合成器在启动与切换时把 [`ActiveTheme`] 广播给所有 Shell 进程；
//! `aos-theme` CLI 复用这里的加载与解析逻辑。
//!
//! 查找顺序（同名主题前者优先）：
//! 1. `$AOS_THEME_DIR`
//! 2. `$XDG_CONFIG_HOME/aos/themes`（默认 `~/.config/aos/themes`）
//! 3. `/etc/aos/themes`
//! 4. `/usr/share/aos/themes`
//!
//! 都找不到时回退到编译进二进制的内置主题。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 默认主题名（观测台桌面稿的 Deep Field 配色）
pub const DEFAULT_THEME: &str = "Deep Field";

/// 一套变体（深色或浅色）的界面配色，值统一为 `#rrggbb`
///
/// 容器级 `serde(default)` 让旧版本序列化的数据（缺少语义色字段）仍可解析。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub bg: String,
    pub panel: String,
    pub panel_raised: String,
    pub fg: String,
    pub muted: String,
    pub faint: String,
    pub border: String,
    pub accent: String,
    pub accent_strong: String,
    pub accent_dim: String,
    pub grid: String,
    pub inverse: String,
    pub danger: String,
    /// 成功 / 运行中 / 开关 ON
    pub success: String,
    /// 警告 / 等待授权
    pub warning: String,
    /// 第二强调色（SCOUT 一类角色标识）
    pub accent_alt: String,
}

impl Default for ThemeColors {
    fn default() -> Self {
        Self {
            bg: "#1a1b26".into(),
            panel: "#14151f".into(),
            panel_raised: "#1f2130".into(),
            fg: "#c0caf5".into(),
            muted: "#6b7394".into(),
            faint: "#24283b".into(),
            border: "#3b4261".into(),
            accent: "#7dcfff".into(),
            accent_strong: "#c0caf5".into(),
            accent_dim: "#3b4261".into(),
            grid: "#2b2f45".into(),
            inverse: "#13141c".into(),
            danger: "#f7768e".into(),
            success: "#9ece6a".into(),
            warning: "#e0af68".into(),
            accent_alt: "#bb9af7".into(),
        }
    }
}

impl ThemeColors {
    /// 按字段名写入一个颜色（解析 `theme.toml` 的 `[dark]` / `[light]` 段）
    fn set(&mut self, key: &str, value: &str, lineno: usize) -> Result<(), String> {
        let color = normalize_color(value)
            .ok_or_else(|| format!("第 {lineno} 行：颜色值 `{value}` 不是 #rrggbb"))?;
        let slot = match key {
            "bg" => &mut self.bg,
            "panel" => &mut self.panel,
            "panel-raised" => &mut self.panel_raised,
            "fg" => &mut self.fg,
            "muted" => &mut self.muted,
            "faint" => &mut self.faint,
            "border" => &mut self.border,
            "accent" => &mut self.accent,
            "accent-strong" => &mut self.accent_strong,
            "accent-dim" => &mut self.accent_dim,
            "grid" => &mut self.grid,
            "inverse" => &mut self.inverse,
            "danger" => &mut self.danger,
            "success" => &mut self.success,
            "warning" => &mut self.warning,
            "accent-alt" => &mut self.accent_alt,
            other => return Err(format!("第 {lineno} 行：未知配色项 `{other}`")),
        };
        *slot = color;
        Ok(())
    }
}

/// 终端 ANSI 16 色；空字符串表示回落到主题的前景/强调色
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalColors {
    pub regular: [String; 8],
    pub bright: [String; 8],
}

impl Default for TerminalColors {
    fn default() -> Self {
        Self {
            regular: std::array::from_fn(|_| String::new()),
            bright: std::array::from_fn(|_| String::new()),
        }
    }
}

impl TerminalColors {
    fn set(&mut self, key: &str, value: &str, lineno: usize) -> Result<(), String> {
        let color = normalize_color(value)
            .ok_or_else(|| format!("第 {lineno} 行：颜色值 `{value}` 不是 #rrggbb"))?;
        if let Some(index) = key
            .strip_prefix("regular")
            .and_then(|digit| digit.parse::<usize>().ok())
        {
            if index >= 8 {
                return Err(format!("第 {lineno} 行：regular 序号超出 0-7"));
            }
            self.regular[index] = color;
            return Ok(());
        }
        if let Some(index) = key
            .strip_prefix("bright")
            .and_then(|digit| digit.parse::<usize>().ok())
        {
            if index >= 8 {
                return Err(format!("第 {lineno} 行：bright 序号超出 0-7"));
            }
            self.bright[index] = color;
            return Ok(());
        }
        Err(format!("第 {lineno} 行：未知终端配色项 `{key}`"))
    }

    /// 取第 index 个 ANSI 色，缺省时回落到 fallback
    pub fn ansi(&self, index: usize, fallback: &str) -> String {
        let value = if index < 8 {
            &self.regular[index]
        } else {
            &self.bright[index - 8]
        };
        if value.is_empty() {
            fallback.to_string()
        } else {
            value.clone()
        }
    }
}

/// 一个主题包
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemePackage {
    pub name: String,
    pub mono: String,
    pub mono_fallback: String,
    pub font_size: f32,
    pub padding: f32,
    /// 可选壁纸图片路径；`None` 时合成器使用当前变体的 `bg` 纯色
    pub wallpaper: Option<String>,
    pub dark: ThemeColors,
    pub light: ThemeColors,
    pub terminal: TerminalColors,
    /// 来源文件；内置主题为 `None`
    pub source: Option<PathBuf>,
}

impl Default for ThemePackage {
    fn default() -> Self {
        builtin()
            .into_iter()
            .find(|theme| theme.name == DEFAULT_THEME)
            .unwrap_or_else(|| ThemePackage {
                name: DEFAULT_THEME.into(),
                mono: "Adwaita Mono".into(),
                mono_fallback: "DejaVu Sans Mono".into(),
                font_size: 12.0,
                padding: 12.0,
                wallpaper: None,
                dark: ThemeColors::default(),
                light: ThemeColors::default(),
                terminal: TerminalColors::default(),
                source: None,
            })
    }
}

impl ThemePackage {
    /// 按明暗模式生成要下发的活动主题
    pub fn active(&self, dark: bool) -> ActiveTheme {
        ActiveTheme {
            name: self.name.clone(),
            dark,
            colors: if dark {
                self.dark.clone()
            } else {
                self.light.clone()
            },
            mono: self.mono.clone(),
            mono_fallback: self.mono_fallback.clone(),
            font_size: self.font_size,
            padding: self.padding,
            wallpaper: self.wallpaper.clone().unwrap_or_default(),
        }
    }
}

/// 广播给 Shell 进程的当前主题
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveTheme {
    pub name: String,
    pub dark: bool,
    pub colors: ThemeColors,
    pub mono: String,
    pub mono_fallback: String,
    pub font_size: f32,
    pub padding: f32,
    /// 空字符串表示使用 `colors.bg` 纯色背景
    pub wallpaper: String,
}

/// 把 `#rrggbb` / `rrggbb` 归一化为小写 `#rrggbb`
pub fn normalize_color(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('"').trim_matches('\'');
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", hex.to_ascii_lowercase()))
}

/// 解析 `theme.toml` 的一个子集
pub fn parse(text: &str) -> Result<ThemePackage, String> {
    let mut name = None;
    let mut mono = "Adwaita Mono".to_string();
    let mut mono_fallback = "DejaVu Sans Mono".to_string();
    let mut font_size = 12.0f32;
    let mut padding = 12.0f32;
    let mut wallpaper = None;
    let mut dark = ThemeColors::default();
    let mut light = ThemeColors::default();
    let mut terminal = TerminalColors::default();
    let mut has_dark = false;
    let mut has_light = false;
    let mut section = String::new();

    for (index, raw) in text.lines().enumerate() {
        let lineno = index + 1;
        let line = strip_comment(raw).trim().to_string();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .ok_or_else(|| format!("第 {lineno} 行：段名缺少 `]`"))?;
            section = inner.trim().to_ascii_lowercase();
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("第 {lineno} 行：缺少 `=`"))?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match (section.as_str(), key.as_str()) {
            ("", "name") => name = Some(parse_string(value, lineno)?),
            ("", "mono") => mono = parse_string(value, lineno)?,
            ("", "mono-fallback") => mono_fallback = parse_string(value, lineno)?,
            ("", "font-size") => font_size = parse_number(value, lineno)?,
            ("", "padding") => padding = parse_number(value, lineno)?,
            ("", "wallpaper") => {
                let path = parse_string(value, lineno)?;
                if !path.is_empty() {
                    wallpaper = Some(path);
                }
            }
            ("dark", _) => {
                dark.set(&key, value, lineno)?;
                has_dark = true;
            }
            ("light", _) => {
                light.set(&key, value, lineno)?;
                has_light = true;
            }
            ("terminal", _) => terminal.set(&key, value, lineno)?,
            (other, _) => return Err(format!("第 {lineno} 行：未知段 `[{other}]`")),
        }
    }

    let name = name.ok_or_else(|| "缺少 name".to_string())?;
    if !has_dark && !has_light {
        return Err("至少需要 [dark] 或 [light] 配色段".into());
    }
    if !has_dark {
        dark = light.clone();
    }
    if !has_light {
        light = dark.clone();
    }
    if font_size <= 0.0 {
        return Err("font-size 必须大于 0".into());
    }
    if padding < 0.0 {
        return Err("padding 不能为负".into());
    }
    Ok(ThemePackage {
        name,
        mono,
        mono_fallback,
        font_size,
        padding,
        wallpaper,
        dark,
        light,
        terminal,
        source: None,
    })
}

/// 去掉行内 `#` 注释，但保留引号内的内容
fn strip_comment(line: &str) -> String {
    let mut quote = None;
    for (index, ch) in line.char_indices() {
        match ch {
            '"' | '\'' => {
                if quote == Some(ch) {
                    quote = None;
                } else if quote.is_none() {
                    quote = Some(ch);
                }
            }
            '#' if quote.is_none() => return line[..index].to_string(),
            _ => {}
        }
    }
    line.to_string()
}

fn parse_string(value: &str, lineno: usize) -> Result<String, String> {
    let value = value.trim();
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        return Ok(value[1..value.len() - 1].to_string());
    }
    if value.is_empty() {
        return Ok(String::new());
    }
    Err(format!("第 {lineno} 行：字符串需要引号"))
}

fn parse_number(value: &str, lineno: usize) -> Result<f32, String> {
    value
        .trim()
        .parse::<f32>()
        .map_err(|_| format!("第 {lineno} 行：`{value}` 不是数字"))
}

/// 编译进二进制的内置主题
pub fn builtin() -> Vec<ThemePackage> {
    const SOURCES: [&str; 8] = [
        include_str!("../../../../themes/deep-field.toml"),
        include_str!("../../../../themes/tokyo-night.toml"),
        include_str!("../../../../themes/tron.toml"),
        include_str!("../../../../themes/nord.toml"),
        include_str!("../../../../themes/gruvbox.toml"),
        include_str!("../../../../themes/dracula.toml"),
        include_str!("../../../../themes/solarized.toml"),
        include_str!("../../../../themes/catppuccin.toml"),
    ];
    SOURCES
        .iter()
        .filter_map(|text| match parse(text) {
            Ok(theme) => Some(theme),
            Err(error) => {
                tracing_warn(&error);
                None
            }
        })
        .collect()
}

/// 主题解析失败时输出到 stderr（journal 可查），不中断其余主题
fn tracing_warn(message: &str) {
    eprintln!("AOS 主题：{message}");
}

/// 主题搜索目录
pub fn theme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("AOS_THEME_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    dirs.push(config_dir().join("themes"));
    dirs.push(PathBuf::from("/etc/aos/themes"));
    dirs.push(PathBuf::from("/usr/share/aos/themes"));
    dirs
}

/// `$XDG_CONFIG_HOME/aos`（默认 `~/.config/aos`）
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("aos")
}

/// 从磁盘加载同名主题：先用户目录，再系统目录
pub fn load_from_dirs(name: &str, dirs: &[PathBuf]) -> Option<ThemePackage> {
    for dir in dirs {
        let path = dir.join(format!("{name}.toml"));
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).ok()?;
        match parse(&text) {
            Ok(mut theme) => {
                theme.source = Some(path);
                return Some(theme);
            }
            Err(error) => {
                tracing_warn(&format!("{}: {error}", path.display()));
            }
        }
    }
    None
}

/// 加载主题；磁盘没有时回退到内置
pub fn load(name: &str) -> Option<ThemePackage> {
    if let Some(theme) = load_from_dirs(name, &theme_dirs()) {
        return Some(theme);
    }
    builtin().into_iter().find(|theme| theme.name == name)
}

/// 列出所有可用主题（用户/系统覆盖内置同名项）
pub fn installed() -> Vec<ThemePackage> {
    let mut themes: Vec<ThemePackage> = Vec::new();
    for dir in theme_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.to_string_lossy() == "toml")
            })
            .collect();
        paths.sort();
        for path in paths {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            match parse(&text) {
                Ok(mut theme) => {
                    theme.source = Some(path);
                    if let Some(slot) = themes.iter_mut().find(|item| item.name == theme.name) {
                        *slot = theme;
                    } else {
                        themes.push(theme);
                    }
                }
                Err(error) => tracing_warn(&format!("{}: {error}", path.display())),
            }
        }
    }
    for theme in builtin() {
        if !themes.iter().any(|item| item.name == theme.name) {
            themes.push(theme);
        }
    }
    themes.sort_by(|a, b| a.name.cmp(&b.name));
    themes
}

/// 当前主题名：`AOS_THEME` > `~/.config/aos/theme` > 默认
pub fn current_name() -> String {
    if let Ok(name) = std::env::var("AOS_THEME") {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    std::fs::read_to_string(config_dir().join("theme"))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| DEFAULT_THEME.to_string())
}

/// 持久化当前主题名；写入失败只返回错误，不 panic
pub fn set_current_name(name: &str) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("theme"), format!("{name}\n"))
}

/// 当前主题（磁盘优先，缺失回退内置，最终回退默认）
pub fn current() -> (String, ThemePackage) {
    let name = current_name();
    match load(&name) {
        Some(theme) => (name, theme),
        None => {
            let fallback = load(DEFAULT_THEME).unwrap_or_default();
            (fallback.name.clone(), fallback)
        }
    }
}

/// 生成 foot 配色文件内容
///
/// foot 已弃用 `[colors]`，这里把当前生效变体同时写入 `[colors-dark]` 与
/// `[colors-light]`，保证 foot 无论按哪种外观取色都与桌面一致。
pub fn foot_config(theme: &ThemePackage, dark: bool) -> String {
    let colors = if dark { &theme.dark } else { &theme.light };
    let mut out = String::new();
    out.push_str("# 由 aos-theme 生成：跟随 AOS 当前主题\n\n");
    out.push_str("[main]\n");
    out.push_str(&format!(
        "font={}:size={}\npad={}x{}\n\n",
        theme.mono,
        trim_number(theme.font_size),
        trim_number(theme.padding),
        trim_number(theme.padding)
    ));
    // 桌面稿的终端没有标题栏；服务端不提供装饰时让 foot 也不画 CSD
    out.push_str("[csd]\npreferred=none\n\n");
    write_foot_profile(&mut out, "colors-dark", colors, theme);
    write_foot_profile(&mut out, "colors-light", colors, theme);
    out
}

fn write_foot_profile(out: &mut String, name: &str, colors: &ThemeColors, theme: &ThemePackage) {
    let hex = |value: &str| value.trim_start_matches('#').to_string();
    out.push_str(&format!("[{name}]\n"));
    out.push_str(&format!("background={}\n", hex(&colors.bg)));
    out.push_str(&format!("foreground={}\n", hex(&colors.fg)));
    out.push_str(&format!("selection-foreground={}\n", hex(&colors.bg)));
    out.push_str(&format!("selection-background={}\n", hex(&colors.fg)));
    for index in 0..8 {
        out.push_str(&format!(
            "regular{index}={}\n",
            hex(&theme.terminal.ansi(index, &colors.fg))
        ));
    }
    for index in 0..8 {
        out.push_str(&format!(
            "bright{index}={}\n",
            hex(&theme.terminal.ansi(index + 8, &colors.accent))
        ));
    }
    out.push('\n');
}

fn trim_number(value: f32) -> String {
    if (value.fract()).abs() < f32::EPSILON {
        format!("{}", value as i32)
    } else {
        format!("{value}")
    }
}

/// 写入 `~/.config/foot/foot.ini`
pub fn apply_terminal(theme: &ThemePackage, dark: bool) -> std::io::Result<PathBuf> {
    let dir = config_home().join("foot");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("foot.ini");
    std::fs::write(&path, foot_config(theme, dark))?;
    Ok(path)
}

/// `$XDG_CONFIG_HOME`（默认 `~/.config`）
pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// 解析出的主题来源描述
pub fn origin(theme: &ThemePackage) -> String {
    theme
        .source
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "builtin".to_string())
}

/// 主题目录是否可写（供 CLI 提示）
pub fn user_theme_dir() -> PathBuf {
    config_dir().join("themes")
}

/// 判断路径是否位于某个主题目录内
pub fn is_theme_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.to_string_lossy() == "toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"
# 测试主题
name = "demo"
mono = "Test Mono"
font-size = 11
padding = 8

[dark]
bg = "#101010"
fg = "e0e0e0"
accent = "#00AABB"

[light]
bg = "#fafafa"
fg = "#202020"

[terminal]
regular0 = "#000000"
regular1 = "#cc0000"
bright7 = "#ffffff"
"##;

    #[test]
    fn parses_sample_theme() {
        let theme = parse(SAMPLE).expect("样例应能解析");
        assert_eq!(theme.name, "demo");
        assert_eq!(theme.mono, "Test Mono");
        assert_eq!(theme.font_size, 11.0);
        assert_eq!(theme.dark.bg, "#101010");
        // 不带 # 的颜色也会归一化
        assert_eq!(theme.dark.fg, "#e0e0e0");
        assert_eq!(theme.dark.accent, "#00aabb");
        // 未写的配色沿用默认值
        assert_eq!(theme.dark.border, ThemeColors::default().border);
        assert_eq!(theme.light.bg, "#fafafa");
        assert_eq!(theme.terminal.regular[1], "#cc0000");
        assert_eq!(theme.terminal.bright[7], "#ffffff");
        // 未写的 ANSI 色回落到前景色
        assert_eq!(theme.terminal.ansi(2, "#abcdef"), "#abcdef");
    }

    #[test]
    fn missing_variant_falls_back_to_the_other() {
        let text = "name = \"x\"\n[dark]\nbg = \"#000000\"\n";
        let theme = parse(text).unwrap();
        assert_eq!(theme.light.bg, "#000000");
    }

    #[test]
    fn invalid_color_is_rejected() {
        let text = "name = \"x\"\n[dark]\nbg = \"#12345\"\n";
        assert!(parse(text).is_err());
    }

    #[test]
    fn inline_comment_does_not_break_values() {
        let text = "name = \"x\" # 注释\n[dark]\nbg = \"#000000\" # 底色\n";
        let theme = parse(text).unwrap();
        assert_eq!(theme.name, "x");
        assert_eq!(theme.dark.bg, "#000000");
    }

    #[test]
    fn every_builtin_theme_parses_and_has_both_variants() {
        let themes = builtin();
        assert!(themes.len() >= 5, "内置主题应不少于 5 套");
        assert!(themes.iter().any(|theme| theme.name == DEFAULT_THEME));
        for theme in themes {
            assert!(!theme.name.is_empty());
            assert_ne!(theme.dark.bg, theme.light.bg, "{} 缺少明暗变体", theme.name);
        }
    }

    #[test]
    fn foot_config_uses_active_variant_for_both_profiles() {
        let theme = parse(SAMPLE).unwrap();
        let text = foot_config(&theme, false);
        assert!(text.contains("[colors-dark]"));
        assert!(text.contains("[colors-light]"));
        // 两段都写当前变体，foot 按任一外观取色都不会退回默认色
        assert_eq!(text.matches("background=fafafa").count(), 2);
        assert!(text.contains("regular1=cc0000"));
        // 不再输出 foot 已弃用的 [colors]
        assert!(!text.contains("\n[colors]\n"));
    }

    #[test]
    fn load_prefers_first_directory() {
        let dir = std::env::temp_dir().join(format!("aos-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = dir.join("a");
        let b = dir.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(
            a.join("demo.toml"),
            "name = \"demo\"\n[dark]\nbg = \"#111111\"\n",
        )
        .unwrap();
        std::fs::write(
            b.join("demo.toml"),
            "name = \"demo\"\n[dark]\nbg = \"#222222\"\n",
        )
        .unwrap();
        let theme = load_from_dirs("demo", &[a, b]).unwrap();
        assert_eq!(theme.dark.bg, "#111111");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
