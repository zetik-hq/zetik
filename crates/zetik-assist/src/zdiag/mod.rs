//! `.zdiag` Air-Gap Diagnostic Bundles: scrubbed Flight Recorder frames sealed to one recipient.
//!
//! Wire layout, in order:
//!
//! 1. Magic [`ZDIAG_MAGIC`] (8 bytes).
//! 2. Suite byte `0x12` (X25519 + ML-KEM-1024 + AES-256-GCM).
//! 3. Header length as a big-endian `u32`.
//! 4. Cleartext canonical CBOR header ([`ZdiagHeader`]).
//! 5. [`HybridEnvelope`] bytes sealed under [`Domain::Envelope`].
//!
//! Every byte before the envelope is the AEAD associated data, so a change to the
//! magic, suite, length, or header fails decryption. The plaintext is the canonical
//! CBOR map `{"frames": [...]}`, and its SHA-512 is recorded in the header.
//!
//! [`seal_zdiag`] scrubs every frame with [`PiiScrubber`] before encryption, and the
//! header always says `scrubbed: true`. There is no way to seal an unscrubbed bundle.

// Rust guideline compliant 2026-12-11

mod frame;

use std::collections::BTreeMap;

use thiserror::Error;
use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{
    CONTENT_HASH_LEN, CryptoError, Domain, HybridDecapsulationKey, HybridEncapsulationKey,
    HybridEnvelope, SuiteId, compute_content_hash,
};

pub use frame::{FlightRecorderFrame, PrinterProfile, PrinterStatusSnapshot};

use crate::scrub::{PiiScrubber, ScrubError};

/// Magic bytes that open every `.zdiag` bundle.
pub const ZDIAG_MAGIC: [u8; 8] = *b"ZTK\x01DIAG";

/// Hybrid KEM suite every `.zdiag` bundle is sealed with.
pub const ZDIAG_SUITE: SuiteId = SuiteId::X25519MlKem1024Aes256Gcm;

/// Header schema version written by this crate.
pub const ZDIAG_SCHEMA_VERSION: u64 = 1;

/// Most frames one bundle may hold; matches the Flight Recorder frame cap.
pub const MAX_ZDIAG_FRAMES: usize = 1_000;

/// Largest accepted cleartext header, in bytes.
pub const MAX_ZDIAG_HEADER_BYTES: usize = 4 * 1024;

/// Largest accepted plaintext payload, in bytes.
///
/// The Flight Recorder holds at most 50 MiB of frames; the extra 6 MiB covers the
/// CBOR framing around them.
pub const MAX_ZDIAG_PAYLOAD_BYTES: usize = 56 * 1024 * 1024;

/// Key identifier of the pinned Zetik Support encapsulation key.
pub const ZETIK_SUPPORT_ZDIAG_KEY_ID: &str = "zetik-support-zdiag-2026-12";

/// Bytes before the CBOR header: magic, suite, and the `u32` header length.
const PREAMBLE_LEN: usize = ZDIAG_MAGIC.len() + 1 + 4;

/// Envelope bytes around the AEAD plaintext for suite `0x12`: suite byte, X25519
/// ephemeral key, ML-KEM-1024 ciphertext, nonce, and GCM tag.
const ENVELOPE_OVERHEAD: usize = 1 + 32 + 1_568 + 12 + 16;

/// Largest accepted bundle, in bytes; checked before any parsing.
pub const MAX_ZDIAG_BUNDLE_BYTES: usize =
    PREAMBLE_LEN + MAX_ZDIAG_HEADER_BYTES + ENVELOPE_OVERHEAD + MAX_ZDIAG_PAYLOAD_BYTES;

/// Longest accepted recipient key identifier, in bytes.
const MAX_KEY_ID_LEN: usize = 128;

/// Nesting depth of the header: one map of scalars.
const HEADER_MAX_DEPTH: usize = 2;

/// Nesting depth of the payload: map, frame array, frame map, nested map, leaves.
const PAYLOAD_MAX_DEPTH: usize = 6;

