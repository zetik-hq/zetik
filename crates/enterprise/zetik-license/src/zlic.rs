//! The `.zlic` Offline PQC License artifact: payload schema, signing, and framing.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;
use std::fmt;

use zetik_crypto::cbor::CborValue;
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId};

use crate::error::LicenseError;
use crate::fingerprint::HardwareFingerprint;
use crate::wire::{
    ArtifactKind, FieldReader, ML_DSA_87_SIGNATURE_LEN, id_array, read_id, validate_id,
};

/// Eight-byte magic header that opens every `.zlic` file.
pub const ZLIC_MAGIC: [u8; 8] = *b"ZTK\x01LIC\x00";

/// Largest accepted `.zlic` file, in bytes (the ML-DSA-87 signature alone is 4 692 bytes).
pub const MAX_ZLIC_BYTES: usize = 16 * 1024;

/// Grace period applied when the payload omits `grace_days`.
pub const DEFAULT_GRACE_DAYS: u32 = 30;

/// Largest accepted `grace_days` value.
pub const MAX_GRACE_DAYS: u32 = 365;

/// Largest accepted number of entries in `modules`.
pub const MAX_LICENSE_MODULES: usize = 64;

/// Milliseconds in one grace day.
pub(crate) const MS_PER_DAY: i64 = 86_400_000;

pub(crate) const ZLIC_KIND: ArtifactKind = ArtifactKind {
    magic: &ZLIC_MAGIC,
    suite: SuiteId::Ed25519MlDsa87,
    domain: Domain::License,
    signature_len: ML_DSA_87_SIGNATURE_LEN,
    max_bytes: MAX_ZLIC_BYTES,
};

const ALLOWED_KEYS: &[&str] = &[
    "license_id",
    "issuer_key_id",
    "tenant_id",
    "edition",
    "max_sites",
    "hardware_fingerprint",
    "issued_at_utc",
    "expires_at_utc",
    "grace_days",
    "partner_id",
    "modules",
];

/// Commercial edition granted by a license.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edition {
    /// Zetik Pro: Community features plus batch import.
    Pro,
    /// Zetik Enterprise: the full commercial feature set.
    Enterprise,
}

impl Edition {
    /// Returns the wire label (`PRO` or `ENTERPRISE`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pro => "PRO",
            Self::Enterprise => "ENTERPRISE",
        }
    }

    fn parse(text: &str) -> Result<Self, LicenseError> {
        match text {
            "PRO" => Ok(Self::Pro),
            "ENTERPRISE" => Ok(Self::Enterprise),
            _ => Err(LicenseError::InvalidField {
                field: "edition",
                reason: "must be PRO or ENTERPRISE",
            }),
        }
    }
}

impl fmt::Display for Edition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Signed content of a `.zlic` file.
///
/// Timestamps are Unix epoch milliseconds (UTC). Build one with the public fields,
/// then call [`LicensePayload::sign`] with the operational License Authority key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicensePayload {
    /// Unique license identifier.
    pub license_id: String,
    /// Identifier of the operational key that signs this license.
    pub issuer_key_id: String,
    /// Customer tenant identifier.
    pub tenant_id: String,
    /// Commercial edition granted.
    pub edition: Edition,
    /// Maximum number of Edge sites the Hub may enroll.
    pub max_sites: u32,
    /// Hardware Fingerprint of the node this license is bound to.
    pub hardware_fingerprint: HardwareFingerprint,
    /// Issue instant, in Unix milliseconds.
    pub issued_at_unix_ms: i64,
    /// Expiry instant, in Unix milliseconds.
    pub expires_at_unix_ms: i64,
    /// Grace period after expiry, in days.
    pub grace_days: u32,
    /// Reseller partner identifier, when sold through a partner.
    pub partner_id: Option<String>,
    /// Licensed add-on module identifiers.
    pub modules: Vec<String>,
}

impl LicensePayload {
    /// Returns the end of the grace window, in Unix milliseconds.
    #[must_use]
    pub fn grace_ends_at_unix_ms(&self) -> i64 {
        self.expires_at_unix_ms
            .saturating_add(i64::from(self.grace_days).saturating_mul(MS_PER_DAY))
    }

    /// Returns whether `modules` lists `module`.
    #[must_use]
    pub fn has_module(&self, module: &str) -> bool {
        self.modules.iter().any(|m| m == module)
    }

    /// Signs the payload and returns the complete `.zlic` file bytes.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::WrongKeySuite`] unless `key` is `Ed25519 + ML-DSA-87`,
    /// [`LicenseError::InvalidField`] if the payload violates the schema, or
    /// [`LicenseError::InputTooLarge`] if the result exceeds [`MAX_ZLIC_BYTES`].
    pub fn sign(&self, key: &CompositeSigningKey) -> Result<Vec<u8>, LicenseError> {
        self.validate()?;
        ZLIC_KIND.seal(&self.to_cbor(), key)
    }

