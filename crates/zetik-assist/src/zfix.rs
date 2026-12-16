//! Cold Root signed `.zfix` configuration patches for Air-Gap support.
//!
//! A `.zfix` file carries a small, declarative list of allowlisted configuration
//! changes. Its wire form is:
//!
//! ```text
//! magic (8) | suite_id (1) | payload_len (u32 BE) | payload_cbor | composite_signature
//! ```
//!
//! The composite `Ed25519 + SLH-DSA-SHA2-256s` signature covers
//! `magic || suite_id || payload_cbor` under [`Domain::ColdRelease`]. The payload is
//! canonical CBOR. Unknown operations, unknown fields and any attempt to target the
//! `APPROVED_PROD` lifecycle state fail closed.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::fmt::Write as _;

use thiserror::Error;
use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId,
    compute_content_hash,
};

/// Eight-byte magic header that opens every `.zfix` file.
pub const ZFIX_MAGIC: [u8; 8] = *b"ZTK\x01FIX\x00";

/// Only signature suite accepted for `.zfix` files (Cold Root, `0x03`).
pub const ZFIX_SUITE: SuiteId = SuiteId::Ed25519SlhDsaSha2_256s;

/// Largest accepted `.zfix` file, in bytes, checked before any parsing.
pub const MAX_ZFIX_BYTES: usize = 256 * 1024;

/// Largest accepted number of operations in one patch.
pub const MAX_ZFIX_OPERATIONS: usize = 64;

/// Largest accepted text field (identifiers, names, summary), in bytes.
pub const MAX_ZFIX_TEXT_BYTES: usize = 512;

/// Largest accepted imported template or fragment IR payload, in bytes.
pub const MAX_ZFIX_IR_BYTES: usize = 160 * 1024;

/// Longest accepted validity window between issue and expiry (30 days).
pub const MAX_ZFIX_VALIDITY_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Tolerated clock skew for the issue timestamp (5 minutes).
pub const ZFIX_CLOCK_SKEW_MS: i64 = 5 * 60 * 1000;

/// Largest accepted absolute print offset, in micrometers (5 cm).
pub const MAX_ZFIX_OFFSET_UM: i64 = 50_000;

/// Largest accepted pool `max_in_flight` value.
pub const MAX_ZFIX_IN_FLIGHT: u32 = 8;

/// Printhead resolutions a patch may set.
pub const ZFIX_ALLOWED_DPI: [u32; 3] = [203, 300, 600];

/// Printer protocols a patch may set.
pub const ZFIX_ALLOWED_PROTOCOLS: [&str; 7] =
    ["ZPL", "ESC_LABEL", "TSPL", "SBPL", "IPL", "PDF", "RAW"];

/// Pool failover policies a patch may set.
pub const ZFIX_ALLOWED_FAILOVER_POLICIES: [&str; 2] = ["ACTIVE_STANDBY", "LOAD_BALANCED"];

/// Watched-folder file formats a patch may set.
pub const ZFIX_ALLOWED_FILE_FORMATS: [&str; 3] = ["CSV", "XML", "TXT"];

/// Only lifecycle state an imported template or fragment may land in.
pub const ZFIX_DRAFT_STATE: &str = "DRAFT";

const WILDCARD_TARGET: &str = "*";
const HEADER_LEN: usize = ZFIX_MAGIC.len() + 1 + 4;
const PAYLOAD_MAX_DEPTH: usize = 6;

