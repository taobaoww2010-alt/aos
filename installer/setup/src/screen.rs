//! 屏幕分辨率探测与 DPI 缩放判定（spec §3-E：像素宽度主判据）。
//! 纯函数部分跨平台可单测；/sys 读取部分仅 Linux 编译。

/// 像素宽度主判据（spec §3-E）：≥3200 → 3x，≥2200 → 2x，否则 1x。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Linux 下由 apply_scale_factor 调用
pub fn scale_for_width(px_width: u32) -> f32 {
    if px_width >= 3200 {
        3.0
    } else if px_width >= 2200 {
        2.0
    } else {
        1.0
    }
}

/// 解析 DRM/fbdev 模式串："U:1024x768p-60" / "1024x768" → (1024, 768)
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Linux 下由 screen_size 调用
pub fn parse_mode(text: &str) -> Option<(u32, u32)> {
    let text = text.trim().trim_start_matches(|c: char| c == 'U' || c == ':');
    let (w, h) = text.split_once('x')?;
    let h: String = h.chars().take_while(|c| c.is_ascii_digit()).collect();
    let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) else {
        return None;
    };
    if w < 640 || h < 480 {
        return None;
    }
    Some((w, h))
}

/// 当前屏幕尺寸（Linux：帧缓冲模式最准，纯 KMS 时退回 connector modes 首选）。
/// v1 教训：只读 connector modes 会拿到「支持的最大模式」，QEMU/外接屏下界面被放大裁掉。
#[cfg(target_os = "linux")]
pub fn screen_size() -> Option<(u32, u32)> {
    if let Ok(text) = std::fs::read_to_string("/sys/class/graphics/fb0/modes") {
        if let Some(size) = text.lines().find_map(parse_mode) {
            return Some(size);
        }
    }
    if let Ok(text) = std::fs::read_to_string("/sys/class/graphics/fb0/virtual_size") {
        if let Some((w, h)) = text.trim().split_once(',') {
            if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
                if w >= 640 && h >= 480 {
                    return Some((w, h));
                }
            }
        }
    }
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    for entry in entries.flatten() {
        if let Ok(text) = std::fs::read_to_string(entry.path().join("modes")) {
            if let Some(size) = text.lines().find_map(parse_mode) {
                return Some(size);
            }
        }
    }
    None
}

/// 设置 SLINT_SCALE_FACTOR（已显式指定则尊重用户值）。
#[cfg(target_os = "linux")]
pub fn apply_scale_factor() -> f32 {
    if let Ok(v) = std::env::var("SLINT_SCALE_FACTOR") {
        if v.trim().parse::<f32>().is_ok_and(|f| f > 0.0) {
            return v.trim().parse().unwrap();
        }
    }
    let (w, _h) = screen_size().unwrap_or((1024, 768));
    let scale = scale_for_width(w);
    std::env::set_var("SLINT_SCALE_FACTOR", format!("{scale:.3}"));
    scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_width_thresholds() {
        assert_eq!(scale_for_width(1920), 1.0);
        assert_eq!(scale_for_width(2199), 1.0);
        assert_eq!(scale_for_width(2200), 2.0);
        assert_eq!(scale_for_width(2560), 2.0);
        assert_eq!(scale_for_width(3199), 2.0);
        assert_eq!(scale_for_width(3200), 3.0);
        assert_eq!(scale_for_width(3840), 3.0);
    }

    #[test]
    fn mode_parsing() {
        assert_eq!(parse_mode("U:1024x768p-60"), Some((1024, 768)));
        assert_eq!(parse_mode("3840x2160"), Some((3840, 2160)));
        assert_eq!(parse_mode("640x480i"), Some((640, 480)));
        assert_eq!(parse_mode("320x200"), None); // 过小不可用
        assert_eq!(parse_mode("garbage"), None);
    }
}
