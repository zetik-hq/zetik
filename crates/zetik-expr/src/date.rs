//! Deterministic proleptic Gregorian `CivilDate` type using exact integer arithmetic.
//!
//! All calendar conversions use Howard Hinnant's civil-from-days / days-from-civil
//! integer formulas with zero floating-point operations and zero OS clock access.

// Rust guideline compliant 2026-10-09

use std::fmt;
use std::str::FromStr;

use crate::error::ExprError;
use crate::holiday::{HolidayCalendar, MAX_ROLL_STEPS, RollDirection};

/// Minimum supported proleptic Gregorian year (`0001-01-01`).
///
/// Bounded to four-digit ISO 8601 years so `Display` formatting and Easter
/// arithmetic remain exact and overflow-free across all platforms.
pub const MIN_YEAR: i32 = 1;

/// Maximum supported proleptic Gregorian year (`9999-12-31`).
///
/// Bounded to four-digit ISO 8601 years so `Display` formatting and Easter
/// arithmetic remain exact and overflow-free across all platforms.
pub const MAX_YEAR: i32 = 9999;

/// Days between `0000-03-01` (Hinnant's internal epoch) and `1970-01-01`.
///
/// Derived from Howard Hinnant's proleptic Gregorian calendar algorithm so
/// `to_epoch_days()` aligns `1970-01-01` with day `0`.
const HINNANT_EPOCH_OFFSET: i64 = 719_468;

/// Number of days in one exact 400-year Gregorian calendar cycle.
///
/// Equal to `400 * 365 + 97` leap days.
const DAYS_PER_400_YEARS: i64 = 146_097;

/// Weekday offset for `1970-01-01`, which was a Thursday (`iso_number == 4`, zero-based `3`).
const EPOCH_THURSDAY_OFFSET: i64 = 3;

/// Calendar unit for [`CivilDate::add`] arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateUnit {
    /// Whole calendar days.
    Days,
    /// Calendar months with end-of-month clamping.
    Months,
    /// Calendar years with leap-day clamping.
    Years,
}

/// Day of the week in the ISO 8601 calendar (`Monday = 1` through `Sunday = 7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Weekday {
    /// Monday (ISO day 1).
    Monday,
    /// Tuesday (ISO day 2).
    Tuesday,
    /// Wednesday (ISO day 3).
    Wednesday,
    /// Thursday (ISO day 4).
    Thursday,
    /// Friday (ISO day 5).
    Friday,
    /// Saturday (ISO day 6).
    Saturday,
    /// Sunday (ISO day 7).
    Sunday,
}

impl Weekday {
    /// Returns the ISO 8601 weekday number (`1` for Monday through `7` for Sunday).
    #[must_use]
    pub const fn iso_number(self) -> u8 {
        match self {
            Self::Monday => 1,
            Self::Tuesday => 2,
            Self::Wednesday => 3,
            Self::Thursday => 4,
            Self::Friday => 5,
            Self::Saturday => 6,
            Self::Sunday => 7,
        }
    }

    /// Returns `true` when this weekday is Sunday.
    #[must_use]
    pub const fn is_sunday(self) -> bool {
        matches!(self, Self::Sunday)
    }

    /// Returns `true` when this weekday is Saturday or Sunday.
    #[must_use]
    pub const fn is_weekend(self) -> bool {
        matches!(self, Self::Saturday | Self::Sunday)
    }
}

impl fmt::Display for Weekday {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        };
        f.write_str(name)
    }
}

