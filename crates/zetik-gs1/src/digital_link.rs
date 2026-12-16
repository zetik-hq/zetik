//! Uncompressed GS1 Digital Link 1.3 URI builder, parser, and profile validators.
//!
//! This module implements canonical uncompressed GS1 Digital Link 1.3 URI
//! construction and parsing across all eleven official GS1 primary
//! identification keys (`01`, `00`, `8003`, `8004`, `414`, `417`, `253`,
//! `255`, `8010`, `8017`, `8018`), strict path qualifier ordering, sorted
//! query data attributes, RFC 3986 percent-encoding, and regulatory profile
//! validation for GS1 Sunrise 2027 and the EU Battery Passport 2027
//! (Regulation (EU) 2023/1542).

// Rust guideline compliant 2026-10-09

use crate::element::Gs1Element;
use crate::error::Gs1Error;
use core::fmt;
use core::str::FromStr;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Uppercase hexadecimal alphabet used for canonical RFC 3986 percent-encoding.
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

/// Maximum total byte length of a DNS hostname per RFC 1035.
const MAX_HOST_LEN: usize = 253;

/// Maximum byte length of a single DNS label per RFC 1035.
const MAX_LABEL_LEN: usize = 63;

/// URI transport scheme permitted in uncompressed GS1 Digital Link 1.3 URIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DigitalLinkScheme {
    /// Secure HTTPS transport (`https://`), required by Sunrise 2027 and EU DPP.
    #[default]
    Https,
    /// Unencrypted HTTP transport (`http://`), accepted for legacy parsing.
    Http,
}

impl DigitalLinkScheme {
    /// Returns the lowercase canonical URI scheme string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Https => "https",
            Self::Http => "http",
        }
    }
}

impl fmt::Display for DigitalLinkScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Official GS1 Digital Link 1.3 primary identification key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DigitalLinkPrimaryKey {
    /// Global Trade Item Number (AI `01`).
    Gtin,
    /// Serial Shipping Container Code (AI `00`).
    Sscc,
    /// Global Returnable Asset Identifier (AI `8003`).
    Grai,
    /// Global Individual Asset Identifier (AI `8004`).
    Giai,
    /// Identification of a Physical Location — GLN (AI `414`).
    Gln,
    /// Party Global Location Number — PGLN (AI `417`).
    Pgln,
    /// Global Document Type Identifier (AI `253`).
    Gdti,
    /// Global Coupon Number (AI `255`).
    Gcn,
    /// Component / Part Identifier (AI `8010`).
    Cpid,
    /// Global Service Relation Number — Provider (AI `8017`).
    GsrnProvider,
    /// Global Service Relation Number — Recipient (AI `8018`).
    GsrnRecipient,
}

impl DigitalLinkPrimaryKey {
    /// All eleven official GS1 Digital Link 1.3 primary identification keys.
    pub const ALL: [Self; 11] = [
        Self::Gtin,
        Self::Sscc,
        Self::Grai,
        Self::Giai,
        Self::Gln,
        Self::Pgln,
        Self::Gdti,
        Self::Gcn,
        Self::Cpid,
        Self::GsrnProvider,
        Self::GsrnRecipient,
    ];

    /// Returns the GS1 Application Identifier code for this primary key.
    #[must_use]
    pub const fn ai(self) -> &'static str {
        match self {
            Self::Gtin => "01",
            Self::Sscc => "00",
            Self::Grai => "8003",
            Self::Giai => "8004",
            Self::Gln => "414",
            Self::Pgln => "417",
            Self::Gdti => "253",
            Self::Gcn => "255",
            Self::Cpid => "8010",
            Self::GsrnProvider => "8017",
            Self::GsrnRecipient => "8018",
        }
    }

    /// Resolves a GS1 Application Identifier code into a [`DigitalLinkPrimaryKey`].
    #[must_use]
    pub fn from_ai(ai: &str) -> Option<Self> {
        match ai {
            "01" => Some(Self::Gtin),
            "00" => Some(Self::Sscc),
            "8003" => Some(Self::Grai),
            "8004" => Some(Self::Giai),
            "414" => Some(Self::Gln),
            "417" => Some(Self::Pgln),
            "253" => Some(Self::Gdti),
            "255" => Some(Self::Gcn),
            "8010" => Some(Self::Cpid),
            "8017" => Some(Self::GsrnProvider),
            "8018" => Some(Self::GsrnRecipient),
            _ => None,
        }
    }

    /// Returns the normative path qualifier hierarchy for this primary key.
    ///
    /// For [`DigitalLinkPrimaryKey::Gtin`] (`01`), the standard qualifier chain
    /// is `["22", "10", "21"]`; AI `235` (TPX) is additionally accepted as an
    /// exclusive single qualifier when none of `22`, `10`, or `21` are present.
    #[must_use]
    pub const fn qualifier_order(self) -> &'static [&'static str] {
        match self {
            Self::Gtin => &["22", "10", "21"],
            Self::Gln => &["254"],
            Self::Cpid => &["8011"],
            Self::GsrnProvider | Self::GsrnRecipient => &["8019"],
            Self::Sscc | Self::Grai | Self::Giai | Self::Pgln | Self::Gdti | Self::Gcn => &[],
        }
    }

    /// Returns `true` if `ai` is a valid path qualifier for this primary key.
    #[must_use]
    pub fn is_qualifier(self, ai: &str) -> bool {
        if self == Self::Gtin && ai == "235" {
            return true;
        }
        self.qualifier_order().contains(&ai)
    }
}

