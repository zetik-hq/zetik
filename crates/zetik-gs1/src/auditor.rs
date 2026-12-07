//! Unified multi-format GS1 parser and single-pass `Gs1AuditReport` auditor.
//!
//! Ingests raw `0x1D`-delimited GS1 element strings (with optional leading AIM
//! symbology identifiers `]C1`, `]d2`, `]Q3`), parenthesized Human Readable
//! Interpretation strings `(01)...(10)...`, and uncompressed GS1 Digital Link
//! 1.3 URIs. Collects all blocking syntax/normative errors, GS1 Section 4.14
//! inter-AI relational diagnostics, non-blocking `FNC1`/ordering warnings,
//! optional regulatory profile compliance (`Sunrise 2027`,
//! `EU Battery Passport 2027`), and optional AI `91` `KMAC256` verification
//! results in a single pass.

// Rust guideline compliant 2026-10-09

use core::fmt;
use serde::{Deserialize, Serialize};
use zetik_crypto::{ShortAuthTagKey, TagBitLength};

use crate::auth_tag::{AUTH_TAG_AI, verify_elements_auth_tag};
use crate::dictionary::{AiSpec, lookup_ai, match_ai_prefix};
use crate::digital_link::{
    DigitalLinkError, DigitalLinkPrimaryKey, DigitalLinkScheme, DigitalLinkUri, percent_decode,
    validate_and_normalize_domain,
};
use crate::element::Gs1Element;
use crate::error::Gs1Error;
use crate::optimizer::{EncodedGs1, FNC1_SEPARATOR};
use crate::relations::{RelationDiagnostic, validate_relations_raw};

/// Detected or caller-specified GS1 input representation format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Gs1InputFormat {
    /// Raw `0x1D`-delimited GS1 element string (with optional AIM prefix `]C1`/`]d2`/`]Q3`).
    RawElementString,
    /// Parenthesized Human Readable Interpretation string (e.g., `(01)...(10)...`).
    Hri,
    /// Uncompressed GS1 Digital Link 1.3 URI (`https://...` or `http://...`).
    DigitalLink,
}

impl fmt::Display for Gs1InputFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RawElementString => f.write_str("raw element string"),
            Self::Hri => f.write_str("parenthesized HRI"),
            Self::DigitalLink => f.write_str("GS1 Digital Link URI"),
        }
    }
}

/// ISO/IEC 15424 AIM symbology identifier recognized for GS1 barcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AimSymbologyId {
    /// GS1-128 linear barcode (`]C1`).
    Gs1128,
    /// GS1 `DataMatrix` 2D symbol (`]d2`).
    Gs1DataMatrix,
    /// GS1 QR Code 2D symbol (`]Q3`).
    Gs1QrCode,
}

impl AimSymbologyId {
    /// Returns the canonical three-character AIM symbology identifier prefix.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gs1128 => "]C1",
            Self::Gs1DataMatrix => "]d2",
            Self::Gs1QrCode => "]Q3",
        }
    }
}

impl fmt::Display for AimSymbologyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Category of a blocking syntax or normative field error in [`Gs1AuditReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AuditErrorKind {
    /// Input string was empty or contained no GS1 elements.
    EmptyInput,
    /// Input violated raw, AIM symbology, or parenthesized HRI syntax rules.
    MalformedSyntax,
    /// Application Identifier is not defined in the GS1 General Specifications.
    UnknownAi,
    /// Element value length fell outside the AI's permitted bounds.
    InvalidLength,
    /// Element value contained a character forbidden by the AI's GS1 character set.
    InvalidCharacter,
    /// Modulo-10 check digit did not match the computed GS1 check digit.
    InvalidCheckDigit,
    /// Date or date-time value failed GS1 `YYMMDD` calendar or century-window validation.
    InvalidDate,
    /// Composite AI sub-component violated its normative format.
    InvalidComponent,
    /// Non-predefined-length AI was followed by another AI without an `FNC1 (0x1D)` separator.
    MissingFnc1,
    /// GS1 Digital Link URI violated scheme, domain, path, qualifier, or percent-encoding rules.
    DigitalLinkSyntax,
}

impl fmt::Display for AuditErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => f.write_str("empty input"),
            Self::MalformedSyntax => f.write_str("malformed syntax"),
            Self::UnknownAi => f.write_str("unknown AI"),
            Self::InvalidLength => f.write_str("invalid length"),
            Self::InvalidCharacter => f.write_str("invalid character"),
            Self::InvalidCheckDigit => f.write_str("invalid Modulo-10 check digit"),
            Self::InvalidDate => f.write_str("invalid GS1 date"),
            Self::InvalidComponent => f.write_str("invalid component"),
            Self::MissingFnc1 => f.write_str("missing FNC1 (0x1D) separator"),
            Self::DigitalLinkSyntax => f.write_str("invalid GS1 Digital Link syntax"),
        }
    }
}

/// Blocking syntax or normative field error collected during a GS1 audit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AuditError {
    kind: AuditErrorKind,
    ai: Option<String>,
    offset: Option<usize>,
    message: String,
}

impl AuditError {
    fn new(
        kind: AuditErrorKind,
        ai: Option<String>,
        offset: Option<usize>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            ai,
            offset,
            message: message.into(),
        }
    }

    /// Returns the blocking error category.
    #[must_use]
    pub const fn kind(&self) -> AuditErrorKind {
        self.kind
    }

    /// Returns the Application Identifier associated with this error, if any.
    #[must_use]
    pub fn ai(&self) -> Option<&str> {
        self.ai.as_deref()
    }

    /// Returns the zero-based byte offset of the error, if known.
    #[must_use]
    pub const fn offset(&self) -> Option<usize> {
        self.offset
    }

    /// Returns a human-readable explanation of the error.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Category of a non-blocking optimization or `FNC1` warning in [`Gs1AuditReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AuditWarningKind {
    /// Superfluous `FNC1 (0x1D)` separator after a predefined-length AI or repeated consecutively.
    SuperfluousFnc1,
    /// Trailing `FNC1 (0x1D)` separator at the end of the element string.
    TrailingFnc1,
    /// Predefined-length AI appears after a non-predefined-length AI (suboptimal Section 7.8.4 order).
    SuboptimalOrder,
}

impl fmt::Display for AuditWarningKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SuperfluousFnc1 => f.write_str("superfluous FNC1 (0x1D) separator"),
            Self::TrailingFnc1 => f.write_str("trailing FNC1 (0x1D) separator"),
            Self::SuboptimalOrder => f.write_str("suboptimal Section 7.8.4 AI ordering"),
        }
    }
}