/// Reason a `.zfix` file was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ZfixError {
    /// The file exceeds [`MAX_ZFIX_BYTES`].
    #[error(".zfix file of {len} bytes exceeds the {max}-byte limit")]
    TooLarge {
        /// File length in bytes.
        len: usize,
        /// Accepted maximum in bytes.
        max: usize,
    },
    /// The file does not start with [`ZFIX_MAGIC`].
    #[error(".zfix magic header mismatch")]
    BadMagic,
    /// The suite byte is not the Cold Root suite `0x03`.
    #[error(".zfix suite 0x{0:02x} is not the Cold Root suite 0x03")]
    UnsupportedSuite(u8),
    /// The pinned verifying key is not a Cold Root key.
    #[error("pinned .zfix root key uses suite {found}, expected Ed25519+SLH-DSA-SHA2-256s")]
    RootKeySuite {
        /// Suite of the configured key.
        found: SuiteId,
    },
    /// The file ends before the declared payload or signature.
    #[error(".zfix file is truncated")]
    Truncated,
    /// The composite signature is malformed or does not verify.
    #[error(".zfix Cold Root signature is invalid")]
    SignatureInvalid,
    /// The payload is not canonical CBOR of the expected shape.
    #[error("malformed .zfix payload: {0}")]
    MalformedPayload(String),
    /// An operation name is not on the allowlist.
    #[error("unknown .zfix operation `{0}`")]
    UnknownOperation(String),
    /// A field is not accepted for the operation or the payload.
    #[error("field `{field}` is not allowed in `{context}`")]
    UnknownField {
        /// Operation name or `payload`.
        context: String,
        /// Refused field name.
        field: String,
    },
    /// An import names a lifecycle state other than `DRAFT`.
    #[error(".zfix imports may only target DRAFT, not `{0}`")]
    ForbiddenTargetState(String),
    /// A field value is out of range or the operation changes nothing.
    #[error("invalid value for `{field}`: {reason}")]
    InvalidValue {
        /// Field name.
        field: String,
        /// Why the value was refused.
        reason: String,
    },
    /// The patch is already expired.
    #[error(".zfix patch expired at {expires_at_unix_ms} (now {now_unix_ms})")]
    Expired {
        /// Expiry timestamp in Unix milliseconds.
        expires_at_unix_ms: i64,
        /// Verification time in Unix milliseconds.
        now_unix_ms: i64,
    },
    /// The patch is issued in the future beyond the tolerated skew.
    #[error(".zfix patch is not valid before {issued_at_unix_ms} (now {now_unix_ms})")]
    NotYetValid {
        /// Issue timestamp in Unix milliseconds.
        issued_at_unix_ms: i64,
        /// Verification time in Unix milliseconds.
        now_unix_ms: i64,
    },
    /// The patch targets another node.
    #[error(".zfix patch targets node `{target}`, not `{node}`")]
    WrongTarget {
        /// Node named by the patch.
        target: String,
        /// Local node identifier.
        node: String,
    },
}

/// Node selector of a patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZfixTarget {
    /// Applies to any node (wire value `*`).
    AnyNode,
    /// Applies only to the named node.
    Node(String),
}

/// Printer endpoint tuning: DPI, registration offsets and protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrinterEndpointTuning {
    /// Target printer endpoint identifier.
    pub printer_id: String,
    /// New printhead resolution, one of [`ZFIX_ALLOWED_DPI`].
    pub dpi: Option<u32>,
    /// New horizontal registration offset in micrometers.
    pub offset_x_um: Option<i64>,
    /// New vertical registration offset in micrometers.
    pub offset_y_um: Option<i64>,
    /// New native protocol, one of [`ZFIX_ALLOWED_PROTOCOLS`].
    pub protocol: Option<String>,
}

/// Printer pool failover tuning: policy and in-flight window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolFailoverTuning {
    /// Target printer pool identifier.
    pub pool_id: String,
    /// New failover policy, one of [`ZFIX_ALLOWED_FAILOVER_POLICIES`].
    pub failover_policy: Option<String>,
    /// New in-flight window, `1..=MAX_ZFIX_IN_FLIGHT`.
    pub max_in_flight: Option<u32>,
}

/// Watched-folder rule tuning; paths, templates and pools stay untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedFolderTuning {
    /// Target watched-folder rule identifier.
    pub rule_id: String,
    /// New enabled flag.
    pub enabled: Option<bool>,
    /// New file format, one of [`ZFIX_ALLOWED_FILE_FORMATS`].
    pub file_format: Option<String>,
}

/// MQTT bridge tuning; broker address and topics stay untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MqttTuning {
    /// Target MQTT configuration identifier.
    pub config_id: String,
    /// New quality of service level, `0..=2`.
    pub qos: Option<u8>,
    /// New enabled flag.
    pub enabled: Option<bool>,
}