impl fmt::Display for DigitalLinkPrimaryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.ai())
    }
}

/// Errors returned by GS1 Digital Link 1.3 building, parsing, and profile checks.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DigitalLinkError {
    /// URI scheme is neither `https` nor `http`.
    #[error("unsupported GS1 Digital Link URI scheme `{scheme}` (expected `https` or `http`)")]
    InvalidScheme {
        /// Offending URI scheme.
        scheme: String,
    },

    /// Resolver domain (authority) is empty or violates host/port syntax rules.
    #[error("invalid GS1 Digital Link domain `{domain}`: {reason}")]
    InvalidDomain {
        /// Offending domain string.
        domain: String,
        /// Human-readable reason the domain was rejected.
        reason: String,
    },

    /// URI syntax violates uncompressed GS1 Digital Link 1.3 structure.
    #[error("malformed GS1 Digital Link URI: {reason}")]
    MalformedUri {
        /// Human-readable description of the syntax error.
        reason: String,
    },

    /// Builder input contained no GS1 Digital Link primary identification key.
    #[error("GS1 Digital Link requires a primary identification key")]
    MissingPrimaryKey,

    /// Builder input contained multiple primary keys without explicit selection.
    #[error(
        "ambiguous GS1 Digital Link primary keys `{first}` and `{second}`; select one explicitly"
    )]
    MultiplePrimaryKeys {
        /// First primary identification key AI encountered.
        first: String,
        /// Second primary identification key AI encountered.
        second: String,
    },

    /// First path AI is not an official GS1 Digital Link primary key.
    #[error("AI `{ai}` is not a valid GS1 Digital Link primary identification key")]
    InvalidPrimaryKey {
        /// Offending AI code.
        ai: String,
    },

    /// Path contains an AI that is not a permitted qualifier for the primary key.
    #[error("AI `{ai}` is not a valid path qualifier for primary key `{primary_key}`")]
    InvalidQualifier {
        /// Primary identification key AI.
        primary_key: String,
        /// Offending qualifier AI.
        ai: String,
    },

    /// Path qualifier appeared out of GS1 normative hierarchy order.
    #[error(
        "path qualifier `{ai}` appeared out of order after `{previous}` for primary key `{primary_key}`"
    )]
    OutOfOrderQualifier {
        /// Primary identification key AI.
        primary_key: String,
        /// Out-of-order qualifier AI.
        ai: String,
        /// Preceding qualifier AI in the path.
        previous: String,
    },

    /// Mutually exclusive path qualifiers were combined (for example `235` with `10`).
    #[error("conflicting path qualifiers `{first}` and `{second}` for primary key `{primary_key}`")]
    ConflictingQualifiers {
        /// Primary identification key AI.
        primary_key: String,
        /// First qualifier AI.
        first: String,
        /// Conflicting qualifier AI.
        second: String,
    },

    /// Path qualifier appeared in the query string instead of the URI path.
    #[error(
        "path qualifier `{ai}` for primary key `{primary_key}` must appear in the URI path, not the query string"
    )]
    QualifierInQuery {
        /// Primary identification key AI.
        primary_key: String,
        /// Misplaced qualifier AI.
        ai: String,
    },

    /// The same GS1 Application Identifier appeared more than once.
    #[error("duplicate GS1 Application Identifier `{ai}` in Digital Link")]
    DuplicateAi {
        /// Duplicated AI code.
        ai: String,
    },

    /// A path segment or query value contained invalid RFC 3986 percent-encoding.
    #[error("invalid RFC 3986 percent-encoding in `{segment}` at byte offset {position}")]
    InvalidPercentEncoding {
        /// Raw percent-encoded segment or value.
        segment: String,
        /// Zero-based byte offset where decoding failed.
        position: usize,
    },

    /// Valid GS1 Digital Link URI failed a regulatory profile check.
    #[error("{profile} profile violation: {reason}")]
    ProfileViolation {
        /// Regulatory profile identifier.
        profile: &'static str,
        /// Human-readable description of the unmet requirement.
        reason: String,
    },

    /// Underlying GS1 AI element failed normative dictionary, check-digit, or date validation.
    #[error(transparent)]
    Gs1(#[from] Gs1Error),
}

