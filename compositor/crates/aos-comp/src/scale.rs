//! 输出缩放策略
//!
//! 以前所有输出都按 1.0 缩放渲染，在 2160×1440 / 2560×1600 这类高 DPI 面板上
//! 逻辑像素等于物理像素，界面字号与光标都只有物理尺寸的几分之一，肉眼几乎看不见。
//! 这里按面板物理尺寸算出每英寸像素数，选择整数缩放倍数交给合成器与客户端。
//!
//! 优先级：环境变量 `AOS_SCALE`，然后用户配置 `~/.config/aos/display.conf`，
//! 再是系统配置 `/etc/aos/display.conf`，都没有时按 DPI 自动判断。
//! 配置写法为 `scale = auto | 1 | 2 | 3`，另可用 `mode = mirror | extend` 选拓扑。

use std::path::{Path, PathBuf};

use tracing::{info, warn};

/// 缩放键名
const KEY: &str = "scale";

/// 拓扑键名
const MODE_KEY: &str = "mode";

/// 多屏工作方式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// 第二屏整屏镜像主屏（默认）
    #[default]
    Mirror,
    /// 每块屏各自显示一块虚拟桌面
    Extend,
}

/// 读取显示拓扑，默认镜像
///
/// 配置文件里没有 `mode` 键或取值非法时回退 [`DisplayMode::Mirror`]：
/// 外接屏的第一诉求是「和主屏看到同一份桌面」，扩展模式需要用户显式选择。
pub fn load_mode() -> DisplayMode {
    for path in config_paths() {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(mode) = parse_mode(&text) {
            info!(?mode, "显示拓扑");
            return mode;
        }
    }
    DisplayMode::Mirror
}

/// 用户配置优先于系统配置
fn config_paths() -> Vec<PathBuf> {
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
        .map(|dir| dir.join("aos/display.conf"));
    user.into_iter()
        .chain(std::iter::once(PathBuf::from("/etc/aos/display.conf")))
        .collect()
}

/// 计算输出缩放倍数（始终为整数，避免后端缓冲按分数缩放）
pub fn detect(px: (u32, u32), mm: (u32, u32)) -> f64 {
    if let Some(scale) = from_env() {
        return log_scale(scale, "环境变量 AOS_SCALE");
    }
    if let Some(scale) = from_config() {
        return log_scale(scale, "display.conf");
    }
    let scale = auto(px, mm);
    log_scale(scale, "DPI 自动判断")
}

/// 逻辑尺寸 = 物理像素 / 缩放
pub fn logical(px: u32, scale: f64) -> i32 {
    ((px as f64) / scale.max(1.0)).round().max(1.0) as i32
}

fn log_scale(scale: f64, source: &str) -> f64 {
    info!(scale, source, "输出缩放");
    scale
}

/// 环境变量覆盖
fn from_env() -> Option<f64> {
    parse_scale(&std::env::var("AOS_SCALE").ok()?)
}

/// 配置文件覆盖：用户配置优先于系统配置
fn from_config() -> Option<f64> {
    for path in config_paths() {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(scale) = parse_file(&text) {
            return Some(scale);
        }
    }
    None
}

/// 从简单的 `key = value` 配置里取显示拓扑
fn parse_mode(text: &str) -> Option<DisplayMode> {
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != MODE_KEY {
            continue;
        }
        return match value.trim() {
            "mirror" => Some(DisplayMode::Mirror),
            "extend" => Some(DisplayMode::Extend),
            other => {
                warn!(value = other, "未知显示拓扑（mirror / extend），已忽略");
                None
            }
        };
    }
    None
}

/// 从简单的 `key = value` 配置里取缩放值
fn parse_file(text: &str) -> Option<f64> {
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != KEY {
            continue;
        }
        match value.trim() {
            "auto" | "0" | "" => return None,
            other => {
                if let Some(scale) = parse_scale(other) {
                    return Some(scale);
                }
            }
        }
    }
    None
}

