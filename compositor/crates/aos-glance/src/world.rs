//! 世界时钟：按系统时区数据库换算城市本地时间
//!
//! 不引入 `chrono-tz`（离线构建无法新增依赖）：`/usr/share/zoneinfo` 存在时
//! 临时切换进程的 `TZ` 并调用 `libc::localtime_r`，读取后立即还原。切换过程由
//! 互斥锁串行化，且只在 UI 线程调用，因此不会与其它线程的时间读取交错。
//! tzdata 缺失时退回固定偏移，界面不报错。

use std::ffi::CString;
use std::path::Path;
use std::sync::Mutex;

use chrono::{Datelike, Timelike};

// glibc 的 tzset 未在 libc crate 中导出，直接声明
extern "C" {
    fn tzset();
}

/// 一个城市
pub struct City {
    pub zh: &'static str,
    pub en: &'static str,
    /// IANA 时区名
    pub tz: &'static str,
    /// 无 tzdata 时的固定偏移（小时）
    pub offset: i32,
}

/// 七城：覆盖本地、东亚、欧洲与美东 / 美西
pub const CITIES: &[City] = &[
    City {
        zh: "上海",
        en: "SHANGHAI",
        tz: "Asia/Shanghai",
        offset: 8,
    },
    City {
        zh: "东京",
        en: "TOKYO",
        tz: "Asia/Tokyo",
        offset: 9,
    },
    City {
        zh: "新加坡",
        en: "SINGAPORE",
        tz: "Asia/Singapore",
        offset: 8,
    },
    City {
        zh: "柏林",
        en: "BERLIN",
        tz: "Europe/Berlin",
        offset: 1,
    },
    City {
        zh: "伦敦",
        en: "LONDON",
        tz: "Europe/London",
        offset: 0,
    },
    City {
        zh: "纽约",
        en: "NEW YORK",
        tz: "America/New_York",
        offset: -5,
    },
    City {
        zh: "洛杉矶",
        en: "LOS ANGELES",
        tz: "America/Los_Angeles",
        offset: -8,
    },
];

const TZ_ENV: &[u8] = b"TZ\0";

/// `setenv` / `tzset` 会改进程全局环境，必须串行
static TZ_LOCK: Mutex<()> = Mutex::new(());

/// 一个时刻的本地字段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 = 周一 … 6 = 周日
    pub weekday: u32,
    /// 相对 UTC 的偏移（秒，含夏令时）
    pub utc_offset: i32,
}

/// 本机当前时间
pub fn local_now() -> Clock {
    let now = chrono::Local::now();
    Clock {
        year: now.year(),
        month: now.month(),
        day: now.day(),
        hour: now.hour(),
        minute: now.minute(),
        second: now.second(),
        weekday: now.weekday().num_days_from_monday(),
        utc_offset: now.offset().local_minus_utc(),
    }
}

/// 城市当前时间
pub fn city_now(city: &City) -> Clock {
    if Path::new("/usr/share/zoneinfo/Asia/Shanghai").exists() {
        if let Some(clock) = with_zone(city.tz) {
            return clock;
        }
    }
    fixed_offset(city.offset)
}

/// 临时切换 `TZ` 读取时间；无论成功与否都还原原值
fn with_zone(tz: &str) -> Option<Clock> {
    let _guard = TZ_LOCK.lock().ok()?;
    let previous = std::env::var_os("TZ");
    let name = CString::new(tz).ok()?;
    unsafe {
        libc::setenv(TZ_ENV.as_ptr().cast(), name.as_ptr(), 1);
        tzset();
    }

    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let ok = unsafe { libc::localtime_r(&now, &mut tm) };
    let result = if ok.is_null() {
        None
    } else {
        Some(clock_from_tm(&tm))
    };

    let restore = previous
        .as_ref()
        .and_then(|value| CString::new(value.to_string_lossy().as_bytes()).ok());
    unsafe {
        match restore {
            Some(value) => {
                libc::setenv(TZ_ENV.as_ptr().cast(), value.as_ptr(), 1);
            }
            None => {
                libc::unsetenv(TZ_ENV.as_ptr().cast());
            }
        }
        tzset();
    }
    result
}

fn clock_from_tm(tm: &libc::tm) -> Clock {
    Clock {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1).clamp(1, 12) as u32,
        day: tm.tm_mday.clamp(1, 31) as u32,
        hour: tm.tm_hour.clamp(0, 23) as u32,
        minute: tm.tm_min.clamp(0, 59) as u32,
        second: tm.tm_sec.clamp(0, 60) as u32,
        // tm_wday：0 = 周日，换算成 0 = 周一
        weekday: (tm.tm_wday + 6).rem_euclid(7) as u32,
        utc_offset: tm.tm_gmtoff as i32,
    }
}

/// 无 tzdata 时的回退：UTC + 固定小时数
fn fixed_offset(hours: i32) -> Clock {
    let now = chrono::Utc::now() + chrono::Duration::hours(hours as i64);
    Clock {
        year: now.year(),
        month: now.month(),
        day: now.day(),
        hour: now.hour(),
        minute: now.minute(),
        second: now.second(),
        weekday: now.weekday().num_days_from_monday(),
        utc_offset: hours * 3600,
    }
}

/// 相对本地日期的天数差：+1 表示城市已在明天
pub fn day_delta(city: &Clock, local: &Clock) -> i64 {
    let city = chrono::NaiveDate::from_ymd_opt(city.year, city.month, city.day);
    let local = chrono::NaiveDate::from_ymd_opt(local.year, local.month, local.day);
    match (city, local) {
        (Some(city), Some(local)) => city.signed_duration_since(local).num_days(),
        _ => 0,
    }
}

/// `UTC+8` / `UTC+5:30` / `UTC-5`
pub fn offset_label(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let abs = seconds.abs();
    let hours = abs / 3600;
    let minutes = (abs % 3600) / 60;
    if minutes == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{minutes:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32) -> Clock {
        Clock {
            year,
            month,
            day,
            hour: 12,
            minute: 0,
            second: 0,
            weekday: 0,
            utc_offset: 0,
        }
    }

    #[test]
    fn offset_labels() {
        assert_eq!(offset_label(8 * 3600), "UTC+8");
        assert_eq!(offset_label(5 * 3600 + 30 * 60), "UTC+5:30");
        assert_eq!(offset_label(-5 * 3600), "UTC-5");
        assert_eq!(offset_label(0), "UTC+0");
    }

    #[test]
    fn day_delta_across_dates() {
        assert_eq!(day_delta(&at(2026, 11, 19), &at(2026, 11, 18)), 1);
        assert_eq!(day_delta(&at(2026, 11, 17), &at(2026, 11, 18)), -1);
        assert_eq!(day_delta(&at(2026, 11, 18), &at(2026, 11, 18)), 0);
    }

    #[test]
    fn cities_are_sane() {
        for city in CITIES {
            let clock = city_now(city);
            assert!(clock.hour < 24);
            assert!((1..=12).contains(&clock.month));
            assert!((-12 * 3600..=14 * 3600).contains(&clock.utc_offset));
        }
    }
}