/// Validated, canonical uncompressed GS1 Digital Link 1.3 URI.
///
/// Every `DigitalLinkUri` guarantees a valid transport scheme (`https` or
/// `http`), a normalized RFC 3986 host authority, an official GS1 primary
/// identification key, strictly ordered path qualifiers, sorted query
/// attributes, and RFC 3986 percent-encoded canonical serialization.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DigitalLinkUri {
    scheme: DigitalLinkScheme,
    domain: String,
    primary_key: DigitalLinkPrimaryKey,
    primary_element: Gs1Element,
    qualifiers: Vec<Gs1Element>,
    attributes: Vec<Gs1Element>,
    canonical_uri: String,
}

impl DigitalLinkUri {
    /// Creates a [`DigitalLinkBuilder`] targeting `domain` over HTTPS.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::DigitalLinkUri;
    ///
    /// let uri = DigitalLinkUri::builder("id.gs1.org")
    ///     .element("01", "09506000134352")
    ///     .element("21", "SER123")
    ///     .element("10", "LOT42")
    ///     .build()
    ///     .expect("valid Digital Link");
    ///
    /// assert_eq!(
    ///     uri.as_str(),
    ///     "https://id.gs1.org/01/09506000134352/10/LOT42/21/SER123"
    /// );
    /// ```
    #[must_use]
    pub fn builder(domain: impl Into<String>) -> DigitalLinkBuilder {
        DigitalLinkBuilder {
            scheme: None,
            domain: domain.into(),
            primary_key_override: None,
            reference_year: None,
            entries: Vec::new(),
        }
    }

    /// Parses and validates an uncompressed GS1 Digital Link 1.3 URI.
    ///
    /// Uses the default `2000..=2099` date window for `YYMMDD` AIs.
    ///
    /// # Errors
    ///
    /// Returns [`DigitalLinkError`] if the scheme, domain, path structure,
    /// primary key, qualifier hierarchy, percent-encoding, or any GS1 element
    /// value is invalid.
    pub fn parse(uri: impl AsRef<str>) -> Result<Self, DigitalLinkError> {
        parse_digital_link_internal(uri.as_ref(), None)
    }

    /// Parses an uncompressed GS1 Digital Link 1.3 URI with an explicit date reference year.
    ///
    /// # Errors
    ///
    /// Returns [`DigitalLinkError`] for any syntax, qualifier, encoding, or GS1
    /// validation failure under the GS1 Section 7.12 51-year sliding window.
    pub fn parse_with_reference_year(
        uri: impl AsRef<str>,
        reference_year: i32,
    ) -> Result<Self, DigitalLinkError> {
        parse_digital_link_internal(uri.as_ref(), Some(reference_year))
    }

    /// Returns the transport scheme (`https` or `http`).
    #[must_use]
    pub const fn scheme(&self) -> DigitalLinkScheme {
        self.scheme
    }

    /// Returns the canonical lowercase resolver domain (including optional `:port`).
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.domain
    }

    /// Returns the primary identification key classification.
    #[must_use]
    pub const fn primary_key(&self) -> DigitalLinkPrimaryKey {
        self.primary_key
    }

    /// Returns the validated primary identification key element.
    #[must_use]
    pub fn primary_element(&self) -> &Gs1Element {
        &self.primary_element
    }

    /// Returns the validated path qualifiers in strict GS1 normative hierarchy order.
    #[must_use]
    pub fn qualifiers(&self) -> &[Gs1Element] {
        &self.qualifiers
    }

    /// Returns the validated non-qualifier data attributes sorted by ascending AI code.
    #[must_use]
    pub fn attributes(&self) -> &[Gs1Element] {
        &self.attributes
    }

    /// Returns all validated elements in canonical order: primary key, qualifiers, then attributes.
    #[must_use]
    pub fn elements(&self) -> Vec<Gs1Element> {
        let mut out = Vec::with_capacity(1 + self.qualifiers.len() + self.attributes.len());
        out.push(self.primary_element.clone());
        out.extend(self.qualifiers.iter().cloned());
        out.extend(self.attributes.iter().cloned());
        out
    }

    /// Looks up a validated GS1 element by Application Identifier code.
    #[must_use]
    pub fn get(&self, ai: &str) -> Option<&Gs1Element> {
        if self.primary_element.ai() == ai {
            return Some(&self.primary_element);
        }
        if let Some(found) = self.qualifiers.iter().find(|e| e.ai() == ai) {
            return Some(found);
        }
        self.attributes.iter().find(|e| e.ai() == ai)
    }

    /// Returns the canonical uncompressed GS1 Digital Link 1.3 URI string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.canonical_uri
    }
}

impl fmt::Display for DigitalLinkUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical_uri)
    }
}

