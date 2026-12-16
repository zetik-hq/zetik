//! Deterministic GS1 `YYMMDD` calendar validation, `DD = 00` end-of-month resolution,
//! and GS1 Section 7.12 51-year sliding century window.

// Rust guideline compliant 2026-10-09

use crate::dictionary::DateFormat;
use crate::error::Gs1Error;
use core::fmt;
use serde::{Deserialize, Serialize};

/// Minimum accepted reference year for GS1 Section 7.12 century resolution.
const MIN_REFERENCE_YEAR: i32 = 100;
/// Maximum accepted reference year for GS1 Section 7.12 century resolution.
const MAX_REFERENCE_YEAR: i32 = 9999;

/// Validated GS1 `YYMMDD` calendar date with explicit 4-digit year and `DD = 00` support.
///
/// `Gs1Date` never reads any operating system clock. By default, [`Gs1Date::parse`]
/// maps two-digit years to `2000..=2099`. Callers needing the GS1 Section 7.12
/// 51-year sliding century window pass an explicit reference year to
/// [`Gs1Date::with_reference_year`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Gs1Date {
    year: i32,
    month: u8,
    day: u8,
}

impl Gs1Date {
    /// Parses a six-digit GS1 `YYMMDD` date using the default `2000..=2099` century window.
    ///
    /// Accepts the legal GS1 `DD = 00` end-of-month convention.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::Gs1Date;
    ///
    /// let date = Gs1Date::parse("240200").expect("valid end-of-month date");
    /// assert!(date.is_end_of_month());
    /// assert_eq!(date.resolve_end_of_month().day(), 29);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidDate`] if `raw` is not 6 ASCII digits or represents
    /// an impossible Gregorian calendar date.
    pub fn parse(raw: impl AsRef<str>) -> Result<Self, Gs1Error> {
        parse_yymmdd_internal(raw.as_ref(), None, true)
    }

    /// Parses a six-digit GS1 `YYMMDD` date using the GS1 Section 7.12 51-year sliding window.
    ///
    /// Given `reference_year` (in `100..=9999`), two-digit years `YY` are resolved into
    /// `[reference_year - 49, reference_year + 50]` without consulting any OS clock.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidDate`] if `reference_year` is out of range, `raw` is
    /// not 6 ASCII digits, or the resolved Gregorian date is impossible (for example,
    /// `"000229"` with `reference_year = 2060`, which resolves to non-leap year `2100`).
    pub fn with_reference_year(
        raw: impl AsRef<str>,
        reference_year: i32,
    ) -> Result<Self, Gs1Error> {
        parse_yymmdd_internal(raw.as_ref(), Some(reference_year), true)
    }

    /// Returns the resolved 4-digit Gregorian year.
    #[must_use]
    pub const fn year(&self) -> i32 {
        self.year
    }

    /// Returns the month (`1..=12`).
    #[must_use]
    pub const fn month(&self) -> u8 {
        self.month
    }

    /// Returns the day (`0` when `DD = 00` end-of-month, otherwise `1..=31`).
    #[must_use]
    pub const fn day(&self) -> u8 {
        self.day
    }

    /// Returns `true` if this date uses the GS1 `DD = 00` end-of-month convention.
    #[must_use]
    pub const fn is_end_of_month(&self) -> bool {
        self.day == 0
    }

    /// Resolves `DD = 00` to the final calendar day of `(self.year(), self.month())`.
    ///
    /// For dates where `day() != 0`, returns `*self` unchanged.
    #[must_use]
    pub const fn resolve_end_of_month(&self) -> Self {
        if self.day != 0 {
            return *self;
        }
        Self {
            year: self.year,
            month: self.month,
            day: days_in_month(self.year, self.month),
        }
    }

    /// Formats this date back into its 6-digit GS1 `YYMMDD` representation.
    #[must_use]
    pub fn to_yymmdd(&self) -> String {
        let yy = self.year.rem_euclid(100);
        format!("{yy:02}{:02}{:02}", self.month, self.day)
    }
}