/// Pinned Zetik Support encapsulation key (suite `0x12`, 1,601 bytes).
static ZETIK_SUPPORT_ZDIAG_KEY: &[u8] = include_bytes!("../../keys/zetik-support-zdiag-2026-12.ek");

/// Reason a `.zdiag` bundle could not be sealed or opened.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ZdiagError {
    /// The bundle is larger than [`MAX_ZDIAG_BUNDLE_BYTES`].
    #[error(".zdiag bundle of {actual} bytes exceeds the {max}-byte limit")]
    BundleTooLarge {
        /// Bundle length in bytes.
        actual: usize,
        /// Configured limit in bytes.
        max: usize,
    },
    /// The cleartext header is larger than [`MAX_ZDIAG_HEADER_BYTES`].
    #[error(".zdiag header of {actual} bytes exceeds the {max}-byte limit")]
    HeaderTooLarge {
        /// Declared header length in bytes.
        actual: u64,
        /// Configured limit in bytes.
        max: usize,
    },
    /// The plaintext payload is larger than [`MAX_ZDIAG_PAYLOAD_BYTES`].
    #[error(".zdiag payload of {actual} bytes exceeds the {max}-byte limit")]
    PayloadTooLarge {
        /// Payload length in bytes.
        actual: usize,
        /// Configured limit in bytes.
        max: usize,
    },
    /// More frames than [`MAX_ZDIAG_FRAMES`].
    #[error(".zdiag bundle holds {actual} frames, above the {max}-frame limit")]
    TooManyFrames {
        /// Frame count.
        actual: u64,
        /// Configured limit.
        max: usize,
    },
    /// The bundle, header, payload, or a frame is structurally invalid.
    #[error("malformed .zdiag bundle: {0}")]
    Malformed(&'static str),
    /// The header carries a schema version this crate does not read.
    #[error("unsupported .zdiag schema version {0}")]
    UnsupportedSchema(u64),
    /// The recipient key or key identifier is not acceptable.
    #[error("invalid .zdiag recipient: {0}")]
    InvalidRecipient(&'static str),
    /// Decapsulation or AEAD authentication failed: wrong key or tampered bundle.
    #[error(".zdiag decryption failed")]
    DecryptionFailed,
    /// The decrypted payload does not match the header's hash or frame count.
    #[error(".zdiag payload does not match its header")]
    PayloadHashMismatch,
    /// A frame could not be scrubbed.
    #[error("frame scrubbing failed: {0}")]
    Scrub(#[from] ScrubError),
    /// A cryptographic primitive failed while sealing or parsing the envelope.
    #[error("cryptographic failure: {0}")]
    Crypto(#[from] CryptoError),
}

/// Recipient a `.zdiag` bundle is sealed to: a key identifier and its encapsulation key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdiagRecipient {
    key_id: String,
    key: HybridEncapsulationKey,
}

impl ZdiagRecipient {
    /// Creates a recipient, such as an operator-configured customer or integrator key.
    ///
    /// # Errors
    ///
    /// Returns [`ZdiagError::InvalidRecipient`] when `key` is not suite `0x12`, or when
    /// `key_id` is empty, longer than 128 bytes, or holds characters other than ASCII
    /// letters, digits, `.`, `_`, `-`, and `:`.
    pub fn new(key_id: impl Into<String>, key: HybridEncapsulationKey) -> Result<Self, ZdiagError> {
        let key_id = key_id.into();
        if key.suite() != ZDIAG_SUITE {
            return Err(ZdiagError::InvalidRecipient(
                "encapsulation key must use suite 0x12 (X25519+ML-KEM-1024)",
            ));
        }
        let valid_chars = key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'));
        if key_id.is_empty() || key_id.len() > MAX_KEY_ID_LEN || !valid_chars {
            return Err(ZdiagError::InvalidRecipient(
                "key id must be 1 to 128 ASCII letters, digits, '.', '_', '-' or ':'",
            ));
        }
        Ok(Self { key_id, key })
    }

    /// Returns the pinned Zetik Support recipient, the default export target.
    ///
    /// # Panics
    ///
    /// Never in practice: the pinned key is embedded at compile time and its
    /// validity is checked by the crate's integration tests.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "the pinned key is a compile-time constant covered by integration tests"
    )]
    pub fn zetik_support() -> Self {
        let key = HybridEncapsulationKey::from_bytes(ZETIK_SUPPORT_ZDIAG_KEY)
            .expect("pinned Zetik Support key is a valid suite 0x12 encapsulation key");
        Self {
            key_id: ZETIK_SUPPORT_ZDIAG_KEY_ID.to_owned(),
            key,
        }
    }

    /// Returns the key identifier written into the bundle header.
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Returns the encapsulation key bundles are sealed to.
    #[must_use]
    pub fn encapsulation_key(&self) -> &HybridEncapsulationKey {
        &self.key
    }
}

