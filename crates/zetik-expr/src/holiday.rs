//! Embedded algorithmic European holiday calendars and plant-level closure overrides.
//!
//! Computes fixed national public holidays and Gauss-Butcher Easter movable feasts
//! for `FR`, `DE`, `ES`, `IT`, `NL`, `BE`, `CH`, and `LU` across arbitrary years
//! with zero external dependencies and zero OS clock access.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use crate::date::{CivilDate, MAX_YEAR, MIN_YEAR, Weekday};
use crate::error::ExprError;

/// Maximum consecutive non-working days allowed during business-day rolling.
///
/// Prevents infinite loops if caller overrides mark an entire year as closed.
pub(crate) const MAX_ROLL_STEPS: u16 = 366;

/// Supported European national holiday calendars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum CountryCode {
    /// France (`FR`).
    Fr,
    /// Germany (`DE`).
    De,
    /// Spain (`ES`).
    Es,
    /// Italy (`IT`).
    It,
    /// Netherlands (`NL`).
    Nl,
    /// Belgium (`BE`).
    Be,
    /// Switzerland (`CH`).
    Ch,
    /// Luxembourg (`LU`).
    Lu,
}

impl CountryCode {
    /// Parses a two-letter ISO 3166-1 alpha-2 country code (case-insensitive).
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidArgument`] if `code` is not one of the 8 supported
    /// European markets (`FR`, `DE`, `ES`, `IT`, `NL`, `BE`, `CH`, `LU`).
    pub fn parse(code: impl AsRef<str>) -> Result<Self, ExprError> {
        match code.as_ref().trim().to_ascii_uppercase().as_str() {
            "FR" => Ok(Self::Fr),
            "DE" => Ok(Self::De),
            "ES" => Ok(Self::Es),
            "IT" => Ok(Self::It),
            "NL" => Ok(Self::Nl),
            "BE" => Ok(Self::Be),
            "CH" => Ok(Self::Ch),
            "LU" => Ok(Self::Lu),
            other => Err(ExprError::InvalidArgument {
                function: "country".to_owned(),
                message: format!(
                    "unsupported holiday country code `{other}`; expected FR, DE, ES, IT, NL, BE, CH, or LU"
                ),
            }),
        }
    }

    /// Returns the uppercase two-letter ISO 3166-1 alpha-2 country code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fr => "FR",
            Self::De => "DE",
            Self::Es => "ES",
            Self::It => "IT",
            Self::Nl => "NL",
            Self::Be => "BE",
            Self::Ch => "CH",
            Self::Lu => "LU",
        }
    }
}

impl fmt::Display for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CountryCode {
    type Err = ExprError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Direction to adjust a date that falls on a Sunday or public holiday.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RollDirection {
    /// Roll backward to the nearest preceding business day (conservative food/pharma default).
    #[default]
    PreviousBusinessDay,
    /// Roll forward to the nearest following business day (explicit logistics/shipping opt-in).
    NextBusinessDay,
}

/// Plant-level custom holiday additions and statutory holiday removals.
///
/// Additions mark regional holidays or factory closures as non-working days;
/// removals suppress embedded national holidays when a site operates normally.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HolidayOverrides {
    added: BTreeSet<CivilDate>,
    removed: BTreeSet<CivilDate>,
}

impl HolidayOverrides {
    /// Creates an empty set of holiday overrides.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a custom holiday or plant closure date and returns the updated overrides.
    #[must_use]
    pub fn with_added(mut self, date: CivilDate) -> Self {
        self.add(date);
        self
    }

    /// Removes a statutory holiday date and returns the updated overrides.
    #[must_use]
    pub fn with_removed(mut self, date: CivilDate) -> Self {
        self.remove(date);
        self
    }

    /// Adds a custom holiday or plant closure date in place.
    pub fn add(&mut self, date: CivilDate) {
        self.removed.remove(&date);
        self.added.insert(date);
    }

    /// Suppresses a statutory holiday date in place.
    pub fn remove(&mut self, date: CivilDate) {
        self.added.remove(&date);
        self.removed.insert(date);
    }

    /// Returns the set of custom added holiday dates.
    #[must_use]
    pub const fn added(&self) -> &BTreeSet<CivilDate> {
        &self.added
    }

    /// Returns the set of suppressed statutory holiday dates.
    #[must_use]
    pub const fn removed(&self) -> &BTreeSet<CivilDate> {
        &self.removed
    }
}

/// Combined national algorithmic holiday calendar with optional plant-level overrides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HolidayCalendar {
    country: Option<CountryCode>,
    overrides: HolidayOverrides,
}

impl HolidayCalendar {
    /// Creates a holiday calendar for the given European [`CountryCode`].
    #[must_use]
    pub fn for_country(country: CountryCode) -> Self {
        Self {
            country: Some(country),
            overrides: HolidayOverrides::new(),
        }
    }

    /// Creates a holiday calendar containing only custom overrides (no national holidays).
    #[must_use]
    pub fn custom_only() -> Self {
        Self {
            country: None,
            overrides: HolidayOverrides::new(),
        }
    }

    /// Replaces the calendar's overrides and returns the updated calendar.
    #[must_use]
    pub fn with_overrides(mut self, overrides: HolidayOverrides) -> Self {
        self.overrides = overrides;
        self
    }

    /// Adds a custom holiday or closure date and returns the updated calendar.
    #[must_use]
    pub fn with_added_holiday(mut self, date: CivilDate) -> Self {
        self.overrides.add(date);
        self
    }

    /// Suppresses a statutory holiday date and returns the updated calendar.
    #[must_use]
    pub fn with_removed_holiday(mut self, date: CivilDate) -> Self {
        self.overrides.remove(date);
        self
    }

    /// Returns the configured [`CountryCode`], if any.
    #[must_use]
    pub const fn country(&self) -> Option<CountryCode> {
        self.country
    }

    /// Returns `true` if `date` is a public holiday under this calendar and its overrides.
    #[must_use]
    pub fn is_holiday(&self, date: CivilDate) -> bool {
        if self.overrides.removed.contains(&date) {
            return false;
        }
        if self.overrides.added.contains(&date) {
            return true;
        }
        self.country
            .is_some_and(|country| is_national_holiday(country, date))
    }

    /// Returns `true` if `date` is a Sunday or a public holiday under this calendar.
    #[must_use]
    pub fn is_non_working_day(&self, date: CivilDate) -> bool {
        date.weekday().is_sunday() || self.is_holiday(date)
    }

    /// Returns the sorted list of all effective public holidays in `year`.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDate`] if `year` is outside `1..=9999`.
    pub fn holidays_in_year(&self, year: i32) -> Result<Vec<CivilDate>, ExprError> {
        if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
            return Err(ExprError::InvalidDate {
                input: format!("year {year} out of range {MIN_YEAR}..={MAX_YEAR}"),
            });
        }
        let mut set = BTreeSet::new();
        if let Some(country) = self.country {
            for date in national_holidays_in_year(country, year)? {
                set.insert(date);
            }
        }
        for &date in &self.overrides.removed {
            if date.year() == year {
                set.remove(&date);
            }
        }
        for &date in &self.overrides.added {
            if date.year() == year {
                set.insert(date);
            }
        }
        Ok(set.into_iter().collect())
    }
}

