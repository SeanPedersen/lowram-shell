//! Pure month math for the calendar popup (proleptic Gregorian, weeks start on Monday) plus
//! locale-aware names through `strftime`.

use crate::clock::{format_tm, local_tm};

const MONTHS_PER_YEAR: i32 = 12;
const DAYS_PER_WEEK: usize = 7;
const UNIX_EPOCH_WEEKDAY_FROM_MONDAY: i64 = 3;
const TM_YEAR_BASE: i32 = 1900;
const NOON_HOUR: i32 = 12;
const SUNDAY_TM_WDAY: i32 = 0;
const WEEKDAY_LABEL_CHARS: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Month {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
}

pub struct Today {
    pub month: Month,
    pub day: u32,
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn today() -> Option<Today> {
    let now = local_tm()?;
    let month = Month { year: now.tm_year + TM_YEAR_BASE, month: now.tm_mon as u32 + 1 };
    Some(Today { month, day: now.tm_mday as u32 })
}

impl Month {
    pub fn shifted(self, delta: i32) -> Self {
        let index = self.year * MONTHS_PER_YEAR + self.month as i32 - 1 + delta;
        Self { year: index.div_euclid(MONTHS_PER_YEAR), month: index.rem_euclid(MONTHS_PER_YEAR) as u32 + 1 }
    }

    pub fn days(self) -> u32 {
        match self.month {
            2 if is_leap(self.year) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// Column of the 1st, 0 = Monday.
    pub fn first_weekday(self) -> usize {
        (days_from_civil(self.year, self.month, 1) + UNIX_EPOCH_WEEKDAY_FROM_MONDAY).rem_euclid(DAYS_PER_WEEK as i64) as usize
    }

    fn broken_down(self, weekday_sunday_zero: i32) -> libc::tm {
        // SAFETY: an all-zero `tm` is a valid value (null zone pointer).
        let mut broken_down: libc::tm = unsafe { std::mem::zeroed() };
        broken_down.tm_year = self.year - TM_YEAR_BASE;
        broken_down.tm_mon = self.month as i32 - 1;
        broken_down.tm_mday = 1;
        broken_down.tm_hour = NOON_HOUR;
        broken_down.tm_wday = weekday_sunday_zero;
        broken_down
    }

    pub fn title(self) -> String {
        format_tm("%B %Y", &self.broken_down(SUNDAY_TM_WDAY))
    }
}

/// Short weekday names Monday to Sunday in the user's locale.
pub fn weekday_labels(reference: Month) -> [String; DAYS_PER_WEEK] {
    std::array::from_fn(|column| {
        let sunday_zero = (column as i32 + 1) % DAYS_PER_WEEK as i32;
        format_tm("%a", &reference.broken_down(sunday_zero)).chars().take(WEEKDAY_LABEL_CHARS).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn november_2026_starts_on_sunday() {
        let month = Month { year: 2026, month: 11 };
        assert_eq!(month.first_weekday(), 6);
        assert_eq!(month.days(), 30);
    }

    #[test]
    fn shifting_wraps_years() {
        let month = Month { year: 2026, month: 1 };
        assert_eq!(month.shifted(-1), Month { year: 2025, month: 12 });
        assert_eq!(month.shifted(13), Month { year: 2027, month: 2 });
    }

    #[test]
    fn leap_february() {
        assert_eq!(Month { year: 2028, month: 2 }.days(), 29);
        assert_eq!(Month { year: 2100, month: 2 }.days(), 28);
    }
}
