//! Ephemeral 21 CFR Part 11 `Ed25519 + ML-DSA-65` demo approval signing and verification.

// Rust guideline compliant 2026-10-09

use core::fmt::{Debug, Formatter};

use serde::{Deserialize, Serialize};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId,
    compute_content_hash,
};

use crate::error::WasmError;

/// Required byte length of a deterministic `CompositeSigningKey::from_seed` master seed.
const SEED_BYTE_LEN: usize = 64;

/// Required byte length of a `SHA-512` revision commit hash (`128` hex characters).
const REVISION_SHA512_BYTE_LEN: usize = 64;

/// Encoded Ed25519 signature component length in bytes inside `Ed25519 + ML-DSA-65`.
const ED25519_SIG_BYTES: usize = 64;

/// Encoded ML-DSA-65 signature component length in bytes per FIPS 204.
const ML_DSA_65_SIG_BYTES: usize = 3309;

/// Total serialized composite `Ed25519 + ML-DSA-65` signature length (`1 + 64 + 3309`).
const COMPOSITE_SIG_BYTES: usize = 1 + ED25519_SIG_BYTES + ML_DSA_65_SIG_BYTES;

/// Enumerated 21 CFR Part 11 meaning attached to an electronic approval signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DemoSignatureMeaning {
    /// Promotion of a template revision from QA review to approved production.
    ApprovedForProduction,
    /// Rejection of a template revision back to draft during QA review.
    RejectedQa,
    /// Retirement of an obsolete production template revision.
    RetiredObsolete,
}

/// Request accepted by [`sign_demo_approval_inner`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DemoApprovalRequest {
    /// Hex-encoded `SHA-512` commit hash of the template revision (`128` hex chars).
    pub revision_sha512: String,
    /// Stable identifier of the QA reviewer signing the approval.
    pub reviewer_id: String,
    /// Enumerated 21 CFR Part 11 electronic signature meaning.
    pub signature_meaning: DemoSignatureMeaning,
    /// Mandatory regulatory justification recorded in the signed statement.
    pub regulatory_reason: String,
    /// ISO-8601 / RFC-3339 UTC timestamp string supplied by the caller.
    pub signed_at_iso: String,
    /// Optional 64-byte (`128` hex char) seed for deterministic test key generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_hex: Option<String>,
}

impl Debug for DemoApprovalRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DemoApprovalRequest")
            .field("revision_sha512", &self.revision_sha512)
            .field("reviewer_id", &self.reviewer_id)
            .field("signature_meaning", &self.signature_meaning)
            .field("regulatory_reason", &self.regulatory_reason)
            .field("signed_at_iso", &self.signed_at_iso)
            .field("seed_hex", &self.seed_hex.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Canonical 21 CFR Part 11 demo approval payload signed under `Domain::TemplateApproval`.
///
/// Fields are declared in lexicographical key order so compact JSON serialization is canonical.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DemoApprovalPayload {
    /// Explicit marker distinguishing browser Playground ephemeral seals from production seals.
    pub ephemeral_demo: bool,
    /// Mandatory regulatory justification recorded in the signed statement.
    pub regulatory_reason: String,
    /// Stable identifier of the QA reviewer signing the approval.
    pub reviewer_id: String,
    /// Lowercase 128-character hexadecimal `SHA-512` commit hash of the approved revision.
    pub revision_sha512: String,
    /// Enumerated 21 CFR Part 11 electronic signature meaning.
    pub signature_meaning: DemoSignatureMeaning,
    /// ISO-8601 / RFC-3339 UTC timestamp string.
    pub signed_at_iso: String,
}

/// Signed `Ed25519 + ML-DSA-65` demo approval artifact returned by [`sign_demo_approval_inner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoApprovalSeal {
    /// Cryptographic suite identifier (`Ed25519+ML-DSA-65`).
    pub suite: String,
    /// Domain separation context (`zetik.v1.sig.template-approval`).
    pub domain: String,
    /// Explicit flag marking this seal as an ephemeral browser Playground artifact.
    pub ephemeral_demo: bool,
    /// Structured canonical approval payload.
    pub payload: DemoApprovalPayload,
    /// Exact canonical UTF-8 JSON bytes signed by the composite key.
    pub canonical_payload: String,
    /// Lowercase 128-character hexadecimal `SHA-512` digest of [`Self::canonical_payload`].
    pub signed_message_digest: String,
    /// Self-verification status checked via `zetik-crypto` immediately after signing.
    pub verification_status: bool,
    /// Lowercase hex-encoded serialized [`CompositeVerifyingKey`] (`1 + 32 + 1952` bytes).
    pub public_key_hex: String,
    /// Lowercase hex-encoded serialized [`CompositeSignature`] (`1 + 64 + 3309` bytes).
    pub signature_hex: String,
    /// Byte length of the classical Ed25519 signature component (`64`).
    pub ed25519_sig_bytes: usize,
    /// Byte length of the post-quantum ML-DSA-65 signature component (`3309`).
    pub ml_dsa_65_sig_bytes: usize,
    /// Total serialized composite signature byte length (`3374`).
    pub composite_sig_bytes: usize,
}