/// 只接受 1、2、3 三档整数缩放
fn parse_scale(value: &str) -> Option<f64> {
    let parsed: f64 = value.trim().parse().ok()?;
    if (1.0..=3.0).contains(&parsed) {
        Some(parsed.round())
    } else {
        warn!(value, "缩放倍数超出范围（1–3），已忽略");
        None
    }
}

/// 按逻辑宽度选档；面板尺寸可信且 DPI 更高时再升一档
///
/// 不能只靠 EDID 物理尺寸：simpledrm 之类的虚拟输出会随手填一个尺寸，
/// 算出的 DPI 明显偏低，高 DPI 面板会被误判成 1 倍（字小到看不清）。
fn auto(px: (u32, u32), mm: (u32, u32)) -> f64 {
    let (width, height) = px;
    let mut scale: f64 = match width {
        0..=2199 => 1.0,
        2200..=3199 => 2.0,
        _ => 3.0,
    };
    if let Some(dpi) = dpi(px, mm) {
        if dpi >= 260.0 && scale < 3.0 {
            scale += 1.0;
        }
    }
    // 缩放后逻辑分辨率不宜低于 1024×640，否则窗口装不下
    let limit = ((width / 1024).min(height / 640)).max(1) as f64;
    scale.min(limit).max(1.0)
}

/// 面板对角 DPI
fn dpi(px: (u32, u32), mm: (u32, u32)) -> Option<f64> {
    // 1 mm 以下的填报一律视为无效
    if mm.0 < 20 || mm.1 < 20 {
        return None;
    }
    let pixels = ((px.0 as f64).powi(2) + (px.1 as f64).powi(2)).sqrt();
    let inches = ((mm.0 as f64).powi(2) + (mm.1 as f64).powi(2)).sqrt() / 25.4;
    if inches <= 0.0 {
        return None;
    }
    Some(pixels / inches)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 14 英寸 2560×1600（约 302×189mm）：约 215 DPI，应取 2 倍
    #[test]
    fn high_dpi_panel_uses_2x() {
        assert_eq!(auto((2560, 1600), (302, 189)), 2.0);
    }

    /// 24 英寸 1920×1080（约 531×299mm）：约 92 DPI，保持 1 倍
    #[test]
    fn standard_panel_uses_1x() {
        assert_eq!(auto((1920, 1080), (531, 299)), 1.0);
    }

    /// 面板未上报物理尺寸时按分辨率判断
    #[test]
    fn missing_mm_falls_back_to_resolution() {
        assert_eq!(auto((2560, 1600), (0, 0)), 2.0);
        assert_eq!(auto((1366, 768), (0, 0)), 1.0);
    }

    /// 缩放不能把逻辑分辨率压到 1024×640 以下
    #[test]
    fn scale_is_capped_by_logical_size() {
        assert_eq!(auto((1280, 800), (0, 0)), 1.0);
    }

    #[test]
    fn parse_config() {
        assert_eq!(parse_file("scale = 2\n"), Some(2.0));
        assert_eq!(parse_file("# scale = 2\nscale=3 # 三倍\n"), Some(3.0));
        assert_eq!(parse_file("scale = auto\n"), None);
        assert_eq!(parse_file("other = 2\n"), None);
    }

    #[test]
    fn parse_display_mode() {
        assert_eq!(parse_mode("mode = mirror\n"), Some(DisplayMode::Mirror));
        assert_eq!(parse_mode("mode=extend # 扩展\n"), Some(DisplayMode::Extend));
        assert_eq!(parse_mode("scale = 2\n"), None);
        assert_eq!(parse_mode("mode = clone\n"), None);
    }

    /// 缺省配置（没有 mode 键）按镜像处理
    #[test]
    fn default_mode_is_mirror() {
        assert_eq!(DisplayMode::default(), DisplayMode::Mirror);
    }
}