/// Non-blocking optimization or `FNC1` warning collected during a GS1 audit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AuditWarning {
    kind: AuditWarningKind,
    ai: Option<String>,
    offset: Option<usize>,
    message: String,
}

impl AuditWarning {
    fn new(
        kind: AuditWarningKind,
        ai: Option<String>,
        offset: Option<usize>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            ai,
            offset,
            message: message.into(),
        }
    }

    /// Returns the warning category.
    #[must_use]
    pub const fn kind(&self) -> AuditWarningKind {
        self.kind
    }

    /// Returns the Application Identifier associated with this warning, if any.
    #[must_use]
    pub fn ai(&self) -> Option<&str> {
        self.ai.as_deref()
    }

    /// Returns the zero-based byte offset of the warning, if known.
    #[must_use]
    pub const fn offset(&self) -> Option<usize> {
        self.offset
    }

    /// Returns a human-readable explanation of the warning.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AuditWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Optional regulatory profile checked during a GS1 audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RegulatoryProfile {
    /// GS1 Sunrise 2027 profile (HTTPS Digital Link with AI `01` GTIN primary key).
    Sunrise2027,
    /// EU Battery Passport 2027 profile (Regulation (EU) 2023/1542).
    EuBatteryPassport2027 {
        /// Whether an AI `91` anti-counterfeit tag attribute is mandatory.
        require_auth_tag_91: bool,
    },
}

impl RegulatoryProfile {
    /// Returns the human-readable profile name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sunrise2027 => "Sunrise 2027",
            Self::EuBatteryPassport2027 { .. } => "EU Battery Passport 2027",
        }
    }
}

impl fmt::Display for RegulatoryProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Regulatory profile compliance result included in [`Gs1AuditReport`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProfileAuditResult {
    profile: RegulatoryProfile,
    compliant: bool,
    violations: Vec<String>,
}

impl ProfileAuditResult {
    /// Returns the regulatory profile that was evaluated.
    #[must_use]
    pub const fn profile(&self) -> RegulatoryProfile {
        self.profile
    }

    /// Returns `true` when every requirement of the regulatory profile is satisfied.
    #[must_use]
    pub const fn is_compliant(&self) -> bool {
        self.compliant
    }

    /// Returns all unmet requirements for this regulatory profile.
    #[must_use]
    pub fn violations(&self) -> &[String] {
        &self.violations
    }
}

/// Outcome of optional AI `91` `KMAC256` anti-counterfeit verification in [`Gs1AuditReport`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AuthTagAuditStatus {
    /// Embedded AI `91` tag verified in constant time via `zetik-crypto` `KMAC256`.
    Verified,
    /// Constant-time verification failed (tampered payload, wrong key, or forged tag).
    Failed {
        /// Human-readable verification failure description.
        reason: String,
    },
    /// No AI `91` element was present in the audited payload.
    MissingTag,
    /// AI `91` was duplicated, syntactically invalid, or accompanied by invalid elements.
    InvalidTag {
        /// Human-readable reason the AI `91` tag could not be verified.
        reason: String,
    },
}

impl AuthTagAuditStatus {
    /// Returns `true` only when the AI `91` `KMAC256` tag verified successfully.
    #[must_use]
    pub const fn is_verified(&self) -> bool {
        matches!(self, Self::Verified)
    }
}

/// Configuration options for [`audit_gs1_with_options`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Gs1AuditOptions<'a> {
    format: Option<Gs1InputFormat>,
    reference_year: Option<i32>,
    profile: Option<RegulatoryProfile>,
    auth_tag: Option<(&'a ShortAuthTagKey, TagBitLength)>,
}

impl<'a> Gs1AuditOptions<'a> {
    /// Creates default audit options (auto-detect format, `2000..=2099` date window).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            format: None,
            reference_year: None,
            profile: None,
            auth_tag: None,
        }
    }

    /// Forces the auditor to parse the input using `format` instead of auto-detecting.
    #[must_use]
    pub const fn with_format(mut self, format: Gs1InputFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// Configures an explicit GS1 Section 7.12 51-year sliding century reference year.
    #[must_use]
    pub const fn with_reference_year(mut self, reference_year: i32) -> Self {
        self.reference_year = Some(reference_year);
        self
    }

    /// Enables regulatory profile compliance evaluation (Sunrise 2027 or EU Battery Passport 2027).
    #[must_use]
    pub const fn with_profile(mut self, profile: RegulatoryProfile) -> Self {
        self.profile = Some(profile);
        self
    }

    /// Enables constant-time `KMAC256` verification of the embedded AI `91` authentication tag.
    #[must_use]
    pub const fn with_auth_tag_key(
        mut self,
        key: &'a ShortAuthTagKey,
        bit_length: TagBitLength,
    ) -> Self {
        self.auth_tag = Some((key, bit_length));
        self
    }
}