/// Template or fragment imported strictly into the `DRAFT` lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftImport {
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Tenant-unique slug.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Optional description (templates only).
    pub description: Option<String>,
    /// Serialized IR payload of the imported commit.
    pub ir_payload: Vec<u8>,
}

/// One allowlisted declarative mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZfixOperation {
    /// Wire name `printer_endpoint_tuning`.
    PrinterEndpointTuning(PrinterEndpointTuning),
    /// Wire name `pool_failover_tuning`.
    PoolFailoverTuning(PoolFailoverTuning),
    /// Wire name `watched_folder_tuning`.
    WatchedFolderTuning(WatchedFolderTuning),
    /// Wire name `mqtt_tuning`.
    MqttTuning(MqttTuning),
    /// Wire name `template_import_draft`.
    TemplateImportDraft(DraftImport),
    /// Wire name `fragment_import_draft`.
    FragmentImportDraft(DraftImport),
}

impl ZfixOperation {
    /// Returns the wire name of the operation.
    #[must_use]
    pub const fn wire_name(&self) -> &'static str {
        match self {
            Self::PrinterEndpointTuning(_) => "printer_endpoint_tuning",
            Self::PoolFailoverTuning(_) => "pool_failover_tuning",
            Self::WatchedFolderTuning(_) => "watched_folder_tuning",
            Self::MqttTuning(_) => "mqtt_tuning",
            Self::TemplateImportDraft(_) => "template_import_draft",
            Self::FragmentImportDraft(_) => "fragment_import_draft",
        }
    }
}

/// Decoded `.zfix` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZfixPatch {
    /// Unique patch identifier chosen by Zetik support.
    pub patch_id: String,
    /// Node selector.
    pub target: ZfixTarget,
    /// Issue time in Unix milliseconds (wire key `issued_at_utc`).
    pub issued_at_unix_ms: i64,
    /// Expiry time in Unix milliseconds (wire key `expires_at_utc`).
    pub expires_at_unix_ms: i64,
    /// Human-readable summary of the change.
    pub summary: String,
    /// Ordered allowlisted operations.
    pub operations: Vec<ZfixOperation>,
}

/// Patch that passed every structural, temporal and signature check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedZfix {
    patch: ZfixPatch,
    digest: [u8; 64],
}

impl VerifiedZfix {
    /// Returns the verified patch.
    #[must_use]
    pub const fn patch(&self) -> &ZfixPatch {
        &self.patch
    }

