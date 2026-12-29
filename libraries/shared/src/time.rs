//! Proleptic Gregorian calendar arithmetic without allocation.
//!
//! Days are counted from 1970-01-01, the Unix epoch. The formulas are the
//! civil-from-days and days-from-civil algorithms published by Howard Hinnant
//! (<https://howardhinnant.github.io/date_algorithms.html>).

const SECONDS_PER_MINUTE: i64 = 60;
const SECONDS_PER_HOUR: i64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_DAY: i64 = 24 * SECONDS_PER_HOUR;

/// Days from 1970-01-01 to the given proleptic Gregorian date.
///
/// The inverse of [`civil_from_days`]. Every `i64` second count maps to a day
/// count that stays inside the `i64` range, so `i64` arithmetic is exact here
/// and keeps the code small on targets without a hardware divide.
pub const fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400; // [0, 399]
    let mp = (month as i64 + 9) % 12; // March is 0
    let doy = (153 * mp + 2) / 5 + day as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// The proleptic Gregorian date of a day count from 1970-01-01, as
/// `(year, month, day)`. The inverse of [`days_from_civil`].
pub const fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8; // [1, 12]
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Whether `year` is a leap year in the proleptic Gregorian calendar.
pub const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The number of days in `month` of `year`, or 0 for a month outside 1 to 12.
pub const fn days_in_month(year: i64, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Convert a Unix timestamp to a calendar date and time in UTC.
///
/// The argument is the number of seconds since 1970-01-01 00:00:00 UTC. It can be negative. The
/// function uses the proleptic Gregorian calendar and applies no timezone and no leap seconds.
///
/// Return `(year, month, day, hour, minute, second)`. The month is in the range 1 to 12. The day is
/// in the range 1 to 31.
///
/// The year is cast to `u16`, so the result is wrong for years outside 0 to 65535.
pub const fn decompose_unix_timestamp(unix_timestamp: i64) -> (u16, u8, u8, u8, u8, u8) {
    let days_since_epoch = unix_timestamp.div_euclid(SECONDS_PER_DAY);
    let mut remaining_seconds = unix_timestamp.rem_euclid(SECONDS_PER_DAY);
    let (year, month, day) = civil_from_days(days_since_epoch);

    let hour = remaining_seconds / SECONDS_PER_HOUR;
    remaining_seconds %= SECONDS_PER_HOUR;
    let minute = remaining_seconds / SECONDS_PER_MINUTE;
    let second = remaining_seconds % SECONDS_PER_MINUTE;

    (
        year as u16,
        month,
        day,
        hour as u8,
        minute as u8,
        second as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_is_correct() {
        assert_eq!(decompose_unix_timestamp(0), (1970, 1, 1, 0, 0, 0));
    }

    #[test]
    fn one_second_before_epoch_is_correct() {
        assert_eq!(decompose_unix_timestamp(-1), (1969, 12, 31, 23, 59, 59));
    }

    #[test]
    fn one_day_before_epoch_is_correct() {
        assert_eq!(decompose_unix_timestamp(-86_400), (1969, 12, 31, 0, 0, 0));
    }

    #[test]
    fn leap_day_2024_is_correct() {
        // 2024-02-29 00:00:00 UTC
        assert_eq!(
            decompose_unix_timestamp(1_709_164_800),
            (2024, 2, 29, 0, 0, 0)
        );
    }

    #[test]
    fn civil_date_table_round_trips() {
        const CASES: [(i64, (i64, u8, u8)); 7] = [
            (-719_528, (0, 1, 1)),
            (-1, (1969, 12, 31)),
            (0, (1970, 1, 1)),
            (11_016, (2000, 2, 29)),
            (19_782, (2024, 2, 29)),
            (47_541, (2100, 3, 1)),
            (23_217_003, (65_535, 12, 31)),
        ];
        for (days, date) in CASES {
            assert_eq!(civil_from_days(days), date);
            assert_eq!(days_from_civil(date.0, date.1, date.2), days);
        }
    }

    #[test]
    fn walk_from_1900_to_2300() {
        let mut year = 1900;
        let mut month = 1;
        let mut day = 1;
        let mut days = days_from_civil(year, month, day);
        while year <= 2300 {
            assert_eq!(civil_from_days(days), (year, month, day));
            assert_eq!(days_from_civil(year, month, day), days);
            days += 1;
            if day < days_in_month(year, month) {
                day += 1;
            } else {
                day = 1;
                if month < 12 {
                    month += 1;
                } else {
                    month = 1;
                    year += 1;
                }
            }
        }
    }

    #[test]
    fn leap_year_rules_are_correct() {
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2100));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2023));
    }

    #[test]
    fn february_days_are_correct() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2024, 0), 0);
        assert_eq!(days_in_month(2024, 13), 0);
    }
}