/// Complete single-pass audit report for a GS1 element string, HRI, or Digital Link URI.
///
/// Separates blocking syntax/normative field errors (`syntax_errors`), GS1
/// Section 4.14 inter-AI relational compliance diagnostics (`relation_diagnostics`),
/// non-blocking `FNC1`/ordering optimization warnings (`warnings`), optional
/// regulatory profile compliance (`profile_result`), and optional AI `91`
/// `KMAC256` verification (`auth_tag_status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gs1AuditReport {
    format: Gs1InputFormat,
    symbology: Option<AimSymbologyId>,
    elements: Vec<Gs1Element>,
    syntax_errors: Vec<AuditError>,
    relation_diagnostics: Vec<RelationDiagnostic>,
    warnings: Vec<AuditWarning>,
    profile_result: Option<ProfileAuditResult>,
    auth_tag_status: Option<AuthTagAuditStatus>,
    optimized: Option<EncodedGs1>,
    digital_link: Option<DigitalLinkUri>,
}

impl Gs1AuditReport {
    /// Returns the detected or explicitly configured input format.
    #[must_use]
    pub const fn format(&self) -> Gs1InputFormat {
        self.format
    }

    /// Returns the leading AIM symbology identifier (`]C1`, `]d2`, `]Q3`) if present.
    #[must_use]
    pub const fn symbology(&self) -> Option<AimSymbologyId> {
        self.symbology
    }

    /// Returns all individually valid GS1 elements extracted in input order.
    #[must_use]
    pub fn elements(&self) -> &[Gs1Element] {
        &self.elements
    }

    /// Returns all blocking syntax, dictionary, check-digit, date, and `FNC1` errors.
    #[must_use]
    pub fn syntax_errors(&self) -> &[AuditError] {
        &self.syntax_errors
    }

    /// Returns all GS1 Section 4.14 inter-AI relational compliance diagnostics.
    #[must_use]
    pub fn relation_diagnostics(&self) -> &[RelationDiagnostic] {
        &self.relation_diagnostics
    }

    /// Returns all non-blocking optimization and superfluous/trailing `FNC1` warnings.
    #[must_use]
    pub fn warnings(&self) -> &[AuditWarning] {
        &self.warnings
    }

    /// Returns the regulatory profile compliance result when a profile was requested.
    #[must_use]
    pub const fn profile_result(&self) -> Option<&ProfileAuditResult> {
        self.profile_result.as_ref()
    }

    /// Returns the AI `91` `KMAC256` verification outcome when key verification was requested.
    #[must_use]
    pub const fn auth_tag_status(&self) -> Option<&AuthTagAuditStatus> {
        self.auth_tag_status.as_ref()
    }

    /// Returns the Section 7.8.4-optimized [`EncodedGs1`] when no blocking errors occurred.
    #[must_use]
    pub const fn optimized(&self) -> Option<&EncodedGs1> {
        self.optimized.as_ref()
    }

    /// Returns the canonical [`DigitalLinkUri`] when a Digital Link URI passed all checks.
    #[must_use]
    pub const fn digital_link(&self) -> Option<&DigitalLinkUri> {
        self.digital_link.as_ref()
    }

    /// Returns `true` when zero blocking errors, relational violations, profile failures, or tag failures occurred.
    ///
    /// Non-blocking [`warnings`](Self::warnings) do not cause `is_valid()` to return `false`.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let profile_ok = self
            .profile_result
            .as_ref()
            .is_none_or(ProfileAuditResult::is_compliant);
        let auth_tag_ok = self
            .auth_tag_status
            .as_ref()
            .is_none_or(AuthTagAuditStatus::is_verified);

        self.syntax_errors.is_empty()
            && self.relation_diagnostics.is_empty()
            && profile_ok
            && auth_tag_ok
    }

    /// Returns `true` when at least one non-blocking optimization or `FNC1` warning was emitted.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// Auto-detects the [`Gs1InputFormat`] of an arbitrary GS1 string.
///
/// Strings beginning with `https://` or `http://` (ASCII case-insensitive) are
/// classified as [`Gs1InputFormat::DigitalLink`], strings beginning with `(` as
/// [`Gs1InputFormat::Hri`], and all other strings as
/// [`Gs1InputFormat::RawElementString`].
///
/// # Examples
///
/// ```
/// use zetik_gs1::{Gs1InputFormat, detect_gs1_format};
///
/// assert_eq!(detect_gs1_format("]C10109506000134352"), Gs1InputFormat::RawElementString);
/// assert_eq!(detect_gs1_format("(01)09506000134352"), Gs1InputFormat::Hri);
/// assert_eq!(
///     detect_gs1_format("https://id.gs1.org/01/09506000134352"),
///     Gs1InputFormat::DigitalLink
/// );
/// ```
#[must_use]
pub fn detect_gs1_format(input: impl AsRef<str>) -> Gs1InputFormat {
    let raw = input.as_ref();
    if has_http_scheme_prefix(raw) {
        Gs1InputFormat::DigitalLink
    } else if raw.starts_with('(') {
        Gs1InputFormat::Hri
    } else {
        Gs1InputFormat::RawElementString
    }
}

/// Audits a GS1 element string, HRI string, or Digital Link URI.
///
/// Uses default [`Gs1AuditOptions`], auto-detects the input format, and collects
/// every blocking error, relational diagnostic, and non-blocking warning in a
/// single pass.
///
/// # Examples
///
/// ```
/// use zetik_gs1::audit_gs1;
///
/// let report = audit_gs1("(01)09506000134352(10)LOT42");
/// assert!(report.is_valid());
/// assert_eq!(report.elements().len(), 2);
/// ```
#[must_use]
pub fn audit_gs1(input: impl AsRef<str>) -> Gs1AuditReport {
    audit_gs1_with_options(input, &Gs1AuditOptions::new())
}

