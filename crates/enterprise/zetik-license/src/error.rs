//! Error type returned by `zetik-license` parsing and verification.

// Rust guideline compliant 2026-12-11

use zetik_crypto::cbor::CborError;

/// Errors returned while parsing, signing, or verifying license artifacts.
///
/// Every verification failure is fail-closed: callers must treat any error as "no
/// valid license" and keep the previously installed state.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LicenseError {
    /// The artifact exceeds its named byte cap; nothing was allocated or parsed.
    #[error("license artifact too large: {len} bytes exceeds the {max}-byte cap")]
    InputTooLarge {
        /// Length of the rejected input.
        len: usize,
        /// Cap that applies to this artifact.
        max: usize,
    },
    /// The artifact does not start with the expected 8-byte magic header.
    #[error("unrecognized artifact magic header")]
    BadMagic,
    /// The suite byte is not the one this artifact type requires.
    #[error("unexpected signature suite byte 0x{0:02x}")]
    UnexpectedSuite(u8),
    /// The artifact ends before its payload and signature trailer.
    #[error("truncated license artifact")]
    Truncated,
    /// The payload is not canonical, bounded CBOR.
    #[error("malformed payload CBOR: {0}")]
    Cbor(#[from] CborError),
    /// The payload decoded but violates the field schema.
    #[error("invalid payload field `{field}`: {reason}")]
    InvalidField {
        /// Name of the offending field.
        field: &'static str,
        /// Why the value was refused.
        reason: &'static str,
    },
    /// A signature component failed verification.
    #[error("license signature verification failed")]
    SignatureInvalid,
    /// No trusted delegation certificate or direct key matches `issuer_key_id`.
    #[error("no trusted license issuing key with id `{0}`")]
    UnknownIssuerKey(String),
    /// The issuing key id appears in a trusted certificate's revocation list.
    #[error("license issuing key `{0}` is revoked")]
    IssuerKeyRevoked(String),
    /// The license was issued before its delegation certificate's validity window.
    #[error("license issued before its delegation certificate became valid")]
    DelegationNotYetValid,
    /// The license was issued after its delegation certificate's validity window ended.
    #[error("license issued after its delegation certificate expired")]
    DelegationExpired,
    /// A trust anchor or signing key uses the wrong signature suite.
    #[error("key suite {actual} is not valid here (expected {expected})")]
    WrongKeySuite {
        /// Suite the role requires.
        expected: &'static str,
        /// Suite the supplied key carries.
        actual: String,
    },
    /// The string is not a valid `NODE-XXXX-XXXX-XXXX` Hardware Fingerprint.
    #[error("invalid Hardware Fingerprint format")]
    InvalidFingerprint,
    /// Persisted state bytes have the wrong length or layout.
    #[error("invalid persisted state: {0}")]
    InvalidState(&'static str),
    /// The platform random source failed.
    #[error("system random number generator failure")]
    RngFailure,
    /// A filesystem operation on persisted license state failed.
    #[error("license state I/O failed: {0}")]
    Io(String),
    /// A lower-level cryptographic operation failed while signing.
    #[error("cryptographic operation failed: {0}")]
    Crypto(String),
}