impl AsRef<str> for DigitalLinkUri {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl FromStr for DigitalLinkUri {
    type Err = DigitalLinkError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for DigitalLinkUri {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for DigitalLinkUri {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Deferred element entry held by [`DigitalLinkBuilder`] until `.build()`.
#[derive(Debug, Clone)]
enum BuilderEntry {
    Raw { ai: String, value: String },
    Validated(Gs1Element),
}

/// Fluent builder for canonical uncompressed GS1 Digital Link 1.3 URIs.
///
/// Per Rust builder guidelines, individual setter methods are infallible and
/// all domain, GS1 element, primary-key, and qualifier checks execute in
/// [`DigitalLinkBuilder::build`].
#[derive(Debug, Clone)]
pub struct DigitalLinkBuilder {
    scheme: Option<DigitalLinkScheme>,
    domain: String,
    primary_key_override: Option<DigitalLinkPrimaryKey>,
    reference_year: Option<i32>,
    entries: Vec<BuilderEntry>,
}

impl DigitalLinkBuilder {
    /// Sets the URI transport scheme (defaults to [`DigitalLinkScheme::Https`]).
    #[must_use]
    pub const fn scheme(mut self, scheme: DigitalLinkScheme) -> Self {
        self.scheme = Some(scheme);
        self
    }

    /// Explicitly selects which primary identification key anchors the URI path.
    ///
    /// Useful when an element set includes more than one GS1 key AI (for
    /// example both `01` GTIN and `414` GLN) so the remaining key is emitted
    /// as a query attribute.
    #[must_use]
    pub const fn primary_key(mut self, primary_key: DigitalLinkPrimaryKey) -> Self {
        self.primary_key_override = Some(primary_key);
        self
    }

    /// Sets a deterministic GS1 Section 7.12 reference year for `YYMMDD` date AIs.
    #[must_use]
    pub const fn reference_year(mut self, reference_year: i32) -> Self {
        self.reference_year = Some(reference_year);
        self
    }

    /// Appends a raw `(ai, value)` pair to be validated during [`Self::build`].
    #[must_use]
    pub fn element(mut self, ai: impl Into<String>, value: impl Into<String>) -> Self {
        self.entries.push(BuilderEntry::Raw {
            ai: ai.into(),
            value: value.into(),
        });
        self
    }

    /// Appends an already-validated [`Gs1Element`].
    #[must_use]
    pub fn validated_element(mut self, element: Gs1Element) -> Self {
        self.entries.push(BuilderEntry::Validated(element));
        self
    }

    /// Appends multiple already-validated [`Gs1Element`] values.
    #[must_use]
    pub fn elements<I>(mut self, elements: I) -> Self
    where
        I: IntoIterator<Item = Gs1Element>,
    {
        for element in elements {
            self.entries.push(BuilderEntry::Validated(element));
        }
        self
    }

    /// Validates all fields and constructs a canonical [`DigitalLinkUri`].
    ///
    /// Path qualifiers are automatically ordered per GS1 Digital Link 1.3,
    /// non-qualifier data attributes are sorted by ascending AI code, and
    /// values are percent-encoded per RFC 3986.
    ///
    /// # Errors
    ///
    /// Returns [`DigitalLinkError`] if the domain is invalid, any GS1 element
    /// fails validation, an AI is duplicated, no primary key is present,
    /// multiple primary keys are supplied without `.primary_key(...)`, or
    /// mutually exclusive qualifiers (`235` with `22`/`10`/`21`) are combined.
    pub fn build(self) -> Result<DigitalLinkUri, DigitalLinkError> {
        let (inferred_scheme, domain) = parse_builder_domain(&self.domain)?;
        let scheme = self
            .scheme
            .or(inferred_scheme)
            .unwrap_or(DigitalLinkScheme::Https);
        let validated = resolve_builder_entries(self.entries, self.reference_year)?;

        let (primary_key, primary_index) =
            select_primary_key(&validated, self.primary_key_override)?;

        let mut primary_element: Option<Gs1Element> = None;
        let mut raw_qualifiers: Vec<Gs1Element> = Vec::new();
        let mut attributes: Vec<Gs1Element> = Vec::new();

        for (index, element) in validated.into_iter().enumerate() {
            if index == primary_index {
                primary_element = Some(element);
            } else if primary_key.is_qualifier(element.ai()) {
                raw_qualifiers.push(element);
            } else {
                attributes.push(element);
            }
        }

        let primary_element = primary_element.ok_or(DigitalLinkError::MissingPrimaryKey)?;
        let qualifiers = order_qualifiers(primary_key, raw_qualifiers)?;
        attributes.sort_by(|left, right| left.ai().cmp(right.ai()));

        let canonical_uri =
            format_canonical_uri(scheme, &domain, &primary_element, &qualifiers, &attributes);

        Ok(DigitalLinkUri {
            scheme,
            domain,
            primary_key,
            primary_element,
            qualifiers,
            attributes,
            canonical_uri,
        })
    }
}

/// Parses an uncompressed GS1 Digital Link 1.3 URI into a validated [`DigitalLinkUri`].
///
/// # Examples
///
/// ```
/// use zetik_gs1::parse_digital_link;
///
/// let parsed = parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT1?17=270218")
///     .expect("valid GS1 Digital Link");
///
/// assert_eq!(parsed.primary_element().value(), "09506000134352");
/// assert_eq!(parsed.get("10").map(|e| e.value()), Some("LOT1"));
/// assert_eq!(parsed.get("17").map(|e| e.value()), Some("270218"));
/// ```
///
/// # Errors
///
/// Returns [`DigitalLinkError`] if the URI scheme, host, primary key, qualifier
/// ordering, percent-encoding, or any GS1 element value is invalid.
pub fn parse_digital_link(uri: impl AsRef<str>) -> Result<DigitalLinkUri, DigitalLinkError> {
    DigitalLinkUri::parse(uri)
}

/// Validates a GS1 Digital Link URI against the GS1 Sunrise 2027 profile.
///
/// Sunrise 2027 requires HTTPS transport (`https://`) and a valid AI `01`
/// GTIN primary identification key.
///
/// # Errors
///
/// Returns [`DigitalLinkError::ProfileViolation`] if the URI does not use
/// `https://` or does not carry a valid AI `01` GTIN primary key.
pub fn validate_sunrise_2027(uri: &DigitalLinkUri) -> Result<(), DigitalLinkError> {
    const PROFILE: &str = "Sunrise 2027";

    if uri.scheme() != DigitalLinkScheme::Https {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: format!(
                "HTTPS transport is required (got `{}`)",
                uri.scheme().as_str()
            ),
        });
    }

    if uri.primary_key() != DigitalLinkPrimaryKey::Gtin {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: format!(
                "primary key AI `01` (GTIN) is required (got AI `{}`)",
                uri.primary_key().ai()
            ),
        });
    }