    /// Returns the SHA-512 digest of the whole `.zfix` file.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 64] {
        &self.digest
    }

    /// Returns the SHA-512 file digest as lowercase hex.
    #[must_use]
    pub fn digest_hex(&self) -> String {
        let mut out = String::with_capacity(128);
        for byte in self.digest {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    /// Consumes the wrapper and returns the patch.
    #[must_use]
    pub fn into_patch(self) -> ZfixPatch {
        self.patch
    }
}

/// Verifies a `.zfix` file against the pinned Cold Root without node filtering.
///
/// Checks run in order: size cap, magic, suite, root key suite, framing, composite
/// signature under [`Domain::ColdRelease`], canonical payload decoding, allowlist,
/// and validity window. Intended for distribution gateways such as `zetik-portal`;
/// target edge nodes must still call [`verify_zfix`] with their own node identifier.
/// SLH-DSA verification is CPU heavy; async callers should run this on a blocking
/// thread.
///
/// # Errors
///
/// Returns a [`ZfixError`] describing the first failed check.
pub fn verify_zfix_untargeted(
    bytes: &[u8],
    root: &CompositeVerifyingKey,
    now_unix_ms: i64,
) -> Result<VerifiedZfix, ZfixError> {
    if bytes.len() > MAX_ZFIX_BYTES {
        return Err(ZfixError::TooLarge {
            len: bytes.len(),
            max: MAX_ZFIX_BYTES,
        });
    }
    if bytes.len() < ZFIX_MAGIC.len() || bytes[..ZFIX_MAGIC.len()] != ZFIX_MAGIC {
        return Err(ZfixError::BadMagic);
    }
    let suite_byte = *bytes.get(ZFIX_MAGIC.len()).ok_or(ZfixError::Truncated)?;
    if suite_byte != ZFIX_SUITE.as_byte() {
        return Err(ZfixError::UnsupportedSuite(suite_byte));
    }
    if root.suite() != ZFIX_SUITE {
        return Err(ZfixError::RootKeySuite {
            found: root.suite(),
        });
    }
    let len_bytes: [u8; 4] = bytes
        .get(ZFIX_MAGIC.len() + 1..HEADER_LEN)
        .and_then(|slice| slice.try_into().ok())
        .ok_or(ZfixError::Truncated)?;
    let payload_len =
        usize::try_from(u32::from_be_bytes(len_bytes)).map_err(|_| ZfixError::Truncated)?;
    let payload_end = HEADER_LEN
        .checked_add(payload_len)
        .ok_or(ZfixError::Truncated)?;
    let payload = bytes
        .get(HEADER_LEN..payload_end)
        .ok_or(ZfixError::Truncated)?;
    let sig_bytes = bytes.get(payload_end..).ok_or(ZfixError::Truncated)?;
    if sig_bytes.is_empty() {
        return Err(ZfixError::Truncated);
    }

    let signature =
        CompositeSignature::from_bytes(sig_bytes).map_err(|_| ZfixError::SignatureInvalid)?;
    root.verify(Domain::ColdRelease, signed_message(payload), &signature)
        .map_err(|_| ZfixError::SignatureInvalid)?;

    let patch = decode_payload(payload)?;
    check_window(&patch, now_unix_ms)?;

    Ok(VerifiedZfix {
        patch,
        digest: *compute_content_hash(bytes).as_bytes(),
    })
}

/// Parses and verifies a `.zfix` file against the pinned Cold Root key.
///
/// Checks run in order: size cap, magic, suite, root key suite, framing, composite
/// signature under [`Domain::ColdRelease`], canonical payload decoding, allowlist,
/// validity window and node target. SLH-DSA verification is CPU heavy; async callers
/// should run this on a blocking thread.
///
/// # Errors
///
/// Returns a [`ZfixError`] describing the first failed check.
pub fn verify_zfix(
    bytes: &[u8],
    root: &CompositeVerifyingKey,
    now_unix_ms: i64,
    node_id: &str,
) -> Result<VerifiedZfix, ZfixError> {
    let verified = verify_zfix_untargeted(bytes, root, now_unix_ms)?;
    if let ZfixTarget::Node(target) = &verified.patch.target
        && target != node_id
    {
        return Err(ZfixError::WrongTarget {
            target: target.clone(),
            node: node_id.to_owned(),
        });
    }
    Ok(verified)
}

/// Encodes and signs `patch` into a `.zfix` file with the Cold Root `key`.
///
/// The patch must pass the same allowlist checks that [`verify_zfix`] applies.
///
/// # Errors
///
/// Returns a [`ZfixError`] when the patch breaks the allowlist, the key is not a Cold
/// Root key, or signing fails.
pub fn seal_zfix(patch: &ZfixPatch, key: &CompositeSigningKey) -> Result<Vec<u8>, ZfixError> {
    let payload = encode_canonical(&patch_to_cbor(patch));
    decode_payload(&payload)?;
    seal_zfix_payload(&payload, key)
}

/// Frames and signs raw canonical `payload_cbor` without checking its content.
///
/// # Errors
///
/// Returns [`ZfixError::RootKeySuite`] for a non Cold Root key, [`ZfixError::TooLarge`]
/// when the result would exceed [`MAX_ZFIX_BYTES`], and [`ZfixError::SignatureInvalid`]
/// when signing fails.
pub fn seal_zfix_payload(
    payload_cbor: &[u8],
    key: &CompositeSigningKey,
) -> Result<Vec<u8>, ZfixError> {
    if key.suite() != ZFIX_SUITE {
        return Err(ZfixError::RootKeySuite { found: key.suite() });
    }
    let len = u32::try_from(payload_cbor.len()).map_err(|_| ZfixError::TooLarge {
        len: payload_cbor.len(),
        max: MAX_ZFIX_BYTES,
    })?;
    let signature = key
        .sign(Domain::ColdRelease, signed_message(payload_cbor))
        .map_err(|_| ZfixError::SignatureInvalid)?;
    let sig_bytes = signature.to_bytes();
    let mut out = Vec::with_capacity(HEADER_LEN + payload_cbor.len() + sig_bytes.len());
    out.extend_from_slice(&ZFIX_MAGIC);
    out.push(ZFIX_SUITE.as_byte());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload_cbor);
    out.extend_from_slice(&sig_bytes);
    if out.len() > MAX_ZFIX_BYTES {
        return Err(ZfixError::TooLarge {
            len: out.len(),
            max: MAX_ZFIX_BYTES,
        });
    }
    Ok(out)
}