/// Audits a GS1 payload in a single pass using explicit [`Gs1AuditOptions`].
///
/// Supports explicit format selection, GS1 Section 7.12 reference-year date
/// windowing, regulatory profile compliance (`Sunrise 2027`,
/// `EU Battery Passport 2027`), and constant-time AI `91` `KMAC256` verification.
#[must_use]
pub fn audit_gs1_with_options(
    input: impl AsRef<str>,
    options: &Gs1AuditOptions<'_>,
) -> Gs1AuditReport {
    let raw = input.as_ref();
    let format = options.format.unwrap_or_else(|| detect_gs1_format(raw));

    let mut ctx = AuditContext::new(options.reference_year);

    match format {
        Gs1InputFormat::RawElementString => parse_raw_element_string(raw, &mut ctx),
        Gs1InputFormat::Hri => parse_hri_string(raw, &mut ctx),
        Gs1InputFormat::DigitalLink => parse_digital_link_audit(raw, &mut ctx),
    }

    // Run Section 4.14 inter-AI relational checks across all recognized parsed pairs
    // so an element with a bad check digit does not trigger false missing-companion errors.
    let raw_pairs: Vec<(&str, &str)> = ctx
        .parsed_entries
        .iter()
        .filter(|entry| entry.spec.is_some())
        .map(|entry| (entry.ai.as_str(), entry.value.as_str()))
        .collect();
    let relation_diagnostics = validate_relations_raw(&raw_pairs);

    // Check Section 7.8.4 suboptimal ordering for raw element strings and HRI.
    if matches!(
        format,
        Gs1InputFormat::RawElementString | Gs1InputFormat::Hri
    ) {
        check_suboptimal_ordering(&ctx.parsed_entries, &mut ctx.warnings);
    }

    let profile_result = options
        .profile
        .map(|profile| evaluate_profile(profile, format, &ctx));

    let auth_tag_status = options
        .auth_tag
        .map(|(key, bit_length)| evaluate_auth_tag(key, bit_length, &ctx));

    let optimized = if ctx.syntax_errors.is_empty()
        && relation_diagnostics.is_empty()
        && !ctx.valid_elements.is_empty()
    {
        EncodedGs1::from_elements(ctx.valid_elements.clone()).ok()
    } else {
        None
    };

    let digital_link = if format == Gs1InputFormat::DigitalLink
        && ctx.syntax_errors.is_empty()
        && relation_diagnostics.is_empty()
    {
        match options.reference_year {
            Some(year) => DigitalLinkUri::parse_with_reference_year(raw, year).ok(),
            None => DigitalLinkUri::parse(raw).ok(),
        }
    } else {
        None
    };

    Gs1AuditReport {
        format,
        symbology: ctx.symbology,
        elements: ctx.valid_elements,
        syntax_errors: ctx.syntax_errors,
        relation_diagnostics,
        warnings: ctx.warnings,
        profile_result,
        auth_tag_status,
        optimized,
        digital_link,
    }
}

/// Internal record of a parsed `(AI, value)` pair before or regardless of field validity.
struct ParsedEntry {
    ai: String,
    value: String,
    offset: usize,
    spec: Option<AiSpec>,
    valid: bool,
    in_path: bool,
}

/// Accumulator passed through format parsers during a single audit pass.
struct AuditContext {
    reference_year: Option<i32>,
    symbology: Option<AimSymbologyId>,
    dl_scheme: Option<DigitalLinkScheme>,
    dl_primary_key: Option<DigitalLinkPrimaryKey>,
    parsed_entries: Vec<ParsedEntry>,
    valid_elements: Vec<Gs1Element>,
    syntax_errors: Vec<AuditError>,
    warnings: Vec<AuditWarning>,
}

impl AuditContext {
    const fn new(reference_year: Option<i32>) -> Self {
        Self {
            reference_year,
            symbology: None,
            dl_scheme: None,
            dl_primary_key: None,
            parsed_entries: Vec::new(),
            valid_elements: Vec::new(),
            syntax_errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn record_element(&mut self, ai: &str, value: &str, offset: usize, in_path: bool) {
        let spec = lookup_ai(ai);
        let result = match self.reference_year {
            Some(year) => Gs1Element::with_reference_year(ai, value, year),
            None => Gs1Element::new(ai, value),
        };

        match result {
            Ok(element) => {
                self.parsed_entries.push(ParsedEntry {
                    ai: ai.to_owned(),
                    value: value.to_owned(),
                    offset,
                    spec,
                    valid: true,
                    in_path,
                });
                self.valid_elements.push(element);
            }
            Err(err) => {
                self.parsed_entries.push(ParsedEntry {
                    ai: ai.to_owned(),
                    value: value.to_owned(),
                    offset,
                    spec,
                    valid: false,
                    in_path,
                });
                self.syntax_errors.push(map_gs1_error(&err, ai, offset));
            }
        }
    }
}

fn has_http_scheme_prefix(raw: &str) -> bool {
    raw.len() >= 8 && raw[..8].eq_ignore_ascii_case("https://")
        || raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("http://")
}

fn map_gs1_error(err: &Gs1Error, ai: &str, offset: usize) -> AuditError {
    let kind = match err {
        Gs1Error::UnknownAi { .. } => AuditErrorKind::UnknownAi,
        Gs1Error::InvalidLength { .. } => AuditErrorKind::InvalidLength,
        Gs1Error::InvalidCharacter { .. } => AuditErrorKind::InvalidCharacter,
        Gs1Error::InvalidCheckDigit { .. } | Gs1Error::InvalidCheckDigitInput { .. } => {
            AuditErrorKind::InvalidCheckDigit
        }
        Gs1Error::InvalidDate { .. } => AuditErrorKind::InvalidDate,
        Gs1Error::InvalidComponent { .. } | Gs1Error::InvalidDecimal { .. } => {
            AuditErrorKind::InvalidComponent
        }
        _ => AuditErrorKind::MalformedSyntax,
    };

    AuditError::new(kind, Some(ai.to_owned()), Some(offset), err.to_string())
}

fn strip_aim_prefix(raw: &str, ctx: &mut AuditContext) -> usize {
    if let Some(rest) = raw.strip_prefix("]C1") {
        let _ = rest;
        ctx.symbology = Some(AimSymbologyId::Gs1128);
        return 3;
    }
    if let Some(rest) = raw.strip_prefix("]d2") {
        let _ = rest;
        ctx.symbology = Some(AimSymbologyId::Gs1DataMatrix);
        return 3;
    }
    if let Some(rest) = raw.strip_prefix("]Q3") {
        let _ = rest;
        ctx.symbology = Some(AimSymbologyId::Gs1QrCode);
        return 3;
    }
    if raw.starts_with(']') {
        let prefix_len = nth_char_byte_offset(raw, 3).unwrap_or(raw.len());
        let found = &raw[..prefix_len];
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::MalformedSyntax,
            None,
            Some(0),
            format!(
                "unsupported AIM symbology identifier `{found}` (expected `]C1`, `]d2`, or `]Q3`)"
            ),
        ));
        return prefix_len;
    }
    0
}