    Ok(())
}

/// Validates a GS1 Digital Link URI against the EU Battery Passport 2027 profile.
///
/// Regulation (EU) 2023/1542 requires HTTPS transport (`https://`), a valid
/// AI `01` GTIN primary identification key, and a valid AI `21` unit serial
/// number. When `require_auth_tag_91` is `true`, a valid AI `91`
/// anti-counterfeit tag attribute is also mandatory.
///
/// # Errors
///
/// Returns [`DigitalLinkError::ProfileViolation`] if any mandatory transport,
/// primary key, serial number, or optional AI `91` tag requirement is unmet.
pub fn validate_eu_battery_passport_2027(
    uri: &DigitalLinkUri,
    require_auth_tag_91: bool,
) -> Result<(), DigitalLinkError> {
    const PROFILE: &str = "EU Battery Passport 2027";

    if uri.scheme() != DigitalLinkScheme::Https {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: format!(
                "HTTPS transport is required (got `{}`)",
                uri.scheme().as_str()
            ),
        });
    }

    if uri.primary_key() != DigitalLinkPrimaryKey::Gtin {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: format!(
                "primary key AI `01` (GTIN) is required (got AI `{}`)",
                uri.primary_key().ai()
            ),
        });
    }

    if !uri.qualifiers().iter().any(|e| e.ai() == "21") {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: "unit serial number qualifier AI `21` is required".to_owned(),
        });
    }

    if require_auth_tag_91 && !uri.attributes().iter().any(|e| e.ai() == "91") {
        return Err(DigitalLinkError::ProfileViolation {
            profile: PROFILE,
            reason: "anti-counterfeit tag attribute AI `91` is required".to_owned(),
        });
    }

    Ok(())
}

fn resolve_builder_entries(
    entries: Vec<BuilderEntry>,
    reference_year: Option<i32>,
) -> Result<Vec<Gs1Element>, DigitalLinkError> {
    let mut validated = Vec::with_capacity(entries.len());
    for entry in entries {
        let element = match entry {
            BuilderEntry::Raw { ai, value } => match reference_year {
                Some(year) => Gs1Element::with_reference_year(ai, value, year)?,
                None => Gs1Element::new(ai, value)?,
            },
            BuilderEntry::Validated(element) => element,
        };

        if validated
            .iter()
            .any(|existing: &Gs1Element| existing.ai() == element.ai())
        {
            return Err(DigitalLinkError::DuplicateAi {
                ai: element.ai().to_owned(),
            });
        }
        validated.push(element);
    }
    Ok(validated)
}

fn select_primary_key(
    elements: &[Gs1Element],
    override_key: Option<DigitalLinkPrimaryKey>,
) -> Result<(DigitalLinkPrimaryKey, usize), DigitalLinkError> {
    if let Some(target) = override_key {
        let index = elements
            .iter()
            .position(|e| e.ai() == target.ai())
            .ok_or(DigitalLinkError::MissingPrimaryKey)?;
        return Ok((target, index));
    }

    let mut found: Option<(DigitalLinkPrimaryKey, usize)> = None;
    for (index, element) in elements.iter().enumerate() {
        if let Some(key) = DigitalLinkPrimaryKey::from_ai(element.ai()) {
            if let Some((first_key, _)) = found {
                return Err(DigitalLinkError::MultiplePrimaryKeys {
                    first: first_key.ai().to_owned(),
                    second: key.ai().to_owned(),
                });
            }
            found = Some((key, index));
        }
    }

    found.ok_or(DigitalLinkError::MissingPrimaryKey)
}

