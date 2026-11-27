//! 本地算力采样（观测栏「本地 GPU」卡片）
//!
//! 优先读 NVIDIA（`nvidia-smi`），其次 AMD（`/sys/class/drm/card*/device`）。
//! 虚拟机里两者通常都没有，这时回落到 CPU 占用与内存比例，卡片标题改叫
//! 「本地算力」，避免把 CPU 数字冒充 GPU。

use std::fs;
use std::path::PathBuf;
use std::process::Command;

pub struct GpuSample {
    pub available: bool,
    /// 0..1
    pub percent: f32,
    pub temp_c: Option<i32>,
    pub power_w: Option<i32>,
    /// 字节
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
}

pub struct Sampler;

impl Sampler {
    pub fn new() -> Self {
        Self
    }

    pub fn sample(&mut self, cpu_usage: f32) -> GpuSample {
        if let Some(sample) = nvidia() {
            return sample;
        }
        // AMD 计算负载下 sysfs 的 gpu_busy_percent 常为 0，优先用 rocm-smi
        if let Some(sample) = rocm() {
            return sample;
        }
        if let Some(sample) = amdgpu() {
            return sample;
        }
        GpuSample {
            available: false,
            percent: cpu_usage,
            temp_c: None,
            power_w: None,
            mem_used: None,
            mem_total: None,
        }
    }
}

fn nvidia() -> Option<GpuSample> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=utilization.gpu,temperature.gpu,power.draw,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    if parts.len() < 5 {
        return None;
    }
    let number = |index: usize| parts[index].parse::<f32>().ok();
    Some(GpuSample {
        available: true,
        percent: number(0).unwrap_or(0.0) / 100.0,
        temp_c: number(1).map(|value| value as i32),
        power_w: number(2).map(|value| value as i32),
        mem_used: number(3).map(|value| (value * 1024.0 * 1024.0) as u64),
        mem_total: number(4).map(|value| (value * 1024.0 * 1024.0) as u64),
    })
}

fn rocm() -> Option<GpuSample> {
    let output = Command::new("rocm-smi")
        .args(["--json", "--showuse", "--showpower", "--showtemp"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_rocm(&String::from_utf8_lossy(&output.stdout))
}

/// 解析 `rocm-smi --json`：取占用最高的一张卡
fn parse_rocm(text: &str) -> Option<GpuSample> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let cards = root.as_object()?;
    let mut best: Option<GpuSample> = None;
    for card in cards.values() {
        let percent = card
            .get("GPU use (%)")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.trim().parse::<f32>().ok())
            .unwrap_or(0.0)
            / 100.0;
        let sample = GpuSample {
            available: true,
            percent: percent.clamp(0.0, 1.0),
            temp_c: card
                .get("Temperature (Sensor edge) (C)")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| value.trim().parse::<f32>().ok())
                .map(|value| value as i32),
            power_w: card
                .get("Current Socket Graphics Package Power (W)")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| value.trim().parse::<f32>().ok())
                .map(|value| value as i32),
            mem_used: None,
            mem_total: None,
        };
        if best
            .as_ref()
            .is_none_or(|current| sample.percent > current.percent)
        {
            best = Some(sample);
        }
    }
    best
}

fn amdgpu() -> Option<GpuSample> {
    let devices = fs::read_dir("/sys/class/drm").ok()?;
    for entry in devices.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device = entry.path().join("device");
        let percent = read_number(&device.join("gpu_busy_percent"));
        let used = read_number(&device.join("mem_info_vram_used"));
        let total = read_number(&device.join("mem_info_vram_total"));
        if percent.is_none() && used.is_none() {
            continue;
        }
        let mut temp_c = None;
        let mut power_w = None;
        if let Ok(hwmons) = fs::read_dir(device.join("hwmon")) {
            for hwmon in hwmons.flatten() {
                if temp_c.is_none() {
                    temp_c = read_number(&hwmon.path().join("temp1_input"))
                        .map(|value| (value / 1000.0) as i32);
                }
                if power_w.is_none() {
                    power_w = read_number(&hwmon.path().join("power1_average"))
                        .map(|value| (value / 1_000_000.0) as i32);
                }
            }
        }
        return Some(GpuSample {
            available: true,
            percent: ((percent.unwrap_or(0.0) / 100.0) as f32).clamp(0.0, 1.0),
            temp_c,
            power_w,
            mem_used: used.map(|value| value as u64),
            mem_total: total.map(|value| value as u64),
        });
    }
    None
}

fn read_number(path: &PathBuf) -> Option<f64> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::parse_rocm;

    #[test]
    fn parse_rocm_picks_busiest_card() {
        let text = r#"{"card0":{"GPU use (%)":"0","Temperature (Sensor edge) (C)":"29.0","Current Socket Graphics Package Power (W)":"18.0"},"card1":{"GPU use (%)":"99","Temperature (Sensor edge) (C)":"42.0","Current Socket Graphics Package Power (W)":"193.0"}}"#;
        let sample = parse_rocm(text).expect("应识别出显卡");
        assert!(sample.available);
        assert!((sample.percent - 0.99).abs() < 0.001);
        assert_eq!(sample.temp_c, Some(42));
        assert_eq!(sample.power_w, Some(193));
    }

    #[test]
    fn parse_rocm_ignores_invalid_output() {
        assert!(parse_rocm("not json").is_none());
        assert!(parse_rocm("{}").is_none());
    }

    /// 硬件冒烟：有 AMD GPU 与 rocm-smi 的机器上手动运行
    #[test]
    #[ignore = "需要本机 GPU 与 rocm-smi"]
    fn probe_local_gpu() {
        let mut sampler = super::Sampler::new();
        let sample = sampler.sample(0.0);
        println!(
            "available={} percent={:.2} temp={:?} power={:?}",
            sample.available, sample.percent, sample.temp_c, sample.power_w
        );
    }
}