fn parse_raw_element_string(raw: &str, ctx: &mut AuditContext) {
    if raw.is_empty() {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::EmptyInput,
            None,
            Some(0),
            "GS1 element string must not be empty",
        ));
        return;
    }

    let mut pos = strip_aim_prefix(raw, ctx);
    if pos >= raw.len() {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::EmptyInput,
            None,
            Some(pos),
            "GS1 element string contains no Application Identifiers after AIM prefix",
        ));
        return;
    }

    while pos < raw.len() {
        let remaining = &raw[pos..];

        // Leading or consecutive FNC1 separator is superfluous.
        if remaining.starts_with(FNC1_SEPARATOR) {
            ctx.warnings.push(AuditWarning::new(
                AuditWarningKind::SuperfluousFnc1,
                None,
                Some(pos),
                format!("superfluous FNC1 (0x1D) separator at byte offset {pos}"),
            ));
            pos += FNC1_SEPARATOR.len_utf8();
            continue;
        }

        let Some((ai, spec)) = match_ai_prefix(remaining) else {
            let unknown_token = extract_unknown_raw_ai(remaining);
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::UnknownAi,
                Some(unknown_token.to_owned()),
                Some(pos),
                format!(
                    "unknown GS1 Application Identifier `{unknown_token}` at byte offset {pos}"
                ),
            ));
            // Recover at the next FNC1 separator if present so subsequent AIs are still audited.
            if let Some(sep_idx) = remaining.find(FNC1_SEPARATOR) {
                pos += sep_idx + FNC1_SEPARATOR.len_utf8();
                continue;
            }
            break;
        };

        let ai_offset = pos;
        pos += ai.len();
        let val_remaining = &raw[pos..];

        if spec.is_predefined_length() {
            pos = consume_predefined_raw_value(ai, spec, ai_offset, val_remaining, pos, ctx);
        } else {
            pos = consume_delimited_raw_value(ai, spec, ai_offset, val_remaining, pos, ctx);
        }
    }
}

fn consume_predefined_raw_value(
    ai: &str,
    spec: AiSpec,
    ai_offset: usize,
    val_remaining: &str,
    mut pos: usize,
    ctx: &mut AuditContext,
) -> usize {
    let fixed_len = spec.max_len();
    let sep_in_prefix = val_remaining
        .char_indices()
        .take(fixed_len)
        .find(|&(_, ch)| ch == FNC1_SEPARATOR)
        .map(|(byte_idx, _)| byte_idx);

    if let Some(sep_byte) = sep_in_prefix {
        let value = &val_remaining[..sep_byte];
        ctx.record_element(ai, value, ai_offset, false);
        ctx.warnings.push(AuditWarning::new(
            AuditWarningKind::SuperfluousFnc1,
            Some(ai.to_owned()),
            Some(pos + sep_byte),
            format!(
                "superfluous FNC1 (0x1D) separator after predefined-length AI `{ai}` per GS1 Section 7.8.4"
            ),
        ));
        return pos + sep_byte + FNC1_SEPARATOR.len_utf8();
    }

    let take_bytes = nth_char_byte_offset(val_remaining, fixed_len).unwrap_or(val_remaining.len());
    let value = &val_remaining[..take_bytes];
    ctx.record_element(ai, value, ai_offset, false);
    pos += take_bytes;

    // Check for an immediate superfluous or trailing FNC1 after the predefined-length value.
    let after_val = &val_remaining[take_bytes..];
    if after_val.starts_with(FNC1_SEPARATOR) {
        let is_trailing = after_val.len() == FNC1_SEPARATOR.len_utf8();
        let (kind, msg) = if is_trailing {
            (
                AuditWarningKind::TrailingFnc1,
                format!(
                    "trailing FNC1 (0x1D) separator after predefined-length AI `{ai}` should be omitted per GS1 Section 7.8.4"
                ),
            )
        } else {
            (
                AuditWarningKind::SuperfluousFnc1,
                format!(
                    "superfluous FNC1 (0x1D) separator after predefined-length AI `{ai}` per GS1 Section 7.8.4"
                ),
            )
        };
        ctx.warnings
            .push(AuditWarning::new(kind, Some(ai.to_owned()), Some(pos), msg));
        pos += FNC1_SEPARATOR.len_utf8();
    }

    pos
}