fn signed_message(payload: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(ZFIX_MAGIC.len() + 1 + payload.len());
    msg.extend_from_slice(&ZFIX_MAGIC);
    msg.push(ZFIX_SUITE.as_byte());
    msg.extend_from_slice(payload);
    msg
}

fn check_window(patch: &ZfixPatch, now: i64) -> Result<(), ZfixError> {
    if patch.expires_at_unix_ms <= patch.issued_at_unix_ms {
        return Err(invalid("expires_at_utc", "must be after issued_at_utc"));
    }
    if patch.expires_at_unix_ms - patch.issued_at_unix_ms > MAX_ZFIX_VALIDITY_MS {
        return Err(invalid("expires_at_utc", "validity window exceeds 30 days"));
    }
    if now >= patch.expires_at_unix_ms {
        return Err(ZfixError::Expired {
            expires_at_unix_ms: patch.expires_at_unix_ms,
            now_unix_ms: now,
        });
    }
    if now.saturating_add(ZFIX_CLOCK_SKEW_MS) < patch.issued_at_unix_ms {
        return Err(ZfixError::NotYetValid {
            issued_at_unix_ms: patch.issued_at_unix_ms,
            now_unix_ms: now,
        });
    }
    Ok(())
}

fn invalid(field: &str, reason: &str) -> ZfixError {
    ZfixError::InvalidValue {
        field: field.to_owned(),
        reason: reason.to_owned(),
    }
}

fn malformed(reason: &str) -> ZfixError {
    ZfixError::MalformedPayload(reason.to_owned())
}

/// Typed reader over one CBOR map that refuses unread keys.
struct Fields<'a> {
    context: &'a str,
    map: &'a BTreeMap<String, CborValue>,
}

impl<'a> Fields<'a> {
    fn new(context: &'a str, value: &'a CborValue) -> Result<Self, ZfixError> {
        let map = value
            .as_map()
            .ok_or_else(|| malformed(&format!("`{context}` must be a map")))?;
        Ok(Self { context, map })
    }

    fn reject_unknown(&self, allowed: &[&str]) -> Result<(), ZfixError> {
        if let Some(field) = self.map.keys().find(|k| !allowed.contains(&k.as_str())) {
            return Err(ZfixError::UnknownField {
                context: self.context.to_owned(),
                field: field.clone(),
            });
        }
        Ok(())
    }

    fn opt_text(&self, key: &str) -> Result<Option<String>, ZfixError> {
        let Some(value) = self.map.get(key) else {
            return Ok(None);
        };
        let text = value
            .as_text()
            .ok_or_else(|| invalid(key, "must be a text string"))?;
        if text.is_empty() || text.len() > MAX_ZFIX_TEXT_BYTES {
            return Err(invalid(key, "must be 1..=512 bytes"));
        }
        Ok(Some(text.to_owned()))
    }

    fn text(&self, key: &str) -> Result<String, ZfixError> {
        self.opt_text(key)?
            .ok_or_else(|| malformed(&format!("`{}` requires `{key}`", self.context)))
    }

    fn opt_i64(&self, key: &str) -> Result<Option<i64>, ZfixError> {
        self.map
            .get(key)
            .map(|v| v.as_i64().ok_or_else(|| invalid(key, "must be an integer")))
            .transpose()
    }

    fn opt_u64(&self, key: &str) -> Result<Option<u64>, ZfixError> {
        self.map
            .get(key)
            .map(|v| {
                v.as_u64()
                    .ok_or_else(|| invalid(key, "must be a non-negative integer"))
            })
            .transpose()
    }

