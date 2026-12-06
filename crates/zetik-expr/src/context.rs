//! Pure deterministic evaluation context and anti-counterfeit tag hook for `zetik-expr`.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use crate::allergen::AllergenLanguage;
use crate::date::CivilDate;
use crate::holiday::{CountryCode, HolidayCalendar, HolidayOverrides};
use crate::value::Value;

/// Default maximum evaluation fuel budget per [`Expression::eval`](crate::Expression::eval) call.
///
/// Chosen as `10_000` steps so complex multi-branch label formulas evaluate freely
/// while guaranteeing bounded execution time on native and WebAssembly runtimes.
pub const DEFAULT_MAX_FUEL: u64 = 10_000;

/// Hook for computing deterministic anti-counterfeit tags in `kmac_tag(...)` expressions.
///
/// Implementations live outside `zetik-expr` (for example in an adapter wrapping
/// `zetik-crypto`) so `zetik-expr` remains a pure leaf crate with zero
/// cryptographic dependencies.
pub trait AntiCounterfeitTagProvider: Send + Sync + fmt::Debug {
    /// Computes an anti-counterfeit tag string for `payload` and optional `purpose`.
    ///
    /// # Errors
    /// Returns a diagnostic message string if tag computation fails.
    fn compute_tag(&self, payload: &str, purpose: Option<&str>) -> Result<String, String>;
}

#[derive(Debug, Clone, Default)]
struct AllergenOverrides {
    additions: BTreeSet<String>,
    exclusions: BTreeSet<String>,
}

/// Pure, deterministic evaluation context with zero OS clock, filesystem, or network access.
#[derive(Debug, Clone)]
pub struct EvalContext {
    variables: BTreeMap<String, Value>,
    max_fuel: u64,
    reference_date: Option<CivilDate>,
    holiday_country: Option<CountryCode>,
    holiday_overrides: HolidayOverrides,
    tag_provider: Option<Arc<dyn AntiCounterfeitTagProvider>>,
    allergen_overrides: BTreeMap<AllergenLanguage, AllergenOverrides>,
}

impl Default for EvalContext {
    fn default() -> Self {
        Self::new()
    }
}

impl EvalContext {
    /// Creates an empty [`EvalContext`] using [`DEFAULT_MAX_FUEL`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            variables: BTreeMap::new(),
            max_fuel: DEFAULT_MAX_FUEL,
            reference_date: None,
            holiday_country: None,
            holiday_overrides: HolidayOverrides::new(),
            tag_provider: None,
            allergen_overrides: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a typed variable and returns the updated context.
    #[must_use]
    pub fn with_var(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }

    /// Inserts or replaces a typed variable in place.
    pub fn set_var(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.variables.insert(name.into(), value.into());
    }

    /// Looks up a variable by `name`.
    #[must_use]
    pub fn get_var(&self, name: impl AsRef<str>) -> Option<&Value> {
        self.variables.get(name.as_ref())
    }

    /// Sets the maximum evaluation fuel budget and returns the updated context.
    #[must_use]
    pub const fn with_max_fuel(mut self, max_fuel: u64) -> Self {
        self.max_fuel = max_fuel;
        self
    }

    /// Returns the configured maximum evaluation fuel budget.
    #[must_use]
    pub const fn max_fuel(&self) -> u64 {
        self.max_fuel
    }

    /// Sets the deterministic reference date returned by `today()`.
    #[must_use]
    pub const fn with_reference_date(mut self, date: CivilDate) -> Self {
        self.reference_date = Some(date);
        self
    }

    /// Returns the configured deterministic reference date, if any.
    #[must_use]
    pub const fn reference_date(&self) -> Option<CivilDate> {
        self.reference_date
    }

    /// Sets the default European [`CountryCode`] for holiday calendar functions.
    #[must_use]
    pub const fn with_holiday_country(mut self, country: CountryCode) -> Self {
        self.holiday_country = Some(country);
        self
    }