fn consume_delimited_raw_value(
    ai: &str,
    spec: AiSpec,
    ai_offset: usize,
    val_remaining: &str,
    pos: usize,
    ctx: &mut AuditContext,
) -> usize {
    // Check non-predefined fixed-length AIs (e.g., 7001, 8001, 8018) BEFORE scanning
    // for a later FNC1 so a separator after a subsequent variable-length AI does not
    // mask a missing FNC1 right at the fixed-length boundary.
    if spec.is_fixed_length()
        && let Some(split_byte) = nth_char_byte_offset(val_remaining, spec.max_len())
        && split_byte < val_remaining.len()
        && !val_remaining[..split_byte].contains(FNC1_SEPARATOR)
        && !val_remaining[split_byte..].starts_with(FNC1_SEPARATOR)
        && let Some((next_ai, _)) = match_ai_prefix(&val_remaining[split_byte..])
    {
        let value = &val_remaining[..split_byte];
        ctx.record_element(ai, value, ai_offset, false);
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::MissingFnc1,
            Some(ai.to_owned()),
            Some(pos + split_byte),
            format!(
                "missing FNC1 (0x1D) separator between non-predefined-length AI `{ai}` and AI `{next_ai}` per GS1 Section 7.8.4"
            ),
        ));
        return pos + split_byte;
    }

    if let Some(sep_byte) = val_remaining.find(FNC1_SEPARATOR) {
        let value = &val_remaining[..sep_byte];
        ctx.record_element(ai, value, ai_offset, false);
        let after_sep = pos + sep_byte + FNC1_SEPARATOR.len_utf8();
        if sep_byte + FNC1_SEPARATOR.len_utf8() == val_remaining.len() {
            ctx.warnings.push(AuditWarning::new(
                AuditWarningKind::TrailingFnc1,
                Some(ai.to_owned()),
                Some(pos + sep_byte),
                format!(
                    "trailing FNC1 (0x1D) separator after AI `{ai}` should be omitted per GS1 Section 7.8.4"
                ),
            ));
        }
        return after_sep;
    }

    ctx.record_element(ai, val_remaining, ai_offset, false);
    pos + val_remaining.len()
}

fn extract_unknown_raw_ai(remaining: &str) -> &str {
    let digit_len = remaining
        .bytes()
        .take(4)
        .take_while(u8::is_ascii_digit)
        .count();
    if digit_len >= 2 {
        return &remaining[..digit_len];
    }
    let end = remaining.find(FNC1_SEPARATOR).unwrap_or(remaining.len());
    let capped = nth_char_byte_offset(&remaining[..end], 8).unwrap_or(end);
    &remaining[..capped]
}

fn parse_hri_string(raw: &str, ctx: &mut AuditContext) {
    if raw.is_empty() {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::EmptyInput,
            None,
            Some(0),
            "GS1 HRI string must not be empty",
        ));
        return;
    }

    if !raw.starts_with('(') {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::MalformedSyntax,
            None,
            Some(0),
            "parenthesized GS1 HRI string must start with `(`",
        ));
        return;
    }

    let mut pos = 0;
    while pos < raw.len() {
        let remaining = &raw[pos..];
        let ai_offset = pos;

        if !remaining.starts_with('(') {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::MalformedSyntax,
                None,
                Some(pos),
                format!("expected `(` starting a GS1 AI at byte offset {pos}"),
            ));
            break;
        }

        let after_open = &remaining[1..];
        let Some(close_rel) = after_open.find(')') else {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::MalformedSyntax,
                None,
                Some(pos),
                format!("unclosed `(` in GS1 HRI at byte offset {pos}"),
            ));
            break;
        };

        let ai = &after_open[..close_rel];
        let val_start = pos + 1 + close_rel + 1;
        let val_remaining = &raw[val_start..];
        let val_len = find_next_hri_ai_start(val_remaining).unwrap_or(val_remaining.len());
        let value = &val_remaining[..val_len];

        if ai.is_empty() {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::MalformedSyntax,
                None,
                Some(ai_offset),
                format!("empty AI code `()` in GS1 HRI at byte offset {ai_offset}"),
            ));
        } else {
            ctx.record_element(ai, value, ai_offset, false);
        }

        pos = val_start + val_len;
    }
}

/// Finds the byte offset of the next parenthesized 2-to-4-digit AI delimiter in HRI text.
///
/// Preserves legal CSET 82 parentheses inside values (such as `LOT(1)` or `SER(A)`) while
/// still delimiting both known and unknown numeric AIs (such as `(21)` or `(9999)`).
fn find_next_hri_ai_start(val_remaining: &str) -> Option<usize> {
    let bytes = val_remaining.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'(' {
            let after_open = &bytes[idx + 1..];
            let digit_count = after_open
                .iter()
                .take(4)
                .take_while(|b| b.is_ascii_digit())
                .count();
            if (2..=4).contains(&digit_count) && after_open.get(digit_count) == Some(&b')') {
                return Some(idx);
            }
        }
        idx += 1;
    }
    None
}

fn parse_digital_link_audit(raw: &str, ctx: &mut AuditContext) {
    if raw.is_empty() {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::EmptyInput,
            None,
            Some(0),
            "GS1 Digital Link URI must not be empty",
        ));
        return;
    }

    // Strip any forbidden URI fragment while recording the error so remaining segments are audited.
    let without_fragment = if let Some((before_hash, _)) = raw.split_once('#') {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(before_hash.len()),
            "URI fragments (`#`) are not permitted in GS1 Digital Link URIs",
        ));
        before_hash
    } else {
        raw
    };

    let Some((scheme_raw, rest)) = without_fragment.split_once("://") else {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(0),
            "malformed GS1 Digital Link URI: missing `://` scheme separator",
        ));
        return;
    };

    if scheme_raw.eq_ignore_ascii_case("https") {
        ctx.dl_scheme = Some(DigitalLinkScheme::Https);
    } else if scheme_raw.eq_ignore_ascii_case("http") {
        ctx.dl_scheme = Some(DigitalLinkScheme::Http);
    } else {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(0),
            format!(
                "unsupported GS1 Digital Link URI scheme `{scheme_raw}` (expected `https` or `http`)"
            ),
        ));
    }

    let authority_offset = scheme_raw.len() + 3;
    let Some(path_start) = rest.find('/') else {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(authority_offset),
            "malformed GS1 Digital Link URI: missing path after domain",
        ));
        return;
    };

    let domain_raw = &rest[..path_start];
    if let Err(err) = validate_and_normalize_domain(domain_raw) {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(authority_offset),
            err.to_string(),
        ));
    }

    let path_offset = authority_offset + path_start;
    let path_and_query = &rest[path_start..];
    let (path, query_opt) = match path_and_query.split_once('?') {
        Some((path, query)) => {
            if query.is_empty() {
                ctx.syntax_errors.push(AuditError::new(
                    AuditErrorKind::DigitalLinkSyntax,
                    None,
                    Some(path_offset + path.len()),
                    "malformed GS1 Digital Link URI: empty query string after `?`",
                ));
                (path, None)
            } else {
                (path, Some((query, path_offset + path.len() + 1)))
            }
        }
        None => (path_and_query, None),
    };

    parse_digital_link_path_audit(path, path_offset, ctx);

    if let Some((query, query_offset)) = query_opt {
        parse_digital_link_query_audit(query, query_offset, ctx);
    }
}