/// Cleartext `.zdiag` header, bound into the envelope as associated data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdiagHeader {
    /// Header schema version; [`ZDIAG_SCHEMA_VERSION`] for bundles written by this crate.
    pub schema_version: u64,
    /// Identifier of the recipient key the bundle is sealed to.
    pub recipient_key_id: String,
    /// Export instant as an RFC 3339 UTC timestamp.
    pub created_at_utc: String,
    /// Number of frames in the payload.
    pub frame_count: u64,
    /// Always `true`: every frame went through the PII Scrubber.
    pub scrubbed: bool,
    /// SHA-512 of the plaintext payload.
    pub payload_sha512: [u8; CONTENT_HASH_LEN],
}

impl ZdiagHeader {
    fn to_cbor_bytes(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        map.insert(
            "schema_version".to_owned(),
            CborValue::Unsigned(self.schema_version),
        );
        map.insert(
            "recipient_key_id".to_owned(),
            CborValue::Text(self.recipient_key_id.clone()),
        );
        map.insert(
            "created_at_utc".to_owned(),
            CborValue::Text(self.created_at_utc.clone()),
        );
        map.insert(
            "frame_count".to_owned(),
            CborValue::Unsigned(self.frame_count),
        );
        map.insert("scrubbed".to_owned(), CborValue::Bool(self.scrubbed));
        map.insert(
            "payload_sha512".to_owned(),
            CborValue::Bytes(self.payload_sha512.to_vec()),
        );
        encode_canonical(&CborValue::Map(map))
    }

    fn from_cbor_bytes(bytes: &[u8]) -> Result<Self, ZdiagError> {
        let limits = DecodeLimits::new(MAX_ZDIAG_HEADER_BYTES, HEADER_MAX_DEPTH);
        let value = decode_canonical(bytes, &limits)
            .map_err(|_| ZdiagError::Malformed("header is not canonical CBOR"))?;
        let map = value
            .as_map()
            .ok_or(ZdiagError::Malformed("header is not a CBOR map"))?;
        if map.len() != 6 {
            return Err(ZdiagError::Malformed("header has unexpected fields"));
        }
        let schema_version = map
            .get("schema_version")
            .and_then(CborValue::as_u64)
            .ok_or(ZdiagError::Malformed("header schema_version is missing"))?;
        if schema_version != ZDIAG_SCHEMA_VERSION {
            return Err(ZdiagError::UnsupportedSchema(schema_version));
        }
        let text = |key: &str| {
            map.get(key)
                .and_then(CborValue::as_text)
                .map(str::to_owned)
                .ok_or(ZdiagError::Malformed("header text field is missing"))
        };
        let frame_count = map
            .get("frame_count")
            .and_then(CborValue::as_u64)
            .ok_or(ZdiagError::Malformed("header frame_count is missing"))?;
        check_frame_count(frame_count)?;
        let scrubbed = map
            .get("scrubbed")
            .and_then(CborValue::as_bool)
            .ok_or(ZdiagError::Malformed("header scrubbed flag is missing"))?;
        if !scrubbed {
            return Err(ZdiagError::Malformed("header must declare scrubbed: true"));
        }
        let payload_sha512 = map
            .get("payload_sha512")
            .and_then(CborValue::as_bytes)
            .and_then(|bytes| <[u8; CONTENT_HASH_LEN]>::try_from(bytes).ok())
            .ok_or(ZdiagError::Malformed(
                "header payload_sha512 is not 64 bytes",
            ))?;
        Ok(Self {
            schema_version,
            recipient_key_id: text("recipient_key_id")?,
            created_at_utc: text("created_at_utc")?,
            frame_count,
            scrubbed,
            payload_sha512,
        })
    }
}