/// Request accepted by [`verify_demo_approval_inner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DemoApprovalVerifyRequest {
    /// Hex-encoded serialized [`CompositeVerifyingKey`].
    pub public_key_hex: String,
    /// Exact canonical UTF-8 JSON payload bytes to verify.
    pub canonical_payload: String,
    /// Hex-encoded serialized [`CompositeSignature`].
    pub signature_hex: String,
}

/// Independent verification verdict returned by [`verify_demo_approval_inner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoApprovalVerification {
    /// `true` only when both Ed25519 and ML-DSA-65 verify and `ephemeral_demo` is `true`.
    pub valid: bool,
    /// Parsed composite suite name when the public key is structurally valid.
    pub suite: Option<String>,
    /// Domain separation context checked during verification.
    pub domain: String,
    /// Whether the verified canonical payload carries `ephemeral_demo: true`.
    pub ephemeral_demo: bool,
    /// Human-readable failure detail when `valid` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Signs a canonical 21 CFR Part 11 demo approval payload using `Ed25519 + ML-DSA-65`.
///
/// Generates a fresh ephemeral in-memory keypair unless `seed_hex` (64 bytes, 128 hex chars)
/// is provided for deterministic testing. Always stamps `ephemeral_demo: true` in the signed
/// canonical payload and signs under [`Domain::TemplateApproval`].
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if `request_json` or any field is malformed,
/// [`WasmError::Crypto`] if key generation or signing fails, or [`WasmError::Serialization`]
/// if the output cannot be serialized.
pub fn sign_demo_approval_inner(request_json: &str) -> Result<String, WasmError> {
    let request: DemoApprovalRequest =
        serde_json::from_str(request_json).map_err(|err| WasmError::InvalidOptionsJson {
            reason: err.to_string(),
        })?;

    let revision_bytes = decode_hex_exact(&request.revision_sha512, REVISION_SHA512_BYTE_LEN)
        .map_err(|reason| WasmError::InvalidOptionsJson {
            reason: format!("invalid revision_sha512: {reason}"),
        })?;
    let reviewer_id = require_non_empty("reviewer_id", &request.reviewer_id)?;
    let regulatory_reason = require_non_empty("regulatory_reason", &request.regulatory_reason)?;
    let signed_at_iso = require_non_empty("signed_at_iso", &request.signed_at_iso)?;

    let signing_key = match request.seed_hex.as_deref() {
        Some(seed_hex) => {
            let seed_vec = decode_hex_exact(seed_hex, SEED_BYTE_LEN).map_err(|reason| {
                WasmError::InvalidOptionsJson {
                    reason: format!("invalid seed_hex: {reason}"),
                }
            })?;
            let mut seed = [0_u8; SEED_BYTE_LEN];
            seed.copy_from_slice(&seed_vec);
            CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
        }
        None => CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65),
    }
    .map_err(|err| WasmError::Crypto {
        reason: err.to_string(),
    })?;

    let payload = DemoApprovalPayload {
        ephemeral_demo: true,
        regulatory_reason,
        reviewer_id,
        revision_sha512: encode_hex(&revision_bytes),
        signature_meaning: request.signature_meaning,
        signed_at_iso,
    };
    let canonical_payload =
        serde_json::to_string(&payload).map_err(|err| WasmError::Serialization {
            reason: err.to_string(),
        })?;

    let signature = signing_key
        .sign(Domain::TemplateApproval, canonical_payload.as_bytes())
        .map_err(|err| WasmError::Crypto {
            reason: err.to_string(),
        })?;
    let verifying_key = signing_key.verifying_key();
    let signed_message_digest = compute_content_hash(canonical_payload.as_bytes()).to_string();
    let verification_status = verifying_key
        .verify(
            Domain::TemplateApproval,
            canonical_payload.as_bytes(),
            &signature,
        )
        .is_ok();

    let seal = DemoApprovalSeal {
        suite: SuiteId::Ed25519MlDsa65.to_string(),
        domain: domain_label(),
        ephemeral_demo: true,
        payload,
        canonical_payload,
        signed_message_digest,
        verification_status,
        public_key_hex: encode_hex(&verifying_key.to_bytes()),
        signature_hex: encode_hex(&signature.to_bytes()),
        ed25519_sig_bytes: ED25519_SIG_BYTES,
        ml_dsa_65_sig_bytes: ML_DSA_65_SIG_BYTES,
        composite_sig_bytes: COMPOSITE_SIG_BYTES,
    };

    serde_json::to_string(&seal).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