    fn opt_bool(&self, key: &str) -> Result<Option<bool>, ZfixError> {
        self.map
            .get(key)
            .map(|v| v.as_bool().ok_or_else(|| invalid(key, "must be a boolean")))
            .transpose()
    }

    fn opt_enum(&self, key: &str, allowed: &[&str]) -> Result<Option<String>, ZfixError> {
        let value = self.opt_text(key)?;
        if let Some(v) = &value
            && !allowed.contains(&v.as_str())
        {
            return Err(invalid(key, &format!("`{v}` is not one of {allowed:?}")));
        }
        Ok(value)
    }
}

fn decode_payload(payload: &[u8]) -> Result<ZfixPatch, ZfixError> {
    let limits = DecodeLimits::new(MAX_ZFIX_BYTES, PAYLOAD_MAX_DEPTH);
    let value = decode_canonical(payload, &limits)
        .map_err(|err| ZfixError::MalformedPayload(err.to_string()))?;
    let fields = Fields::new("payload", &value)?;
    fields.reject_unknown(&[
        "patch_id",
        "target_node_or_wildcard",
        "issued_at_utc",
        "expires_at_utc",
        "summary",
        "operations",
    ])?;
    let target = match fields.text("target_node_or_wildcard")?.as_str() {
        WILDCARD_TARGET => ZfixTarget::AnyNode,
        node => ZfixTarget::Node(node.to_owned()),
    };
    let issued = fields
        .opt_i64("issued_at_utc")?
        .ok_or_else(|| malformed("payload requires `issued_at_utc`"))?;
    let expires = fields
        .opt_i64("expires_at_utc")?
        .ok_or_else(|| malformed("payload requires `expires_at_utc`"))?;
    let ops = value
        .get("operations")
        .and_then(CborValue::as_array)
        .ok_or_else(|| malformed("payload requires an `operations` array"))?;
    if ops.is_empty() || ops.len() > MAX_ZFIX_OPERATIONS {
        return Err(invalid("operations", "must hold 1..=64 operations"));
    }
    let operations = ops
        .iter()
        .map(decode_operation)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ZfixPatch {
        patch_id: fields.text("patch_id")?,
        target,
        issued_at_unix_ms: issued,
        expires_at_unix_ms: expires,
        summary: fields.text("summary")?,
        operations,
    })
}

fn require_change(op: &str, any: bool) -> Result<(), ZfixError> {
    if any {
        Ok(())
    } else {
        Err(invalid(op, "operation must change at least one field"))
    }
}

fn decode_operation(value: &CborValue) -> Result<ZfixOperation, ZfixError> {
    let name = value
        .get("op")
        .and_then(CborValue::as_text)
        .ok_or_else(|| malformed("operation requires an `op` text field"))?;
    match name {
        "printer_endpoint_tuning" => decode_printer(name, value),
        "pool_failover_tuning" => decode_pool(name, value),
        "watched_folder_tuning" => decode_watched_folder(name, value),
        "mqtt_tuning" => decode_mqtt(name, value),
        "template_import_draft" => {
            decode_import(name, value, true).map(ZfixOperation::TemplateImportDraft)
        }
        "fragment_import_draft" => {
            decode_import(name, value, false).map(ZfixOperation::FragmentImportDraft)
        }
        other => Err(ZfixError::UnknownOperation(other.to_owned())),
    }
}

fn decode_offset(fields: &Fields<'_>, key: &str) -> Result<Option<i64>, ZfixError> {
    let value = fields.opt_i64(key)?;
    if let Some(v) = value
        && v.unsigned_abs() > MAX_ZFIX_OFFSET_UM.unsigned_abs()
    {
        return Err(invalid(key, "must be within +/-50000 micrometers"));
    }
    Ok(value)
}

