//! Proleptic Gregorian calendar arithmetic without allocation.
//!
//! Days are counted from 1970-01-01, the Unix epoch. Calendar arithmetic is
//! provided by `shared`.

pub use shared::{civil_from_days, days_from_civil};
pub(crate) use shared::{days_in_month, is_leap_year};

/// Seconds in one day.
pub(crate) const SECONDS_PER_DAY: i64 = 86_400;

/// A broken down date and time in the proleptic Gregorian calendar.
///
/// The fields must hold the values of their names (month 1 to 12, and so on);
/// see [`DateTime::is_valid`]. Conversions do not check them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    /// The year, for example 2026.
    pub year: i64,
    /// The month of the year, 1 to 12.
    pub month: u8,
    /// The day of the month, 1 to 31.
    pub day: u8,
    /// The hour of the day, 0 to 23.
    pub hour: u8,
    /// The minute of the hour, 0 to 59.
    pub minute: u8,
    /// The second of the minute, 0 to 59. Leap seconds are not represented.
    pub second: u8,
}

impl DateTime {
    /// Whether every field holds a value of its name: month 1 to 12, day 1 to
    /// the length of the month, hour 0 to 23, minute and second 0 to 59.
    pub const fn is_valid(&self) -> bool {
        self.month >= 1
            && self.month <= 12
            && self.day >= 1
            && self.day <= days_in_month(self.year, self.month)
            && self.hour <= 23
            && self.minute <= 59
            && self.second <= 59
    }

    /// Local seconds before applying the UTC offset.
    pub(crate) fn unix_seconds_checked(self) -> Option<i128> {
        // Years beyond this bound cannot yield an i64 UTC timestamp.
        // The bound also keeps the civil day calculation within i64.
        if self.year.unsigned_abs() > 300_000_000_000 {
            return None;
        }
        let days = days_from_civil(self.year, self.month, self.day);
        let second_of_day =
            i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 + i64::from(self.second);
        Some(i128::from(days) * i128::from(SECONDS_PER_DAY) + i128::from(second_of_day))
    }
}

/// The day of the week of a day count from 1970-01-01, 0 for Sunday.
pub(crate) const fn weekday_from_days(days: i64) -> u8 {
    ((days + 4).rem_euclid(7)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekday_of_epoch_is_thursday() {
        assert_eq!(weekday_from_days(0), 4);
    }

    #[test]
    fn date_time_validity() {
        assert!(
            DateTime {
                year: 2024,
                month: 2,
                day: 29,
                hour: 23,
                minute: 59,
                second: 59
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2023,
                month: 2,
                day: 29,
                hour: 0,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 13,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 0,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 4,
                day: 31,
                hour: 0,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 1,
                day: 1,
                hour: 24,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 1,
                day: 1,
                hour: 0,
                minute: 60,
                second: 0
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 60
            }
            .is_valid()
        );
        assert!(
            !DateTime {
                year: 2024,
                month: 1,
                day: 0,
                hour: 0,
                minute: 0,
                second: 0
            }
            .is_valid()
        );
    }
}