/// Computes Gregorian Easter Sunday for `year` using the Anonymous Gregorian (Gauss-Butcher) algorithm.
///
/// # Errors
/// Returns [`ExprError::InvalidDate`] if `year` is outside `1..=9999`.
pub fn easter_sunday(year: i32) -> Result<CivilDate, ExprError> {
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return Err(ExprError::InvalidDate {
            input: format!("year {year} out of range {MIN_YEAR}..={MAX_YEAR}"),
        });
    }
    let golden = year % 19;
    let century = year / 100;
    let year_in_century = year % 100;
    let century_leap = century / 4;
    let century_rem = century % 4;
    let proemptosis = (century + 8) / 25;
    let lunar_corr = (century - proemptosis + 1) / 3;
    let epact = (19 * golden + century - century_leap - lunar_corr + 15) % 30;
    let year_leap = year_in_century / 4;
    let year_rem = year_in_century % 4;
    let weekday_offset = (32 + 2 * century_rem + 2 * year_leap - epact - year_rem) % 7;
    let month_corr = (golden + 11 * epact + 22 * weekday_offset) / 451;
    let combined = epact + weekday_offset - 7 * month_corr + 114;
    let month_i32 = combined / 31;
    let day_i32 = (combined % 31) + 1;

    let month = u8::try_from(month_i32).map_err(|_| ExprError::InvalidDate {
        input: format!("Easter calculation produced invalid month for year {year}"),
    })?;
    let day = u8::try_from(day_i32).map_err(|_| ExprError::InvalidDate {
        input: format!("Easter calculation produced invalid day for year {year}"),
    })?;
    CivilDate::new(year, month, day)
}