fn order_qualifiers(
    primary_key: DigitalLinkPrimaryKey,
    mut qualifiers: Vec<Gs1Element>,
) -> Result<Vec<Gs1Element>, DigitalLinkError> {
    if primary_key == DigitalLinkPrimaryKey::Gtin {
        let has_tpx = qualifiers.iter().any(|e| e.ai() == "235");
        if has_tpx && qualifiers.len() > 1 {
            let other = qualifiers
                .iter()
                .find(|e| e.ai() != "235")
                .map_or_else(|| "235".to_owned(), |e| e.ai().to_owned());
            return Err(DigitalLinkError::ConflictingQualifiers {
                primary_key: primary_key.ai().to_owned(),
                first: "235".to_owned(),
                second: other,
            });
        }
        if has_tpx {
            return Ok(qualifiers);
        }
    }

    let order = primary_key.qualifier_order();
    qualifiers.sort_by_key(|e| {
        order
            .iter()
            .position(|&candidate| candidate == e.ai())
            .unwrap_or(usize::MAX)
    });
    Ok(qualifiers)
}

fn parse_digital_link_internal(
    raw: &str,
    reference_year: Option<i32>,
) -> Result<DigitalLinkUri, DigitalLinkError> {
    if raw.is_empty() {
        return Err(DigitalLinkError::MalformedUri {
            reason: "URI must not be empty".to_owned(),
        });
    }

    if raw.contains('#') {
        return Err(DigitalLinkError::MalformedUri {
            reason: "URI fragments (`#`) are not permitted in GS1 Digital Link URIs".to_owned(),
        });
    }

    let (scheme_raw, rest) =
        raw.split_once("://")
            .ok_or_else(|| DigitalLinkError::MalformedUri {
                reason: "missing `://` scheme separator".to_owned(),
            })?;

    let scheme = if scheme_raw.eq_ignore_ascii_case("https") {
        DigitalLinkScheme::Https
    } else if scheme_raw.eq_ignore_ascii_case("http") {
        DigitalLinkScheme::Http
    } else {
        return Err(DigitalLinkError::InvalidScheme {
            scheme: scheme_raw.to_owned(),
        });
    };

    let path_start = rest
        .find('/')
        .ok_or_else(|| DigitalLinkError::MalformedUri {
            reason: "missing GS1 Digital Link path after domain".to_owned(),
        })?;

    let domain = validate_and_normalize_domain(&rest[..path_start])?;
    let path_and_query = &rest[path_start..];

    let (path, query_opt) = match path_and_query.split_once('?') {
        Some((path, query)) => {
            if query.is_empty() {
                return Err(DigitalLinkError::MalformedUri {
                    reason: "empty query string after `?`".to_owned(),
                });
            }
            (path, Some(query))
        }
        None => (path_and_query, None),
    };

    let (primary_key, primary_element, qualifiers) = parse_path_elements(path, reference_year)?;
    let attributes = match query_opt {
        Some(query) => parse_query_elements(query, primary_key, &qualifiers, reference_year)?,
        None => Vec::new(),
    };

    let canonical_uri =
        format_canonical_uri(scheme, &domain, &primary_element, &qualifiers, &attributes);

    Ok(DigitalLinkUri {
        scheme,
        domain,
        primary_key,
        primary_element,
        qualifiers,
        attributes,
        canonical_uri,
    })
}

fn parse_path_elements(
    path: &str,
    reference_year: Option<i32>,
) -> Result<(DigitalLinkPrimaryKey, Gs1Element, Vec<Gs1Element>), DigitalLinkError> {
    let trimmed = path
        .strip_prefix('/')
        .ok_or_else(|| DigitalLinkError::MalformedUri {
            reason: "URI path must start with `/`".to_owned(),
        })?;

    if trimmed.is_empty() {
        return Err(DigitalLinkError::MalformedUri {
            reason: "URI path contains no primary identification key".to_owned(),
        });
    }

    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(DigitalLinkError::MalformedUri {
            reason: "URI path must not contain empty segments or a trailing slash".to_owned(),
        });
    }
    if !segments.len().is_multiple_of(2) {
        return Err(DigitalLinkError::MalformedUri {
            reason: "URI path must consist of `/<ai>/<value>` pairs".to_owned(),
        });
    }

    let primary_ai = segments[0];
    let primary_key = DigitalLinkPrimaryKey::from_ai(primary_ai).ok_or_else(|| {
        DigitalLinkError::InvalidPrimaryKey {
            ai: primary_ai.to_owned(),
        }
    })?;

    let primary_val = percent_decode(segments[1])?;
    let primary_element = build_element(primary_ai, &primary_val, reference_year)?;

    let mut qualifiers: Vec<Gs1Element> = Vec::new();
    let mut prev_rank: Option<usize> = None;
    let mut prev_ai: Option<&str> = None;

    for &[qual_ai, qual_raw] in segments[2..].as_chunks::<2>().0 {
        validate_qualifier_order(primary_key, qual_ai, &mut prev_rank, &mut prev_ai)?;

        let qual_val = percent_decode(qual_raw)?;
        let element = build_element(qual_ai, &qual_val, reference_year)?;
        qualifiers.push(element);
    }

    Ok((primary_key, primary_element, qualifiers))
}