fn decode_printer(name: &str, value: &CborValue) -> Result<ZfixOperation, ZfixError> {
    let f = Fields::new(name, value)?;
    f.reject_unknown(&[
        "op",
        "printer_id",
        "dpi",
        "offset_x_um",
        "offset_y_um",
        "protocol",
    ])?;
    let dpi = f
        .opt_u64("dpi")?
        .map(|v| {
            u32::try_from(v)
                .ok()
                .filter(|d| ZFIX_ALLOWED_DPI.contains(d))
                .ok_or_else(|| invalid("dpi", "must be 203, 300 or 600"))
        })
        .transpose()?;
    let op = PrinterEndpointTuning {
        printer_id: f.text("printer_id")?,
        dpi,
        offset_x_um: decode_offset(&f, "offset_x_um")?,
        offset_y_um: decode_offset(&f, "offset_y_um")?,
        protocol: f.opt_enum("protocol", &ZFIX_ALLOWED_PROTOCOLS)?,
    };
    require_change(
        name,
        op.dpi.is_some()
            || op.offset_x_um.is_some()
            || op.offset_y_um.is_some()
            || op.protocol.is_some(),
    )?;
    Ok(ZfixOperation::PrinterEndpointTuning(op))
}

fn decode_pool(name: &str, value: &CborValue) -> Result<ZfixOperation, ZfixError> {
    let f = Fields::new(name, value)?;
    f.reject_unknown(&["op", "pool_id", "failover_policy", "max_in_flight"])?;
    let max_in_flight = f
        .opt_u64("max_in_flight")?
        .map(|v| {
            u32::try_from(v)
                .ok()
                .filter(|n| (1..=MAX_ZFIX_IN_FLIGHT).contains(n))
                .ok_or_else(|| invalid("max_in_flight", "must be within 1..=8"))
        })
        .transpose()?;
    let op = PoolFailoverTuning {
        pool_id: f.text("pool_id")?,
        failover_policy: f.opt_enum("failover_policy", &ZFIX_ALLOWED_FAILOVER_POLICIES)?,
        max_in_flight,
    };
    require_change(
        name,
        op.failover_policy.is_some() || op.max_in_flight.is_some(),
    )?;
    Ok(ZfixOperation::PoolFailoverTuning(op))
}

fn decode_watched_folder(name: &str, value: &CborValue) -> Result<ZfixOperation, ZfixError> {
    let f = Fields::new(name, value)?;
    f.reject_unknown(&["op", "rule_id", "enabled", "file_format"])?;
    let op = WatchedFolderTuning {
        rule_id: f.text("rule_id")?,
        enabled: f.opt_bool("enabled")?,
        file_format: f.opt_enum("file_format", &ZFIX_ALLOWED_FILE_FORMATS)?,
    };
    require_change(name, op.enabled.is_some() || op.file_format.is_some())?;
    Ok(ZfixOperation::WatchedFolderTuning(op))
}

fn decode_mqtt(name: &str, value: &CborValue) -> Result<ZfixOperation, ZfixError> {
    let f = Fields::new(name, value)?;
    f.reject_unknown(&["op", "config_id", "qos", "enabled"])?;
    let qos = f
        .opt_u64("qos")?
        .map(|v| {
            u8::try_from(v)
                .ok()
                .filter(|q| *q <= 2)
                .ok_or_else(|| invalid("qos", "must be 0, 1 or 2"))
        })
        .transpose()?;
    let op = MqttTuning {
        config_id: f.text("config_id")?,
        qos,
        enabled: f.opt_bool("enabled")?,
    };
    require_change(name, op.qos.is_some() || op.enabled.is_some())?;
    Ok(ZfixOperation::MqttTuning(op))
}

fn decode_import(name: &str, value: &CborValue, template: bool) -> Result<DraftImport, ZfixError> {
    let f = Fields::new(name, value)?;
    let mut allowed = vec![
        "op",
        "tenant_id",
        "slug",
        "name",
        "ir_payload",
        "lifecycle_state",
    ];
    if template {
        allowed.push("description");
    }
    f.reject_unknown(&allowed)?;
    let state = f.text("lifecycle_state")?;
    if state != ZFIX_DRAFT_STATE {
        return Err(ZfixError::ForbiddenTargetState(state));
    }
    let ir_payload = value
        .get("ir_payload")
        .and_then(CborValue::as_bytes)
        .ok_or_else(|| malformed("import requires `ir_payload` bytes"))?;
    if ir_payload.is_empty() || ir_payload.len() > MAX_ZFIX_IR_BYTES {
        return Err(invalid("ir_payload", "must be 1..=163840 bytes"));
    }
    Ok(DraftImport {
        tenant_id: f.text("tenant_id")?,
        slug: f.text("slug")?,
        name: f.text("name")?,
        description: f.opt_text("description")?,
        ir_payload: ir_payload.to_vec(),
    })
}