fn parse_digital_link_path_audit(path: &str, path_offset: usize, ctx: &mut AuditContext) {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    if trimmed.is_empty() {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(path_offset),
            "GS1 Digital Link path contains no primary identification key",
        ));
        return;
    }

    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.iter().any(|s| s.is_empty()) {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(path_offset),
            "GS1 Digital Link path must not contain empty segments or a trailing slash",
        ));
    }
    if !segments.len().is_multiple_of(2) {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            None,
            Some(path_offset),
            "GS1 Digital Link path must consist of `/<ai>/<value>` pairs",
        ));
    }

    let mut seg_offset = path_offset + 1;
    let mut prev_rank: Option<usize> = None;
    let mut prev_ai: Option<&str> = None;

    for (pair_idx, &[ai, raw_val]) in segments.as_chunks::<2>().0.iter().enumerate() {
        let pair_offset = seg_offset;
        seg_offset += ai.len() + 1 + raw_val.len() + 1;

        if ai.is_empty() || raw_val.is_empty() {
            continue;
        }

        if pair_idx == 0 {
            if let Some(pk) = DigitalLinkPrimaryKey::from_ai(ai) {
                ctx.dl_primary_key = Some(pk);
            } else {
                ctx.syntax_errors.push(AuditError::new(
                    AuditErrorKind::DigitalLinkSyntax,
                    Some(ai.to_owned()),
                    Some(pair_offset),
                    format!("AI `{ai}` is not a valid GS1 Digital Link primary identification key"),
                ));
            }
        } else if let Some(pk) = ctx.dl_primary_key {
            audit_qualifier_order(pk, ai, pair_offset, &mut prev_rank, &mut prev_ai, ctx);
        }

        match percent_decode(raw_val) {
            Ok(decoded) => ctx.record_element(ai, &decoded, pair_offset, true),
            Err(err) => push_percent_decode_error(&err, ai, pair_offset, ctx),
        }
    }
}

fn audit_qualifier_order<'a>(
    primary_key: DigitalLinkPrimaryKey,
    qual_ai: &'a str,
    offset: usize,
    prev_rank: &mut Option<usize>,
    prev_ai: &mut Option<&'a str>,
    ctx: &mut AuditContext,
) {
    if !primary_key.is_qualifier(qual_ai) {
        ctx.syntax_errors.push(AuditError::new(
            AuditErrorKind::DigitalLinkSyntax,
            Some(qual_ai.to_owned()),
            Some(offset),
            format!(
                "AI `{qual_ai}` is not a valid path qualifier for primary key `{}`",
                primary_key.ai()
            ),
        ));
        return;
    }

    if primary_key == DigitalLinkPrimaryKey::Gtin {
        if let Some(previous) = *prev_ai
            && previous != qual_ai
            && (previous == "235" || qual_ai == "235")
        {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::DigitalLinkSyntax,
                Some(qual_ai.to_owned()),
                Some(offset),
                format!(
                    "conflicting path qualifiers `{previous}` and `{qual_ai}` for primary key `01`"
                ),
            ));
            return;
        }
        if qual_ai == "235" {
            *prev_ai = Some("235");
            return;
        }
    }

    if let Some(rank) = primary_key
        .qualifier_order()
        .iter()
        .position(|&candidate| candidate == qual_ai)
    {
        if let (Some(previous_rank), Some(previous_ai)) = (*prev_rank, *prev_ai)
            && rank < previous_rank
        {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::DigitalLinkSyntax,
                Some(qual_ai.to_owned()),
                Some(offset),
                format!(
                    "path qualifier `{qual_ai}` appeared out of order after `{previous_ai}` for primary key `{}`",
                    primary_key.ai()
                ),
            ));
        }
        *prev_rank = Some(rank);
        *prev_ai = Some(qual_ai);
    }
}

fn parse_digital_link_query_audit(query: &str, query_offset: usize, ctx: &mut AuditContext) {
    let mut cur_offset = query_offset;

    for param in query.split('&') {
        let param_offset = cur_offset;
        cur_offset += param.len() + 1;

        let Some((ai, raw_val)) = param.split_once('=') else {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::DigitalLinkSyntax,
                None,
                Some(param_offset),
                format!("malformed GS1 Digital Link query parameter `{param}`: missing `=`"),
            ));
            continue;
        };

        if ai.is_empty() || raw_val.is_empty() {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::DigitalLinkSyntax,
                None,
                Some(param_offset),
                format!("malformed GS1 Digital Link query parameter `{param}`: empty key or value"),
            ));
            continue;
        }

        if let Some(pk) = ctx.dl_primary_key
            && pk.is_qualifier(ai)
        {
            ctx.syntax_errors.push(AuditError::new(
                AuditErrorKind::DigitalLinkSyntax,
                Some(ai.to_owned()),
                Some(param_offset),
                format!(
                    "path qualifier `{ai}` for primary key `{}` must appear in the URI path, not the query string",
                    pk.ai()
                ),
            ));
        }

        match percent_decode(raw_val) {
            Ok(decoded) => ctx.record_element(ai, &decoded, param_offset, false),
            Err(err) => push_percent_decode_error(&err, ai, param_offset, ctx),
        }
    }
}