fn validate_qualifier_order<'a>(
    primary_key: DigitalLinkPrimaryKey,
    qual_ai: &'a str,
    prev_rank: &mut Option<usize>,
    prev_ai: &mut Option<&'a str>,
) -> Result<(), DigitalLinkError> {
    if !primary_key.is_qualifier(qual_ai) {
        return Err(DigitalLinkError::InvalidQualifier {
            primary_key: primary_key.ai().to_owned(),
            ai: qual_ai.to_owned(),
        });
    }

    // Handle GTIN (AI 01) exclusive qualifier 235 vs. standard 22 -> 10 -> 21 chain.
    if primary_key == DigitalLinkPrimaryKey::Gtin {
        if let Some(previous) = *prev_ai {
            if previous == qual_ai {
                return Err(DigitalLinkError::DuplicateAi {
                    ai: qual_ai.to_owned(),
                });
            }
            if previous == "235" || qual_ai == "235" {
                return Err(DigitalLinkError::ConflictingQualifiers {
                    primary_key: primary_key.ai().to_owned(),
                    first: previous.to_owned(),
                    second: qual_ai.to_owned(),
                });
            }
        }
        if qual_ai == "235" {
            *prev_ai = Some("235");
            return Ok(());
        }
    }

    let rank = primary_key
        .qualifier_order()
        .iter()
        .position(|&candidate| candidate == qual_ai)
        .ok_or_else(|| DigitalLinkError::InvalidQualifier {
            primary_key: primary_key.ai().to_owned(),
            ai: qual_ai.to_owned(),
        })?;

    if let (Some(previous_rank), Some(previous_ai)) = (*prev_rank, *prev_ai) {
        if rank == previous_rank {
            return Err(DigitalLinkError::DuplicateAi {
                ai: qual_ai.to_owned(),
            });
        }
        if rank < previous_rank {
            return Err(DigitalLinkError::OutOfOrderQualifier {
                primary_key: primary_key.ai().to_owned(),
                ai: qual_ai.to_owned(),
                previous: previous_ai.to_owned(),
            });
        }
    }

    *prev_rank = Some(rank);
    *prev_ai = Some(qual_ai);
    Ok(())
}

fn parse_query_elements(
    query: &str,
    primary_key: DigitalLinkPrimaryKey,
    qualifiers: &[Gs1Element],
    reference_year: Option<i32>,
) -> Result<Vec<Gs1Element>, DigitalLinkError> {
    let mut attributes: Vec<Gs1Element> = Vec::new();

    for param in query.split('&') {
        let (ai, raw_val) =
            param
                .split_once('=')
                .ok_or_else(|| DigitalLinkError::MalformedUri {
                    reason: format!("query parameter `{param}` is missing `=`"),
                })?;

        if ai.is_empty() || raw_val.is_empty() {
            return Err(DigitalLinkError::MalformedUri {
                reason: format!("query parameter `{param}` has empty key or value"),
            });
        }

        if ai == primary_key.ai()
            || qualifiers.iter().any(|q| q.ai() == ai)
            || attributes.iter().any(|a| a.ai() == ai)
        {
            return Err(DigitalLinkError::DuplicateAi { ai: ai.to_owned() });
        }

        if primary_key.is_qualifier(ai) {
            return Err(DigitalLinkError::QualifierInQuery {
                primary_key: primary_key.ai().to_owned(),
                ai: ai.to_owned(),
            });
        }

        let decoded_val = percent_decode(raw_val)?;
        let element = build_element(ai, &decoded_val, reference_year)?;
        attributes.push(element);
    }

    attributes.sort_by(|left, right| left.ai().cmp(right.ai()));
    Ok(attributes)
}

fn build_element(
    ai: &str,
    value: &str,
    reference_year: Option<i32>,
) -> Result<Gs1Element, DigitalLinkError> {
    match reference_year {
        Some(year) => Ok(Gs1Element::with_reference_year(ai, value, year)?),
        None => Ok(Gs1Element::new(ai, value)?),
    }
}

fn parse_builder_domain(
    raw: &str,
) -> Result<(Option<DigitalLinkScheme>, String), DigitalLinkError> {
    if let Some((scheme_raw, rest)) = raw.split_once("://") {
        let inferred_scheme = if scheme_raw.eq_ignore_ascii_case("https") {
            DigitalLinkScheme::Https
        } else if scheme_raw.eq_ignore_ascii_case("http") {
            DigitalLinkScheme::Http
        } else {
            return Err(DigitalLinkError::InvalidScheme {
                scheme: scheme_raw.to_owned(),
            });
        };
        let domain = validate_and_normalize_domain(rest)?;
        Ok((Some(inferred_scheme), domain))
    } else {
        let domain = validate_and_normalize_domain(raw)?;
        Ok((None, domain))
    }
}