fn text(value: &str) -> CborValue {
    CborValue::Text(value.to_owned())
}

fn insert_opt<T>(
    map: &mut BTreeMap<String, CborValue>,
    key: &str,
    value: Option<T>,
    to: impl FnOnce(T) -> CborValue,
) {
    if let Some(v) = value {
        map.insert(key.to_owned(), to(v));
    }
}

fn operation_to_cbor(op: &ZfixOperation) -> CborValue {
    let mut map = BTreeMap::new();
    map.insert("op".to_owned(), text(op.wire_name()));
    match op {
        ZfixOperation::PrinterEndpointTuning(t) => {
            map.insert("printer_id".to_owned(), text(&t.printer_id));
            insert_opt(&mut map, "dpi", t.dpi, |v| {
                CborValue::Unsigned(u64::from(v))
            });
            insert_opt(&mut map, "offset_x_um", t.offset_x_um, CborValue::Integer);
            insert_opt(&mut map, "offset_y_um", t.offset_y_um, CborValue::Integer);
            insert_opt(&mut map, "protocol", t.protocol.as_deref(), text);
        }
        ZfixOperation::PoolFailoverTuning(t) => {
            map.insert("pool_id".to_owned(), text(&t.pool_id));
            insert_opt(
                &mut map,
                "failover_policy",
                t.failover_policy.as_deref(),
                text,
            );
            insert_opt(&mut map, "max_in_flight", t.max_in_flight, |v| {
                CborValue::Unsigned(u64::from(v))
            });
        }
        ZfixOperation::WatchedFolderTuning(t) => {
            map.insert("rule_id".to_owned(), text(&t.rule_id));
            insert_opt(&mut map, "enabled", t.enabled, CborValue::Bool);
            insert_opt(&mut map, "file_format", t.file_format.as_deref(), text);
        }
        ZfixOperation::MqttTuning(t) => {
            map.insert("config_id".to_owned(), text(&t.config_id));
            insert_opt(&mut map, "qos", t.qos, |v| {
                CborValue::Unsigned(u64::from(v))
            });
            insert_opt(&mut map, "enabled", t.enabled, CborValue::Bool);
        }
        ZfixOperation::TemplateImportDraft(i) | ZfixOperation::FragmentImportDraft(i) => {
            map.insert("tenant_id".to_owned(), text(&i.tenant_id));
            map.insert("slug".to_owned(), text(&i.slug));
            map.insert("name".to_owned(), text(&i.name));
            insert_opt(&mut map, "description", i.description.as_deref(), text);
            map.insert(
                "ir_payload".to_owned(),
                CborValue::Bytes(i.ir_payload.clone()),
            );
            map.insert("lifecycle_state".to_owned(), text(ZFIX_DRAFT_STATE));
        }
    }
    CborValue::Map(map)
}

fn patch_to_cbor(patch: &ZfixPatch) -> CborValue {
    let mut map = BTreeMap::new();
    map.insert("patch_id".to_owned(), text(&patch.patch_id));
    let target = match &patch.target {
        ZfixTarget::AnyNode => WILDCARD_TARGET,
        ZfixTarget::Node(node) => node.as_str(),
    };
    map.insert("target_node_or_wildcard".to_owned(), text(target));
    map.insert(
        "issued_at_utc".to_owned(),
        CborValue::Integer(patch.issued_at_unix_ms),
    );
    map.insert(
        "expires_at_utc".to_owned(),
        CborValue::Integer(patch.expires_at_unix_ms),
    );
    map.insert("summary".to_owned(), text(&patch.summary));
    map.insert(
        "operations".to_owned(),
        CborValue::Array(patch.operations.iter().map(operation_to_cbor).collect()),
    );
    CborValue::Map(map)
}