impl fmt::Display for Gs1Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Returns `true` if `year` is a proleptic Gregorian leap year.
const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Returns the number of calendar days in `(year, month)` for `month` in `1..=12`.
const fn days_in_month(year: i32, month: u8) -> u8 {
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

/// Resolves a two-digit year `yy` (`0..=99`) via GS1 Section 7.12 Figure 7.12-1.
fn resolve_century(yy: i32, reference_year: Option<i32>, raw: &str) -> Result<i32, Gs1Error> {
    let Some(ref_year) = reference_year else {
        return Ok(2000 + yy);
    };
    if !(MIN_REFERENCE_YEAR..=MAX_REFERENCE_YEAR).contains(&ref_year) {
        return Err(Gs1Error::InvalidDate {
            value: raw.to_owned(),
            reason: format!(
                "reference year {ref_year} outside {MIN_REFERENCE_YEAR}..={MAX_REFERENCE_YEAR}"
            ),
        });
    }
    let ref_century = ref_year.div_euclid(100) * 100;
    let ref_yy = ref_year.rem_euclid(100);
    let diff = yy - ref_yy;
    // GS1 Section 7.12:
    //   51..=99   -> previous century (ref_year - 49 ..= ref_year - 1)
    //  -99..=-50  -> next century     (ref_year + 1  ..= ref_year + 50)
    //  -49..=50   -> same century
    if (51..=99).contains(&diff) {
        Ok(ref_century - 100 + yy)
    } else if (-99..=-50).contains(&diff) {
        Ok(ref_century + 100 + yy)
    } else {
        Ok(ref_century + yy)
    }
}

/// Parses a two-digit ASCII decimal field.
fn parse_two_digits(slice: &str, raw: &str) -> Result<u8, Gs1Error> {
    let bytes = slice.as_bytes();
    if bytes.len() != 2 || !bytes[0].is_ascii_digit() || !bytes[1].is_ascii_digit() {
        return Err(Gs1Error::InvalidDate {
            value: raw.to_owned(),
            reason: "date field must contain only ASCII digits".to_owned(),
        });
    }
    Ok((bytes[0] - b'0') * 10 + (bytes[1] - b'0'))
}

/// Core `YYMMDD` parser supporting optional `DD = 00` and optional GS1 7.12 reference year.
fn parse_yymmdd_internal(
    raw: &str,
    reference_year: Option<i32>,
    allow_dd_zero: bool,
) -> Result<Gs1Date, Gs1Error> {
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Gs1Error::InvalidDate {
            value: raw.to_owned(),
            reason: "expected exactly 6 ASCII digits (YYMMDD)".to_owned(),
        });
    }

    let yy = i32::from(parse_two_digits(&raw[0..2], raw)?);
    let month = parse_two_digits(&raw[2..4], raw)?;
    let day = parse_two_digits(&raw[4..6], raw)?;

    if !(1..=12).contains(&month) {
        return Err(Gs1Error::InvalidDate {
            value: raw.to_owned(),
            reason: format!("month {month:02} must be in 01..=12"),
        });
    }

    let year = resolve_century(yy, reference_year, raw)?;
    let max_day = days_in_month(year, month);

    if day == 0 {
        if !allow_dd_zero {
            return Err(Gs1Error::InvalidDate {
                value: raw.to_owned(),
                reason: "DD=00 is not permitted for date-time fields".to_owned(),
            });
        }
    } else if day > max_day {
        return Err(Gs1Error::InvalidDate {
            value: raw.to_owned(),
            reason: format!("day {day:02} is invalid for {year:04}-{month:02} (max {max_day})"),
        });
    }

    Ok(Gs1Date { year, month, day })
}

/// Validates a time suffix (`HH`, `HHMM`, or `HHMMSS`).
fn validate_time_component(time_slice: &str, full_value: &str) -> Result<(), Gs1Error> {
    let hh = parse_two_digits(&time_slice[0..2], full_value)?;
    if hh > 23 {
        return Err(Gs1Error::InvalidDate {
            value: full_value.to_owned(),
            reason: format!("hour {hh:02} must be in 00..=23"),
        });
    }
    if time_slice.len() >= 4 {
        let mm = parse_two_digits(&time_slice[2..4], full_value)?;
        if mm > 59 {
            return Err(Gs1Error::InvalidDate {
                value: full_value.to_owned(),
                reason: format!("minute {mm:02} must be in 00..=59"),
            });
        }
    }
    if time_slice.len() == 6 {
        let ss = parse_two_digits(&time_slice[4..6], full_value)?;
        if ss > 59 {
            return Err(Gs1Error::InvalidDate {
                value: full_value.to_owned(),
                reason: format!("second {ss:02} must be in 00..=59"),
            });
        }
    }
    Ok(())
}

/// Validates a GS1 date or date-time AI value according to its [`DateFormat`].
pub(crate) fn validate_ai_date(
    format: DateFormat,
    value: &str,
    reference_year: Option<i32>,
) -> Result<(), Gs1Error> {
    match format {
        DateFormat::None => Ok(()),
        DateFormat::YyMmDd => {
            parse_yymmdd_internal(value, reference_year, true)?;
            Ok(())
        }
        DateFormat::YyMmDdRange => match value.len() {
            6 => {
                parse_yymmdd_internal(value, reference_year, true)?;
                Ok(())
            }
            12 => {
                parse_yymmdd_internal(&value[0..6], reference_year, true)?;
                parse_yymmdd_internal(&value[6..12], reference_year, true)?;
                Ok(())
            }
            _ => Err(Gs1Error::InvalidDate {
                value: value.to_owned(),
                reason: "expected 6 (YYMMDD) or 12 (YYMMDDYYMMDD) digits".to_owned(),
            }),
        },
        DateFormat::YyMmDdHhMm => {
            if value.len() != 10 {
                return Err(Gs1Error::InvalidDate {
                    value: value.to_owned(),
                    reason: "expected exactly 10 digits (YYMMDDHHMM)".to_owned(),
                });
            }
            parse_yymmdd_internal(&value[0..6], reference_year, false)?;
            validate_time_component(&value[6..10], value)
        }
        DateFormat::YyMmDdOptHhMm => match value.len() {
            6 => {
                parse_yymmdd_internal(value, reference_year, true)?;
                Ok(())
            }
            10 => {
                parse_yymmdd_internal(&value[0..6], reference_year, false)?;
                validate_time_component(&value[6..10], value)
            }
            _ => Err(Gs1Error::InvalidDate {
                value: value.to_owned(),
                reason: "expected 6 (YYMMDD) or 10 (YYMMDDHHMM) digits".to_owned(),
            }),
        },
        DateFormat::YyMmDdHhOptMmSs => match value.len() {
            8 | 10 | 12 => {
                parse_yymmdd_internal(&value[0..6], reference_year, false)?;
                validate_time_component(&value[6..], value)
            }
            _ => Err(Gs1Error::InvalidDate {
                value: value.to_owned(),
                reason: "expected 8 (YYMMDDHH), 10 (YYMMDDHHMM), or 12 (YYMMDDHHMMSS) digits"
                    .to_owned(),
            }),
        },
    }
}
