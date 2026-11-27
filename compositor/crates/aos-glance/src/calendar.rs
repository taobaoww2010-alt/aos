//! 月视图：固定 6×7 网格，周一为首日

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// 网格中的一个日期格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub day: u32,
    /// 是否属于当前月；前后的补位日期为 false
    pub in_month: bool,
    pub today: bool,
    pub weekend: bool,
}

pub const WEEKS: usize = 6;
pub const DAYS: usize = 7;

/// 生成 42 个日期格，起始于当月 1 日所在周的周一
pub fn grid(year: i32, month: u32, today: NaiveDate) -> Vec<Cell> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let lead = first.weekday().num_days_from_monday() as i64;
    let start = first - Duration::days(lead);
    (0..(WEEKS * DAYS) as i64)
        .map(|offset| {
            let date = start + Duration::days(offset);
            Cell {
                day: date.day(),
                in_month: date.year() == year && date.month() == month,
                today: date == today,
                weekend: matches!(date.weekday(), Weekday::Sat | Weekday::Sun),
            }
        })
        .collect()
}

/// 翻月，跨年自动进位
pub fn shift(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    (total.div_euclid(12), (total.rem_euclid(12) + 1) as u32)
}

const MONTHS_EN: [&str; 12] = [
    "JANUARY",
    "FEBRUARY",
    "MARCH",
    "APRIL",
    "MAY",
    "JUNE",
    "JULY",
    "AUGUST",
    "SEPTEMBER",
    "OCTOBER",
    "NOVEMBER",
    "DECEMBER",
];

const WEEKDAYS_ZH: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
const WEEKDAYS_EN: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

pub fn month_label(year: i32, month: u32, en: bool) -> String {
    if en {
        let index = (month as usize).saturating_sub(1).min(11);
        format!("{} {}", MONTHS_EN[index], year)
    } else {
        format!("{year} 年 {month} 月")
    }
}

pub fn weekdays(en: bool) -> Vec<String> {
    let names = if en { WEEKDAYS_EN } else { WEEKDAYS_ZH };
    names.iter().map(|name| (*name).to_string()).collect()
}

/// 周一 = 0 … 周日 = 6
pub fn weekday_label(index: u32, en: bool) -> &'static str {
    const ZH: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
    const EN: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
    let names = if en { EN } else { ZH };
    names[(index as usize).min(6)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn november_2026_grid() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
        let cells = grid(2026, 11, today);
        assert_eq!(cells.len(), 42);
        // 2026-11-01 是周日，网格从 10-26（周一）开始
        assert_eq!(cells[0].day, 26);
        assert!(!cells[0].in_month);
        assert_eq!(cells[6].day, 1);
        assert!(cells[6].in_month);
        assert!(cells.iter().any(|cell| cell.today && cell.day == 18));
        assert!(cells[6].weekend);
    }

    #[test]
    fn shift_crosses_year() {
        assert_eq!(shift(2026, 1, -1), (2025, 12));
        assert_eq!(shift(2026, 12, 1), (2027, 1));
        assert_eq!(shift(2026, 11, 3), (2027, 2));
        assert_eq!(shift(2026, 3, -14), (2025, 1));
    }

    #[test]
    fn labels_follow_language() {
        assert_eq!(month_label(2026, 11, false), "2026 年 11 月");
        assert_eq!(month_label(2026, 11, true), "NOVEMBER 2026");
        assert_eq!(weekdays(false)[0], "一");
        assert_eq!(weekdays(true)[6], "SU");
        assert_eq!(weekday_label(0, true), "MON");
    }
}