    fn validate(&self) -> Result<(), LicenseError> {
        validate_id("license_id", &self.license_id)?;
        validate_id("issuer_key_id", &self.issuer_key_id)?;
        validate_id("tenant_id", &self.tenant_id)?;
        if let Some(partner) = &self.partner_id {
            validate_id("partner_id", partner)?;
        }
        for module in &self.modules {
            validate_id("modules", module)?;
        }
        if self.modules.len() > MAX_LICENSE_MODULES {
            return Err(LicenseError::InvalidField {
                field: "modules",
                reason: "has too many entries",
            });
        }
        if self.max_sites == 0 {
            return Err(LicenseError::InvalidField {
                field: "max_sites",
                reason: "must be at least 1",
            });
        }
        if self.grace_days > MAX_GRACE_DAYS {
            return Err(LicenseError::InvalidField {
                field: "grace_days",
                reason: "exceeds the maximum grace period",
            });
        }
        if self.issued_at_unix_ms < 0 {
            return Err(LicenseError::InvalidField {
                field: "issued_at_utc",
                reason: "must not be negative",
            });
        }
        if self.expires_at_unix_ms <= self.issued_at_unix_ms {
            return Err(LicenseError::InvalidField {
                field: "expires_at_utc",
                reason: "must be later than issued_at_utc",
            });
        }
        Ok(())
    }

    fn to_cbor(&self) -> CborValue {
        let mut map = BTreeMap::new();
        map.insert(
            "license_id".to_owned(),
            CborValue::Text(self.license_id.clone()),
        );
        map.insert(
            "issuer_key_id".to_owned(),
            CborValue::Text(self.issuer_key_id.clone()),
        );
        map.insert(
            "tenant_id".to_owned(),
            CborValue::Text(self.tenant_id.clone()),
        );
        map.insert(
            "edition".to_owned(),
            CborValue::Text(self.edition.as_str().to_owned()),
        );
        map.insert(
            "max_sites".to_owned(),
            CborValue::Unsigned(u64::from(self.max_sites)),
        );
        map.insert(
            "hardware_fingerprint".to_owned(),
            CborValue::Text(self.hardware_fingerprint.as_str().to_owned()),
        );
        map.insert(
            "issued_at_utc".to_owned(),
            CborValue::Integer(self.issued_at_unix_ms),
        );
        map.insert(
            "expires_at_utc".to_owned(),
            CborValue::Integer(self.expires_at_unix_ms),
        );
        map.insert(
            "grace_days".to_owned(),
            CborValue::Unsigned(u64::from(self.grace_days)),
        );
        if let Some(partner) = &self.partner_id {
            map.insert("partner_id".to_owned(), CborValue::Text(partner.clone()));
        }
        map.insert("modules".to_owned(), id_array(&self.modules));
        CborValue::Map(map)
    }

    pub(crate) fn from_cbor(map: BTreeMap<String, CborValue>) -> Result<Self, LicenseError> {
        let reader = FieldReader::new(map, ALLOWED_KEYS)?;
        let max_sites =
            u32::try_from(reader.u64("max_sites")?).map_err(|_| LicenseError::InvalidField {
                field: "max_sites",
                reason: "is out of range",
            })?;
        let grace_days = match reader.opt("grace_days") {
            None => DEFAULT_GRACE_DAYS,
            Some(value) => value.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or(
                LicenseError::InvalidField {
                    field: "grace_days",
                    reason: "must be an unsigned integer",
                },
            )?,
        };
        let partner_id = reader
            .opt("partner_id")
            .map(|value| read_id("partner_id", value))
            .transpose()?;
        let modules = match reader.opt("modules") {
            None => Vec::new(),
            Some(_) => reader.id_list("modules", MAX_LICENSE_MODULES)?,
        };
        let hardware_fingerprint = HardwareFingerprint::parse(reader.text("hardware_fingerprint")?)
            .map_err(|_| LicenseError::InvalidField {
                field: "hardware_fingerprint",
                reason: "must match NODE-XXXX-XXXX-XXXX",
            })?;
        let payload = Self {
            license_id: reader.id("license_id")?,
            issuer_key_id: reader.id("issuer_key_id")?,
            tenant_id: reader.id("tenant_id")?,
            edition: Edition::parse(reader.text("edition")?)?,
            max_sites,
            hardware_fingerprint,
            issued_at_unix_ms: reader.i64("issued_at_utc")?,
            expires_at_unix_ms: reader.i64("expires_at_utc")?,
            grace_days,
            partner_id,
            modules,
        };
        payload.validate()?;
        Ok(payload)
    }
}

/// Reads `issuer_key_id` from an unverified `.zlic` to select its trust anchor.
pub(crate) fn peek_issuer_key_id(bytes: &[u8]) -> Result<String, LicenseError> {
    let map = ZLIC_KIND.peek(bytes)?;
    let value = map.get("issuer_key_id").ok_or(LicenseError::InvalidField {
        field: "issuer_key_id",
        reason: "is missing",
    })?;
    read_id("issuer_key_id", value)
}

/// Verifies a `.zlic` against one issuing key and decodes its payload.
pub(crate) fn open_zlic(
    bytes: &[u8],
    key: &CompositeVerifyingKey,
) -> Result<LicensePayload, LicenseError> {
    LicensePayload::from_cbor(ZLIC_KIND.open(bytes, key)?)
}