fn is_national_holiday(country: CountryCode, date: CivilDate) -> bool {
    let year = date.year();
    let month = date.month();
    let day = date.day();

    // Fast path for fixed holidays before computing Easter.
    if is_fixed_national_holiday(country, year, month, day) {
        return true;
    }

    let Ok(easter) = easter_sunday(year) else {
        return false;
    };
    let offset = easter.days_until(date);
    movable_holiday_offsets(country).contains(&offset)
}

fn is_fixed_national_holiday(country: CountryCode, year: i32, month: u8, day: u8) -> bool {
    if fixed_holidays_for(country).contains(&(month, day)) {
        return true;
    }
    match country {
        // Koningsdag is April 27, shifted to Saturday April 26 when April 27 is a Sunday.
        CountryCode::Nl => month == 4 && day == nl_kings_day_of_month(year),
        // Europe Day became a statutory holiday in Luxembourg in 2019.
        CountryCode::Lu => year >= 2019 && month == 5 && day == 9,
        _ => false,
    }
}

/// Returns fixed `(month, day)` statutory holidays invariant across all years for `country`.
const fn fixed_holidays_for(country: CountryCode) -> &'static [(u8, u8)] {
    match country {
        CountryCode::Fr => &[
            (1, 1),
            (5, 1),
            (5, 8),
            (7, 14),
            (8, 15),
            (11, 1),
            (11, 11),
            (12, 25),
        ],
        CountryCode::De => &[(1, 1), (5, 1), (10, 3), (12, 25), (12, 26)],
        CountryCode::Es => &[
            (1, 1),
            (1, 6),
            (5, 1),
            (8, 15),
            (10, 12),
            (11, 1),
            (12, 6),
            (12, 8),
            (12, 25),
        ],
        CountryCode::It => &[
            (1, 1),
            (1, 6),
            (4, 25),
            (5, 1),
            (6, 2),
            (8, 15),
            (11, 1),
            (12, 8),
            (12, 25),
            (12, 26),
        ],
        CountryCode::Nl => &[(1, 1), (5, 5), (12, 25), (12, 26)],
        CountryCode::Be => &[
            (1, 1),
            (5, 1),
            (7, 21),
            (8, 15),
            (11, 1),
            (11, 11),
            (12, 25),
        ],
        CountryCode::Ch => &[(1, 1), (8, 1), (12, 25), (12, 26)],
        CountryCode::Lu => &[
            (1, 1),
            (5, 1),
            (6, 23),
            (8, 15),
            (11, 1),
            (12, 25),
            (12, 26),
        ],
    }
}

/// Returns Easter-relative day offsets for statutory movable holidays in `country`.
///
/// Offsets: `-2` Good Friday, `0` Easter Sunday, `+1` Easter Monday,
/// `+39` Ascension Day, `+49` Whit Sunday, `+50` Whit Monday.
const fn movable_holiday_offsets(country: CountryCode) -> &'static [i64] {
    match country {
        CountryCode::Fr | CountryCode::Be | CountryCode::Lu => &[1, 39, 50],
        CountryCode::De | CountryCode::Ch => &[-2, 1, 39, 50],
        CountryCode::Es => &[-2],
        CountryCode::It => &[0, 1],
        CountryCode::Nl => &[-2, 0, 1, 39, 49, 50],
    }
}

fn nl_kings_day_of_month(year: i32) -> u8 {
    match CivilDate::new(year, 4, 27) {
        Ok(apr_27) if apr_27.weekday() == Weekday::Sunday => 26,
        _ => 27,
    }
}

fn national_holidays_in_year(country: CountryCode, year: i32) -> Result<Vec<CivilDate>, ExprError> {
    let fixed = fixed_holidays_for(country);
    let movable = movable_holiday_offsets(country);

    let mut out = Vec::with_capacity(fixed.len() + movable.len() + 1);
    for &(month, day) in fixed {
        out.push(CivilDate::new(year, month, day)?);
    }
    if country == CountryCode::Nl {
        out.push(CivilDate::new(year, 4, nl_kings_day_of_month(year))?);
    }
    if country == CountryCode::Lu && year >= 2019 {
        out.push(CivilDate::new(year, 5, 9)?);
    }
    let easter = easter_sunday(year)?;
    for &offset in movable {
        out.push(easter.add_days(offset)?);
    }
    Ok(out)
}