/// Independently verifies an `Ed25519 + ML-DSA-65` demo approval seal under `TemplateApproval`.
///
/// Cryptographic verification failures, malformed key/signature encodings, or missing
/// `ephemeral_demo: true` flags return a structured JSON [`DemoApprovalVerification`] with
/// `valid: false` rather than throwing, so browser UIs can surface tamper diagnostics directly.
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if `request_json` is not valid JSON or
/// [`WasmError::Serialization`] if the verification result cannot be serialized.
pub fn verify_demo_approval_inner(request_json: &str) -> Result<String, WasmError> {
    let request: DemoApprovalVerifyRequest =
        serde_json::from_str(request_json).map_err(|err| WasmError::InvalidOptionsJson {
            reason: err.to_string(),
        })?;

    let outcome = evaluate_verification(&request);
    serde_json::to_string(&outcome).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

fn evaluate_verification(request: &DemoApprovalVerifyRequest) -> DemoApprovalVerification {
    let domain = domain_label();
    let Ok(pk_bytes) = decode_hex(&request.public_key_hex) else {
        return invalid_outcome(None, domain, false, "public_key_hex is not valid hex");
    };
    let verifying_key = match CompositeVerifyingKey::from_bytes(&pk_bytes) {
        Ok(vk) => vk,
        Err(err) => {
            return invalid_outcome(
                None,
                domain,
                false,
                &format!("invalid composite public key: {err}"),
            );
        }
    };
    let suite_name = verifying_key.suite().to_string();
    if verifying_key.suite() != SuiteId::Ed25519MlDsa65 {
        return invalid_outcome(
            Some(suite_name),
            domain,
            false,
            "unsupported suite: expected Ed25519+ML-DSA-65",
        );
    }

    let Ok(sig_bytes) = decode_hex(&request.signature_hex) else {
        return invalid_outcome(
            Some(suite_name),
            domain,
            false,
            "signature_hex is not valid hex",
        );
    };
    let signature = match CompositeSignature::from_bytes(&sig_bytes) {
        Ok(sig) => sig,
        Err(err) => {
            return invalid_outcome(
                Some(suite_name),
                domain,
                false,
                &format!("invalid composite signature: {err}"),
            );
        }
    };

    let parsed_payload = serde_json::from_str::<DemoApprovalPayload>(&request.canonical_payload);
    let ephemeral_demo = parsed_payload
        .as_ref()
        .is_ok_and(|payload| payload.ephemeral_demo);

    if let Err(err) = verifying_key.verify(
        Domain::TemplateApproval,
        request.canonical_payload.as_bytes(),
        &signature,
    ) {
        return invalid_outcome(
            Some(suite_name),
            domain,
            ephemeral_demo,
            &format!("composite signature verification failed: {err}"),
        );
    }

    match parsed_payload {
        Ok(payload) if payload.ephemeral_demo => DemoApprovalVerification {
            valid: true,
            suite: Some(suite_name),
            domain,
            ephemeral_demo: true,
            reason: None,
        },
        Ok(_) => invalid_outcome(
            Some(suite_name),
            domain,
            false,
            "canonical payload must set ephemeral_demo to true",
        ),
        Err(err) => invalid_outcome(
            Some(suite_name),
            domain,
            false,
            &format!("canonical payload is not a valid demo approval payload: {err}"),
        ),
    }
}

fn invalid_outcome(
    suite: Option<String>,
    domain: String,
    ephemeral_demo: bool,
    reason: &str,
) -> DemoApprovalVerification {
    DemoApprovalVerification {
        valid: false,
        suite,
        domain,
        ephemeral_demo,
        reason: Some(reason.to_owned()),
    }
}

fn domain_label() -> String {
    String::from_utf8_lossy(Domain::TemplateApproval.as_bytes()).into_owned()
}

fn require_non_empty(field: &str, value: &str) -> Result<String, WasmError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(WasmError::InvalidOptionsJson {
            reason: format!("{field} must not be empty"),
        });
    }
    Ok(trimmed.to_owned())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn decode_hex_exact(input: &str, expected_bytes: usize) -> Result<Vec<u8>, String> {
    let bytes = decode_hex(input)?;
    if bytes.len() != expected_bytes {
        return Err(format!(
            "expected {expected_bytes} bytes ({} hex chars), got {} bytes",
            expected_bytes * 2,
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err("odd number of hexadecimal characters".to_owned());
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    let raw = trimmed.as_bytes();
    let (pairs, _) = raw.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!("invalid hex byte 0x{byte:02x}")),
    }
}
