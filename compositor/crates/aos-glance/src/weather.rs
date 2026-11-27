//! 天气：curl 拉取 Open-Meteo（无需 API Key），失败只影响天气块
//!
//! 不用 HTTP crate：离线构建无法新增依赖，镜像内已有 `curl`。
//! 地址与地名可分别用 `AOS_WEATHER_URL` / `AOS_WEATHER_PLACE` 覆盖。

use std::process::Command;
use std::sync::mpsc::Sender;

const DEFAULT_URL: &str = "https://api.open-meteo.com/v1/forecast?latitude=31.23&longitude=121.47&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min,weather_code&timezone=auto&forecast_days=4";

#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub temp: i32,
    pub feels: i32,
    pub humidity: u32,
    pub wind: u32,
    pub code: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    /// `YYYY-MM-DD`
    pub date: String,
    pub high: i32,
    pub low: i32,
    pub code: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub place: String,
    pub now: Now,
    pub days: Vec<Day>,
}

/// 面板显示的地名
pub fn place() -> String {
    std::env::var("AOS_WEATHER_PLACE").unwrap_or_else(|_| "SHANGHAI".to_string())
}

/// 后台拉取，结果经 channel 回传，不阻塞 Tick
pub fn spawn(tx: Sender<Result<Report, String>>) {
    std::thread::spawn(move || {
        let _ = tx.send(fetch());
    });
}

pub fn fetch() -> Result<Report, String> {
    let url = std::env::var("AOS_WEATHER_URL").unwrap_or_else(|_| DEFAULT_URL.to_string());
    let output = Command::new("curl")
        .args(["-fsS", "--max-time", "6", &url])
        .output()
        .map_err(|error| format!("curl: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("HTTP {}", output.status)
        } else {
            detail
        });
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// 解析 Open-Meteo 的 `current` + `daily` 结构
pub fn parse(text: &str) -> Result<Report, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("JSON: {error}"))?;
    let current = root
        .get("current")
        .ok_or_else(|| "缺少 current".to_string())?;
    let number =
        |value: &serde_json::Value, key: &str| value.get(key).and_then(serde_json::Value::as_f64);

    let temp = number(current, "temperature_2m").ok_or_else(|| "缺少温度".to_string())?;
    let now = Now {
        temp: temp.round() as i32,
        feels: number(current, "apparent_temperature")
            .unwrap_or(temp)
            .round() as i32,
        humidity: number(current, "relative_humidity_2m").unwrap_or(0.0) as u32,
        wind: number(current, "wind_speed_10m").unwrap_or(0.0).round() as u32,
        code: number(current, "weather_code").unwrap_or(0.0) as u32,
    };

    let mut days = Vec::new();
    if let Some(daily) = root.get("daily") {
        let times = daily.get("time").and_then(|value| value.as_array());
        let highs = daily
            .get("temperature_2m_max")
            .and_then(|value| value.as_array());
        let lows = daily
            .get("temperature_2m_min")
            .and_then(|value| value.as_array());
        let codes = daily.get("weather_code").and_then(|value| value.as_array());
        if let (Some(times), Some(highs), Some(lows), Some(codes)) = (times, highs, lows, codes) {
            let count = times
                .len()
                .min(highs.len())
                .min(lows.len())
                .min(codes.len())
                .min(4);
            for index in 0..count {
                days.push(Day {
                    date: times[index].as_str().unwrap_or_default().to_string(),
                    high: highs[index].as_f64().unwrap_or(0.0).round() as i32,
                    low: lows[index].as_f64().unwrap_or(0.0).round() as i32,
                    code: codes[index].as_f64().unwrap_or(0.0) as u32,
                });
            }
        }
    }

    Ok(Report {
        place: place(),
        now,
        days,
    })
}

/// WMO 天气码 → (ASCII 标签, 中文, 英文)
///
/// 用 ASCII 而不是 Unicode 天气符号，避免等宽字体缺字形。
pub fn describe(code: u32) -> (&'static str, &'static str, &'static str) {
    match code {
        0 => ("SUN", "晴", "CLEAR"),
        1 | 2 => ("PTLY", "局部多云", "PARTLY CLOUDY"),
        3 => ("CLOUD", "阴", "OVERCAST"),
        45 | 48 => ("FOG", "雾", "FOG"),
        51 | 53 | 55 | 56 | 57 => ("RAIN", "毛毛雨", "DRIZZLE"),
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => ("RAIN", "雨", "RAIN"),
        71 | 73 | 75 | 77 | 85 | 86 => ("SNOW", "雪", "SNOW"),
        95 | 96 | 99 => ("STORM", "雷暴", "STORM"),
        _ => ("N/A", "未知", "N/A"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "current": {
            "temperature_2m": 18.4,
            "relative_humidity_2m": 62.0,
            "apparent_temperature": 17.2,
            "weather_code": 3,
            "wind_speed_10m": 9.6
        },
        "daily": {
            "time": ["2026-11-18", "2026-11-19"],
            "temperature_2m_max": [20.1, 19.2],
            "temperature_2m_min": [12.4, 11.0],
            "weather_code": [3, 61]
        }
    }"#;

    #[test]
    fn parses_open_meteo() {
        let report = parse(SAMPLE).unwrap();
        assert_eq!(report.now.temp, 18);
        assert_eq!(report.now.feels, 17);
        assert_eq!(report.now.humidity, 62);
        assert_eq!(report.now.wind, 10);
        assert_eq!(report.days.len(), 2);
        assert_eq!(report.days[0].high, 20);
        assert_eq!(report.days[1].low, 11);
        assert_eq!(report.days[1].code, 61);
    }

    #[test]
    fn rejects_missing_current() {
        assert!(parse(r#"{"daily":{}}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn describes_codes() {
        assert_eq!(describe(0).0, "SUN");
        assert_eq!(describe(3).0, "CLOUD");
        assert_eq!(describe(61).0, "RAIN");
        assert_eq!(describe(75).0, "SNOW");
        assert_eq!(describe(95).0, "STORM");
        assert_eq!(describe(999).0, "N/A");
    }
}