    /// Returns the configured default [`CountryCode`], if any.
    #[must_use]
    pub const fn holiday_country(&self) -> Option<CountryCode> {
        self.holiday_country
    }

    /// Replaces the plant-level [`HolidayOverrides`] and returns the updated context.
    #[must_use]
    pub fn with_holiday_overrides(mut self, overrides: HolidayOverrides) -> Self {
        self.holiday_overrides = overrides;
        self
    }

    /// Adds a custom holiday or plant closure date and returns the updated context.
    #[must_use]
    pub fn with_added_holiday(mut self, date: CivilDate) -> Self {
        self.holiday_overrides.add(date);
        self
    }

    /// Suppresses a statutory holiday date and returns the updated context.
    #[must_use]
    pub fn with_removed_holiday(mut self, date: CivilDate) -> Self {
        self.holiday_overrides.remove(date);
        self
    }

    /// Returns the configured plant-level [`HolidayOverrides`].
    #[must_use]
    pub const fn holiday_overrides(&self) -> &HolidayOverrides {
        &self.holiday_overrides
    }

    /// Builds a [`HolidayCalendar`] for `country` (falling back to the context default) with overrides.
    #[must_use]
    pub fn holiday_calendar(&self, country: Option<CountryCode>) -> HolidayCalendar {
        let base = match country.or(self.holiday_country) {
            Some(code) => HolidayCalendar::for_country(code),
            None => HolidayCalendar::custom_only(),
        };
        base.with_overrides(self.holiday_overrides.clone())
    }

    /// Attaches an [`AntiCounterfeitTagProvider`] for `kmac_tag(...)` calls.
    #[must_use]
    pub fn with_tag_provider(
        mut self,
        provider: impl AntiCounterfeitTagProvider + 'static,
    ) -> Self {
        self.tag_provider = Some(Arc::new(provider));
        self
    }

    /// Returns `true` if an [`AntiCounterfeitTagProvider`] is configured.
    #[must_use]
    pub fn has_tag_provider(&self) -> bool {
        self.tag_provider.is_some()
    }

    pub(crate) fn tag_provider(&self) -> Option<&dyn AntiCounterfeitTagProvider> {
        self.tag_provider.as_deref()
    }

    /// Registers a custom allergen term for `language` and returns the updated context.
    #[must_use]
    pub fn with_allergen_addition(
        mut self,
        language: AllergenLanguage,
        term: impl Into<String>,
    ) -> Self {
        self.add_allergen_addition(language, term);
        self
    }

    /// Registers a custom allergen term for `language` in place.
    pub fn add_allergen_addition(&mut self, language: AllergenLanguage, term: impl Into<String>) {
        self.allergen_overrides
            .entry(language)
            .or_default()
            .additions
            .insert(term.into());
    }

    /// Registers a custom allergen exclusion override for `language` and returns the updated context.
    #[must_use]
    pub fn with_allergen_exclusion(
        mut self,
        language: AllergenLanguage,
        term: impl Into<String>,
    ) -> Self {
        self.add_allergen_exclusion(language, term);
        self
    }

    /// Registers a custom allergen exclusion override for `language` in place.
    pub fn add_allergen_exclusion(&mut self, language: AllergenLanguage, term: impl Into<String>) {
        self.allergen_overrides
            .entry(language)
            .or_default()
            .exclusions
            .insert(term.into());
    }

    /// Returns an iterator over custom allergen additions configured for `language`.
    pub fn allergen_additions(&self, language: AllergenLanguage) -> impl Iterator<Item = &str> {
        self.allergen_overrides
            .get(&language)
            .into_iter()
            .flat_map(|overrides| overrides.additions.iter().map(String::as_str))
    }

    /// Returns an iterator over custom allergen exclusions configured for `language`.
    pub fn allergen_exclusions(&self, language: AllergenLanguage) -> impl Iterator<Item = &str> {
        self.allergen_overrides
            .get(&language)
            .into_iter()
            .flat_map(|overrides| overrides.exclusions.iter().map(String::as_str))
    }
}