/// Returns `true` if `year` is a leap year in the proleptic Gregorian calendar.
#[must_use]
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Returns the number of calendar days in `month` (`1..=12`) of `year`, or `0` if invalid.
#[must_use]
pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Pure integer proleptic Gregorian calendar date with no timezone or OS clock dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Constructs a validated [`CivilDate`] from proleptic Gregorian `year`, `month`, and `day`.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDate`] if `year` is outside `1..=9999`, `month` is outside
    /// `1..=12`, or `day` is outside `1..=days_in_month(year, month)`.
    pub fn new(year: i32, month: u8, day: u8) -> Result<Self, ExprError> {
        if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
            return Err(ExprError::InvalidDate {
                input: format!(
                    "{year:04}-{month:02}-{day:02} (year out of range {MIN_YEAR}..={MAX_YEAR})"
                ),
            });
        }
        let max_day = days_in_month(year, month);
        if max_day == 0 || day == 0 || day > max_day {
            return Err(ExprError::InvalidDate {
                input: format!("{year:04}-{month:02}-{day:02}"),
            });
        }
        Ok(Self { year, month, day })
    }

    /// Parses a strict ISO 8601 calendar date in `YYYY-MM-DD` format.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDate`] if `input` is not exactly 10 ASCII bytes
    /// formatted as `YYYY-MM-DD` or represents a non-existent calendar date.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, ExprError> {
        let input = input.as_ref();
        let bytes = input.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(ExprError::InvalidDate {
                input: input.to_owned(),
            });
        }
        let year = parse_ascii_digits_i32(&bytes[0..4], input)?;
        let month = parse_ascii_digits_u8(&bytes[5..7], input)?;
        let day = parse_ascii_digits_u8(&bytes[8..10], input)?;
        Self::new(year, month, day)
    }

    /// Returns the four-digit proleptic Gregorian year (`1..=9999`).
    #[must_use]
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Returns the month of the year (`1..=12`).
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Returns the day of the month (`1..=31`).
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Converts this date to signed days since `1970-01-01` using Howard Hinnant's algorithm.
    #[must_use]
    pub const fn to_epoch_days(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = self.month as i64;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * DAYS_PER_400_YEARS + doe - HINNANT_EPOCH_OFFSET
    }

    /// Converts signed days since `1970-01-01` back to a validated [`CivilDate`].
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] if `days` overflows internal offset arithmetic,
    /// or [`ExprError::InvalidDate`] if the resulting year falls outside `1..=9999`.
    pub fn from_epoch_days(days: i64) -> Result<Self, ExprError> {
        let z = days
            .checked_add(HINNANT_EPOCH_OFFSET)
            .ok_or(ExprError::ArithmeticOverflow)?;
        let era = z.div_euclid(DAYS_PER_400_YEARS);
        let doe = z - era * DAYS_PER_400_YEARS;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let year_i64 = y + i64::from(m <= 2);

        let year = i32::try_from(year_i64).map_err(|_| ExprError::InvalidDate {
            input: format!("epoch days {days} out of range"),
        })?;
        let month = u8::try_from(m).map_err(|_| ExprError::InvalidDate {
            input: format!("epoch days {days} produced invalid month"),
        })?;
        let day = u8::try_from(d).map_err(|_| ExprError::InvalidDate {
            input: format!("epoch days {days} produced invalid day"),
        })?;
        Self::new(year, month, day)
    }

    /// Returns the [`Weekday`] for this date.
    #[must_use]
    pub const fn weekday(self) -> Weekday {
        match (self.to_epoch_days() + EPOCH_THURSDAY_OFFSET).rem_euclid(7) {
            0 => Weekday::Monday,
            1 => Weekday::Tuesday,
            2 => Weekday::Wednesday,
            3 => Weekday::Thursday,
            4 => Weekday::Friday,
            5 => Weekday::Saturday,
            _ => Weekday::Sunday,
        }
    }

    /// Adds signed `days` to this date.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] on integer overflow or
    /// [`ExprError::InvalidDate`] if the resulting year falls outside `1..=9999`.
    pub fn add_days(self, days: i64) -> Result<Self, ExprError> {
        let target = self
            .to_epoch_days()
            .checked_add(days)
            .ok_or(ExprError::ArithmeticOverflow)?;
        Self::from_epoch_days(target)
    }

    /// Returns the signed number of calendar days from `self` to `other`.
    ///
    /// Positive when `other` is later than `self`, negative when earlier.
    #[must_use]
    pub const fn days_until(self, other: Self) -> i64 {
        other.to_epoch_days() - self.to_epoch_days()
    }

    /// Adds signed `months` to this date, clamping the day to the target month's end.
    ///
    /// For example, `2025-01-31 + 1 month` yields `2025-02-28`, and
    /// `2024-01-31 + 1 month` yields `2024-02-29`.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] on integer overflow or
    /// [`ExprError::InvalidDate`] if the resulting year falls outside `1..=9999`.
    pub fn add_months(self, months: i64) -> Result<Self, ExprError> {
        let current_total = i64::from(self.year) * 12 + i64::from(self.month - 1);
        let target_total = current_total
            .checked_add(months)
            .ok_or(ExprError::ArithmeticOverflow)?;
        let target_year_i64 = target_total.div_euclid(12);
        let target_month_zero = target_total.rem_euclid(12);

        let target_year = i32::try_from(target_year_i64).map_err(|_| ExprError::InvalidDate {
            input: format!("year {target_year_i64} out of range"),
        })?;
        let target_month =
            u8::try_from(target_month_zero + 1).map_err(|_| ExprError::InvalidDate {
                input: format!("month {} out of range", target_month_zero + 1),
            })?;
        let max_day = days_in_month(target_year, target_month);
        let clamped_day = self.day.min(max_day);
        Self::new(target_year, target_month, clamped_day)
    }

    /// Adds signed `years` to this date, clamping Feb 29 to Feb 28 in non-leap years.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] on integer overflow or
    /// [`ExprError::InvalidDate`] if the resulting year falls outside `1..=9999`.
    pub fn add_years(self, years: i64) -> Result<Self, ExprError> {
        let target_year_i64 = i64::from(self.year)
            .checked_add(years)
            .ok_or(ExprError::ArithmeticOverflow)?;
        let target_year = i32::try_from(target_year_i64).map_err(|_| ExprError::InvalidDate {
            input: format!("year {target_year_i64} out of range"),
        })?;
        let max_day = days_in_month(target_year, self.month);
        let clamped_day = self.day.min(max_day);
        Self::new(target_year, self.month, clamped_day)
    }

    /// Adds a signed `amount` in the specified [`DateUnit`].
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] on integer overflow or
    /// [`ExprError::InvalidDate`] if the resulting date falls outside `1..=9999`.
    pub fn add(self, amount: i64, unit: DateUnit) -> Result<Self, ExprError> {
        match unit {
            DateUnit::Days => self.add_days(amount),
            DateUnit::Months => self.add_months(amount),
            DateUnit::Years => self.add_years(amount),
        }
    }

    /// Snaps this date to the last calendar day of its month.
    #[must_use]
    pub const fn end_of_month(self) -> Self {
        Self {
            year: self.year,
            month: self.month,
            day: days_in_month(self.year, self.month),
        }
    }

    /// Adjusts this date off Sundays and public holidays in `calendar` using `direction`.
    ///
    /// Returns `self` unchanged if it is already a working day. Defaults in regulatory
    /// expiry workflows to [`RollDirection::PreviousBusinessDay`] so shelf life is never
    /// extended past validated limits.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDate`] if rolling crosses calendar bounds (`1..=9999`),
    /// or [`ExprError::InvalidArgument`] if no working day exists within 366 consecutive days.
    pub fn roll_business_day(
        self,
        calendar: &HolidayCalendar,
        direction: RollDirection,
    ) -> Result<Self, ExprError> {
        let step: i64 = match direction {
            RollDirection::PreviousBusinessDay => -1,
            RollDirection::NextBusinessDay => 1,
        };
        let mut current = self;
        for _ in 0..=MAX_ROLL_STEPS {
            if !calendar.is_non_working_day(current) {
                return Ok(current);
            }
            current = current.add_days(step)?;
        }
        Err(ExprError::InvalidArgument {
            function: "roll_business_day".to_owned(),
            message: format!("no working day found within {MAX_ROLL_STEPS} days of {self}"),
        })
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for CivilDate {
    type Err = ExprError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

fn parse_ascii_digits_i32(bytes: &[u8], full_input: &str) -> Result<i32, ExprError> {
    let mut acc: i32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return Err(ExprError::InvalidDate {
                input: full_input.to_owned(),
            });
        }
        acc = acc * 10 + i32::from(b - b'0');
    }
    Ok(acc)
}

fn parse_ascii_digits_u8(bytes: &[u8], full_input: &str) -> Result<u8, ExprError> {
    let mut acc: u8 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return Err(ExprError::InvalidDate {
                input: full_input.to_owned(),
            });
        }
        acc = acc * 10 + (b - b'0');
    }
    Ok(acc)
}