fn push_percent_decode_error(
    err: &DigitalLinkError,
    ai: &str,
    offset: usize,
    ctx: &mut AuditContext,
) {
    ctx.syntax_errors.push(AuditError::new(
        AuditErrorKind::DigitalLinkSyntax,
        Some(ai.to_owned()),
        Some(offset),
        err.to_string(),
    ));
}

fn check_suboptimal_ordering(entries: &[ParsedEntry], warnings: &mut Vec<AuditWarning>) {
    let mut first_non_predefined_ai: Option<&str> = None;

    for entry in entries {
        let Some(spec) = entry.spec else {
            continue;
        };

        if !spec.is_predefined_length() {
            if first_non_predefined_ai.is_none() {
                first_non_predefined_ai = Some(entry.ai.as_str());
            }
        } else if let Some(preceding_ai) = first_non_predefined_ai {
            warnings.push(AuditWarning::new(
                AuditWarningKind::SuboptimalOrder,
                Some(entry.ai.clone()),
                Some(entry.offset),
                format!(
                    "predefined-length AI `{}` appears after non-predefined-length AI `{preceding_ai}`; placing predefined-length AIs first eliminates unnecessary FNC1 (0x1D) separators per GS1 Section 7.8.4",
                    entry.ai
                ),
            ));
        }
    }
}

fn evaluate_profile(
    profile: RegulatoryProfile,
    format: Gs1InputFormat,
    ctx: &AuditContext,
) -> ProfileAuditResult {
    let mut violations = Vec::new();

    if format != Gs1InputFormat::DigitalLink {
        violations.push(format!(
            "{} requires an uncompressed HTTPS GS1 Digital Link URI (got {})",
            profile.name(),
            format
        ));
    } else if ctx.dl_scheme != Some(DigitalLinkScheme::Https) {
        let got = ctx
            .dl_scheme
            .map_or("invalid scheme", DigitalLinkScheme::as_str);
        violations.push(format!("HTTPS transport is required (got `{got}`)"));
    }

    let has_valid_gtin = ctx
        .parsed_entries
        .iter()
        .any(|e| e.ai == "01" && e.valid && (format != Gs1InputFormat::DigitalLink || e.in_path));

    if format == Gs1InputFormat::DigitalLink {
        if ctx.dl_primary_key != Some(DigitalLinkPrimaryKey::Gtin) {
            let got = ctx.dl_primary_key.map_or("none", DigitalLinkPrimaryKey::ai);
            violations.push(format!(
                "primary key AI `01` (GTIN) is required (got `{got}`)"
            ));
        } else if !has_valid_gtin {
            violations.push("primary key AI `01` (GTIN) must be valid".to_owned());
        }
    } else if !has_valid_gtin {
        violations.push("valid AI `01` (GTIN) is required".to_owned());
    }

    if let RegulatoryProfile::EuBatteryPassport2027 {
        require_auth_tag_91,
    } = profile
    {
        let has_valid_serial = ctx.parsed_entries.iter().any(|e| {
            e.ai == "21" && e.valid && (format != Gs1InputFormat::DigitalLink || e.in_path)
        });
        if !has_valid_serial {
            violations.push("valid unit serial number AI `21` is required".to_owned());
        }

        if require_auth_tag_91 {
            let has_valid_tag_91 = ctx
                .parsed_entries
                .iter()
                .any(|e| e.ai == AUTH_TAG_AI && e.valid);
            if !has_valid_tag_91 {
                violations.push("valid anti-counterfeit tag AI `91` is required".to_owned());
            }
        }
    }

    ProfileAuditResult {
        profile,
        compliant: violations.is_empty(),
        violations,
    }
}

fn evaluate_auth_tag(
    key: &ShortAuthTagKey,
    bit_length: TagBitLength,
    ctx: &AuditContext,
) -> AuthTagAuditStatus {
    let tag_entries: Vec<&ParsedEntry> = ctx
        .parsed_entries
        .iter()
        .filter(|e| e.ai == AUTH_TAG_AI)
        .collect();

    if tag_entries.is_empty() {
        return AuthTagAuditStatus::MissingTag;
    }
    if tag_entries.len() > 1 {
        return AuthTagAuditStatus::InvalidTag {
            reason: "multiple AI 91 authentication tag elements present".to_owned(),
        };
    }
    if !tag_entries[0].valid {
        return AuthTagAuditStatus::InvalidTag {
            reason: "AI 91 authentication tag element failed GS1 syntax validation".to_owned(),
        };
    }
    if ctx.valid_elements.len() != ctx.parsed_entries.len() {
        return AuthTagAuditStatus::InvalidTag {
            reason: "cannot verify AI 91 tag while other GS1 elements contain syntax errors"
                .to_owned(),
        };
    }

    match verify_elements_auth_tag(key, &ctx.valid_elements, bit_length) {
        Ok(()) => AuthTagAuditStatus::Verified,
        Err(Gs1Error::AuthTagVerificationFailed) => AuthTagAuditStatus::Failed {
            reason: Gs1Error::AuthTagVerificationFailed.to_string(),
        },
        Err(other) => AuthTagAuditStatus::InvalidTag {
            reason: other.to_string(),
        },
    }
}

/// Returns the byte offset after the `n`-th Unicode scalar value in `s`.
fn nth_char_byte_offset(s: &str, n: usize) -> Option<usize> {
    if n == 0 {
        return Some(0);
    }
    let mut count = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        count += 1;
        if count == n {
            return Some(byte_idx + ch.len_utf8());
        }
    }
    None
}
