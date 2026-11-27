//! 输出缩放策略
//!
//! 以前所有输出都按 1.0 缩放渲染，在 2160×1440 / 2560×1600 这类高 DPI 面板上
//! 逻辑像素等于物理像素，界面字号与光标都只有物理尺寸的几分之一，肉眼几乎看不见。
//! 这里按面板物理尺寸算出每英寸像素数，选择整数缩放倍数交给合成器与客户端。
//!
//! 优先级：环境变量 `AOS_SCALE` > 用户配置 `~/.config/aos/display.conf`
//! > 系统配置 `/etc/aos/display.conf` > 按 DPI 自动判断。
//! 配置写法为 `scale = auto | 1 | 2 | 3`。

use std::path::Path;

use tracing::{info, warn};

/// 配置键名
const KEY: &str = "scale";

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
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
        .map(|dir| dir.join("aos/display.conf"));
    let candidates = user
        .into_iter()
        .chain(std::iter::once(std::path::PathBuf::from("/etc/aos/display.conf")));
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(scale) = parse_file(&text) {
            return Some(scale);
        }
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

/// 按物理尺寸算 DPI 选档；面板未上报尺寸时退回分辨率判断
fn auto(px: (u32, u32), mm: (u32, u32)) -> f64 {
    let (width, height) = px;
    let scale: f64 = match dpi(px, mm) {
        Some(dpi) => match dpi {
            dpi if dpi >= 260.0 => 3.0,
            dpi if dpi >= 170.0 => 2.0,
            _ => 1.0,
        },
        None => {
            // 很多面板在 EDID 里填 0，按像素总量粗判：2K 及以上视为高 DPI
            if width as u64 * height as u64 >= 2_900_000 {
                2.0
            } else {
                1.0
            }
        }
    };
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
}
