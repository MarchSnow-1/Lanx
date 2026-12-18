//! UTC 日期算法：按 `YYYY-MM-DD` 解析、格式化、平移与计算天数，全程使用整数且不 panic
//! 日期按前推格里历（proleptic Gregorian）处理，支持 0000 到 9999 年
//!
//! UTC date arithmetic that parses, formats, shifts and measures `YYYY-MM-DD` days with integers and without panicking
//! Dates follow the proleptic Gregorian calendar and cover the years 0000 to 9999

/// 一天的秒数
/// Seconds in one day
pub const SECONDS_PER_DAY: u64 = 86_400;

/// 一天的毫秒数
/// Milliseconds in one day
pub const MILLIS_PER_DAY: u64 = SECONDS_PER_DAY * 1000;

/// 判断年份是否为闰年
/// Check whether a year is a leap year
fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// 返回某年某月的天数，月份非法时返回 0
/// Return the number of days of a month, or 0 for an invalid month
fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 把公历日期换算为距 1970-01-01 的天数，负值表示更早的日期
/// Convert a civil date into days since 1970-01-01, where negative values are earlier dates
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let month = i64::from(month);
    let day = i64::from(day);
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 把距 1970-01-01 的天数换算回公历日期
/// Convert days since 1970-01-01 back into a civil date
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

/// 解析 `YYYY-MM-DD` 为距 1970-01-01 的天数，格式或日期不真实时返回 None
/// Parse `YYYY-MM-DD` into days since 1970-01-01, returning None for a malformed or unreal date
pub fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = i64::from(parse_digits(&bytes[0..4])?);
    let month = parse_digits(&bytes[5..7])?;
    let day = parse_digits(&bytes[8..10])?;
    if !(1..=12).contains(&month) {
        return None;
    }
    if day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// 解析一段纯数字，空串或含非数字时返回 None
/// Parse a run of digits, returning None when it is empty or contains a non-digit
fn parse_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

/// 把距 1970-01-01 的天数格式化为 `YYYY-MM-DD`，超出 0000 到 9999 年时夹到边界
/// Format days since 1970-01-01 as `YYYY-MM-DD`, clamping to the 0000 to 9999 year bounds
pub fn format_day(days: i64) -> String {
    let minimum = days_from_civil(0, 1, 1);
    let maximum = days_from_civil(9999, 12, 31);
    let clamped = if days < minimum {
        minimum
    } else if days > maximum {
        maximum
    } else {
        days
    };
    let (year, month, day) = civil_from_days(clamped);
    format!("{year:04}-{month:02}-{day:02}")
}

/// 把 Unix 毫秒时间戳换算为 UTC 日期
/// Convert a Unix millisecond timestamp into a UTC date
pub fn utc_day(now_ms: u64) -> String {
    let days = i64::try_from(now_ms / MILLIS_PER_DAY).unwrap_or(i64::MAX);
    format_day(days)
}

/// 把日期平移若干天，输入非法时返回 None
/// Shift a date by a number of days, returning None for invalid input
pub fn shift_day(text: &str, delta: i64) -> Option<String> {
    let days = parse_day(text)?;
    Some(format_day(days.saturating_add(delta)))
}

/// 计算包含首尾两天的跨度天数，输入非法或起点晚于终点时返回 None
/// Count the days spanned including both ends, returning None for invalid input or a start after the end
pub fn inclusive_days(from: &str, to: &str) -> Option<u64> {
    let from = parse_day(from)?;
    let to = parse_day(to)?;
    if to < from {
        return None;
    }
    let difference = to.checked_sub(from)?;
    u64::try_from(difference.checked_add(1)?).ok()
}

#[cfg(test)]
mod tests {
    use super::{format_day, inclusive_days, parse_day, shift_day, utc_day};

    #[test]
    fn parses_only_real_dates() {
        assert!(parse_day("2024-02-29").is_some());
        assert!(parse_day("2000-02-29").is_some());
        assert!(parse_day("0000-02-29").is_some());
        assert!(parse_day("2023-02-29").is_none());
        assert!(parse_day("1900-02-29").is_none());
        assert!(parse_day("2024-13-01").is_none());
        assert!(parse_day("2024-00-01").is_none());
        assert!(parse_day("2024-04-31").is_none());
        assert!(parse_day("2024-01-00").is_none());
        assert!(parse_day("2024-1-01").is_none());
        assert!(parse_day("2024-01-01x").is_none());
        assert!(parse_day("").is_none());
        assert!(parse_day("2024/01/01").is_none());
    }

    #[test]
    fn converts_timestamps_to_utc_days() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(86_400_000), "1970-01-02");
        assert_eq!(utc_day(1_700_000_000_000), "2023-11-14");
        assert_eq!(utc_day(u64::MAX), "9999-12-31");
    }

    #[test]
    fn formats_and_parses_round_trip() {
        for text in [
            "0000-01-01",
            "1969-12-31",
            "1970-01-01",
            "2024-02-29",
            "9999-12-31",
        ] {
            let days = parse_day(text).expect("valid date");
            assert_eq!(format_day(days), text);
        }
    }

    #[test]
    fn shifts_across_month_and_year_boundaries() {
        assert_eq!(shift_day("2024-03-01", -1).as_deref(), Some("2024-02-29"));
        assert_eq!(shift_day("2023-12-31", 1).as_deref(), Some("2024-01-01"));
        assert_eq!(shift_day("1970-01-01", -1).as_deref(), Some("1969-12-31"));
        assert_eq!(shift_day("2024-01-01", -29).as_deref(), Some("2023-12-03"));
        assert_eq!(shift_day("not-a-day", 1), None);
    }

    #[test]
    fn counts_inclusive_spans() {
        assert_eq!(inclusive_days("2024-01-01", "2024-01-01"), Some(1));
        assert_eq!(inclusive_days("2024-01-01", "2024-01-30"), Some(30));
        assert_eq!(inclusive_days("2024-01-01", "2024-12-31"), Some(366));
        assert_eq!(inclusive_days("2023-01-01", "2023-12-31"), Some(365));
        assert_eq!(inclusive_days("2024-01-02", "2024-01-01"), None);
        assert_eq!(inclusive_days("bad", "2024-01-01"), None);
    }

    #[test]
    fn clamps_extreme_day_values_without_panicking() {
        assert_eq!(format_day(i64::MIN), "0000-01-01");
        assert_eq!(format_day(i64::MAX), "9999-12-31");
    }
}