/// Decrypted bundle: its header, the scrubbed frames, and the raw payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdiagContents {
    /// Authenticated header.
    pub header: ZdiagHeader,
    /// Scrubbed frames, oldest first.
    pub frames: Vec<FlightRecorderFrame>,
    /// Canonical CBOR plaintext the frames were decoded from.
    pub payload: Vec<u8>,
}

/// Scrubs `frames` and seals them into a `.zdiag` bundle for `recipient`.
///
/// `created_at_utc` is written into the header as given; callers pass an RFC 3339
/// UTC timestamp from their clock.
///
/// # Errors
///
/// Returns [`ZdiagError::TooManyFrames`] above [`MAX_ZDIAG_FRAMES`],
/// [`ZdiagError::PayloadTooLarge`] above [`MAX_ZDIAG_PAYLOAD_BYTES`],
/// [`ZdiagError::Malformed`] when the header exceeds its cap, [`ZdiagError::Scrub`]
/// when a frame cannot be scrubbed, and [`ZdiagError::Crypto`] when sealing fails.
pub fn seal_zdiag(
    frames: &[FlightRecorderFrame],
    recipient: &ZdiagRecipient,
    created_at_utc: &str,
) -> Result<Vec<u8>, ZdiagError> {
    let frame_count = u64::try_from(frames.len()).unwrap_or(u64::MAX);
    check_frame_count(frame_count)?;
    let scrubber = PiiScrubber::new();
    let clean_frames = frames
        .iter()
        .map(|frame| frame.scrubbed(scrubber).map(|clean| clean.to_cbor()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut payload_map = BTreeMap::new();
    payload_map.insert("frames".to_owned(), CborValue::Array(clean_frames));
    let payload = encode_canonical(&CborValue::Map(payload_map));
    if payload.len() > MAX_ZDIAG_PAYLOAD_BYTES {
        return Err(ZdiagError::PayloadTooLarge {
            actual: payload.len(),
            max: MAX_ZDIAG_PAYLOAD_BYTES,
        });
    }
    let header = ZdiagHeader {
        schema_version: ZDIAG_SCHEMA_VERSION,
        recipient_key_id: recipient.key_id.clone(),
        created_at_utc: created_at_utc.to_owned(),
        frame_count,
        scrubbed: true,
        payload_sha512: *compute_content_hash(&payload).as_bytes(),
    };
    let header_bytes = header.to_cbor_bytes();
    if header_bytes.len() > MAX_ZDIAG_HEADER_BYTES {
        return Err(ZdiagError::Malformed("header exceeds its size cap"));
    }
    let header_len = u32::try_from(header_bytes.len())
        .map_err(|_| ZdiagError::Malformed("header exceeds its size cap"))?;
    let mut bundle =
        Vec::with_capacity(PREAMBLE_LEN + header_bytes.len() + ENVELOPE_OVERHEAD + payload.len());
    bundle.extend_from_slice(&ZDIAG_MAGIC);
    bundle.push(ZDIAG_SUITE as u8);
    bundle.extend_from_slice(&header_len.to_be_bytes());
    bundle.extend_from_slice(&header_bytes);
    let envelope = recipient.key.seal(Domain::Envelope, &bundle, &payload)?;
    bundle.extend_from_slice(&envelope.to_bytes());
    Ok(bundle)
}

/// Reads the cleartext header without decrypting the bundle.
///
/// The header is not authenticated until [`open_zdiag`] succeeds; use it only to pick
/// the decryption key.
///
/// # Errors
///
/// Returns [`ZdiagError::BundleTooLarge`], [`ZdiagError::HeaderTooLarge`],
/// [`ZdiagError::TooManyFrames`], [`ZdiagError::UnsupportedSchema`], or
/// [`ZdiagError::Malformed`] when the framing or header is invalid.
pub fn read_zdiag_header(bundle: &[u8]) -> Result<ZdiagHeader, ZdiagError> {
    split_bundle(bundle).map(|(header, _)| header)
}

/// Decrypts and verifies a bundle with the recipient's decapsulation key.
///
/// # Errors
///
/// Returns every error of [`read_zdiag_header`], [`ZdiagError::DecryptionFailed`] when
/// the key is wrong or any authenticated byte was changed, and
/// [`ZdiagError::PayloadHashMismatch`] or [`ZdiagError::Malformed`] when the payload
/// does not match its header.
pub fn open_zdiag(
    bundle: &[u8],
    key: &HybridDecapsulationKey,
) -> Result<ZdiagContents, ZdiagError> {
    let (header, envelope_start) = split_bundle(bundle)?;
    let (aad, envelope_bytes) = bundle.split_at(envelope_start);
    let envelope = HybridEnvelope::from_bytes(envelope_bytes)?;
    let payload = key
        .open(Domain::Envelope, aad, &envelope)
        .map_err(|_| ZdiagError::DecryptionFailed)?;
    if *compute_content_hash(&payload).as_bytes() != header.payload_sha512 {
        return Err(ZdiagError::PayloadHashMismatch);
    }
    let limits = DecodeLimits::new(MAX_ZDIAG_PAYLOAD_BYTES, PAYLOAD_MAX_DEPTH);
    let value = decode_canonical(&payload, &limits)
        .map_err(|_| ZdiagError::Malformed("payload is not canonical CBOR"))?;
    let items = value
        .get("frames")
        .and_then(CborValue::as_array)
        .ok_or(ZdiagError::Malformed("payload frames array is missing"))?;
    if u64::try_from(items.len()).ok() != Some(header.frame_count) {
        return Err(ZdiagError::PayloadHashMismatch);
    }
    let frames = items
        .iter()
        .map(FlightRecorderFrame::from_cbor)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ZdiagContents {
        header,
        frames,
        payload,
    })
}

/// Checks the framing and decodes the header; returns it with the envelope offset.
fn split_bundle(bundle: &[u8]) -> Result<(ZdiagHeader, usize), ZdiagError> {
    if bundle.len() > MAX_ZDIAG_BUNDLE_BYTES {
        return Err(ZdiagError::BundleTooLarge {
            actual: bundle.len(),
            max: MAX_ZDIAG_BUNDLE_BYTES,
        });
    }
    let Some((preamble, rest)) = bundle.split_first_chunk::<PREAMBLE_LEN>() else {
        return Err(ZdiagError::Malformed("bundle is shorter than its preamble"));
    };
    if preamble[..ZDIAG_MAGIC.len()] != ZDIAG_MAGIC {
        return Err(ZdiagError::Malformed("bad magic"));
    }
    if preamble[ZDIAG_MAGIC.len()] != ZDIAG_SUITE as u8 {
        return Err(ZdiagError::Malformed("suite byte is not 0x12"));
    }
    let declared = u32::from_be_bytes([preamble[9], preamble[10], preamble[11], preamble[12]]);
    let header_len = usize::try_from(declared)
        .ok()
        .filter(|len| *len <= MAX_ZDIAG_HEADER_BYTES)
        .ok_or(ZdiagError::HeaderTooLarge {
            actual: u64::from(declared),
            max: MAX_ZDIAG_HEADER_BYTES,
        })?;
    let header_bytes = rest
        .get(..header_len)
        .ok_or(ZdiagError::Malformed("bundle ends inside its header"))?;
    let header = ZdiagHeader::from_cbor_bytes(header_bytes)?;
    Ok((header, PREAMBLE_LEN + header_len))
}

fn check_frame_count(frame_count: u64) -> Result<(), ZdiagError> {
    if usize::try_from(frame_count).map_or(true, |count| count > MAX_ZDIAG_FRAMES) {
        return Err(ZdiagError::TooManyFrames {
            actual: frame_count,
            max: MAX_ZDIAG_FRAMES,
        });
    }
    Ok(())
}