pub(crate) fn validate_and_normalize_domain(domain: &str) -> Result<String, DigitalLinkError> {
    if domain.is_empty() {
        return Err(DigitalLinkError::InvalidDomain {
            domain: domain.to_owned(),
            reason: "domain must not be empty".to_owned(),
        });
    }

    if domain
        .bytes()
        .any(|b| b <= 0x20 || b >= 0x7F || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\'))
    {
        return Err(DigitalLinkError::InvalidDomain {
            domain: domain.to_owned(),
            reason: "domain contains forbidden URI or control characters".to_owned(),
        });
    }

    let (host, port_opt) = match domain.split_once(':') {
        Some((host, port)) => {
            if port.is_empty()
                || port.len() > 5
                || port.starts_with('0')
                || !port.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(DigitalLinkError::InvalidDomain {
                    domain: domain.to_owned(),
                    reason: format!("invalid port `{port}`"),
                });
            }
            let port_num: u16 = port.parse().map_err(|_| DigitalLinkError::InvalidDomain {
                domain: domain.to_owned(),
                reason: format!("port `{port}` is out of range"),
            })?;
            (host, Some(port_num))
        }
        None => (domain, None),
    };

    if host.is_empty() || host.len() > MAX_HOST_LEN {
        return Err(DigitalLinkError::InvalidDomain {
            domain: domain.to_owned(),
            reason: "hostname length must be between 1 and 253 bytes".to_owned(),
        });
    }

    for label in host.split('.') {
        if label.is_empty() || label.len() > MAX_LABEL_LEN {
            return Err(DigitalLinkError::InvalidDomain {
                domain: domain.to_owned(),
                reason: "hostname contains an empty or oversized DNS label".to_owned(),
            });
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(DigitalLinkError::InvalidDomain {
                domain: domain.to_owned(),
                reason: "DNS label must not start or end with `-`".to_owned(),
            });
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(DigitalLinkError::InvalidDomain {
                domain: domain.to_owned(),
                reason: format!("DNS label `{label}` contains invalid characters"),
            });
        }
    }

    let normalized_host = host.to_ascii_lowercase();
    match port_opt {
        Some(port) => Ok(format!("{normalized_host}:{port}")),
        None => Ok(normalized_host),
    }
}

fn format_canonical_uri(
    scheme: DigitalLinkScheme,
    domain: &str,
    primary_element: &Gs1Element,
    qualifiers: &[Gs1Element],
    attributes: &[Gs1Element],
) -> String {
    let mut uri = String::new();
    uri.push_str(scheme.as_str());
    uri.push_str("://");
    uri.push_str(domain);
    uri.push('/');
    uri.push_str(primary_element.ai());
    uri.push('/');
    percent_encode_into(primary_element.value(), &mut uri);

    for qualifier in qualifiers {
        uri.push('/');
        uri.push_str(qualifier.ai());
        uri.push('/');
        percent_encode_into(qualifier.value(), &mut uri);
    }

    for (index, attr) in attributes.iter().enumerate() {
        uri.push(if index == 0 { '?' } else { '&' });
        uri.push_str(attr.ai());
        uri.push('=');
        percent_encode_into(attr.value(), &mut uri);
    }

    uri
}

/// Percent-encodes `input` into `out` per RFC 3986 Section 2.3 unreserved characters.
fn percent_encode_into(input: &str, out: &mut String) {
    for &byte in input.as_bytes() {
        if is_rfc3986_unreserved(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX_UPPER[usize::from(byte >> 4)]));
            out.push(char::from(HEX_UPPER[usize::from(byte & 0x0F)]));
        }
    }
}

const fn is_rfc3986_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

/// Decodes an RFC 3986 percent-encoded path segment or query value.
pub(crate) fn percent_decode(segment: &str) -> Result<String, DigitalLinkError> {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte <= 0x20
            || byte >= 0x7F
            || matches!(
                byte,
                b'#' | b'<' | b'>' | b'"' | b'{' | b'}' | b'|' | b'\\' | b'^' | b'`'
            )
        {
            return Err(DigitalLinkError::MalformedUri {
                reason: format!("forbidden unencoded character in `{segment}`"),
            });
        }

        if byte == b'%' {
            if index + 2 >= bytes.len() {
                return Err(DigitalLinkError::InvalidPercentEncoding {
                    segment: segment.to_owned(),
                    position: index,
                });
            }
            let hi = decode_hex_nibble(bytes[index + 1]).ok_or_else(|| {
                DigitalLinkError::InvalidPercentEncoding {
                    segment: segment.to_owned(),
                    position: index,
                }
            })?;
            let lo = decode_hex_nibble(bytes[index + 2]).ok_or_else(|| {
                DigitalLinkError::InvalidPercentEncoding {
                    segment: segment.to_owned(),
                    position: index,
                }
            })?;
            decoded.push((hi << 4) | lo);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }

    String::from_utf8(decoded).map_err(|_| DigitalLinkError::InvalidPercentEncoding {
        segment: segment.to_owned(),
        position: 0,
    })
}

pub(crate) const fn decode_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
