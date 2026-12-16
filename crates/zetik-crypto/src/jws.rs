//! Pure-Rust JSON Web Signature (JWS) verification for OIDC JWKS tokens.

// Rust guideline compliant 2026-10-09

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::{BoxedUint, Odd};
use ed25519_dalek::{Signature as Ed25519Signature, VerifyingKey as Ed25519VerifyingKey};
use signature::Verifier as _;

use crate::assist_channel::constant_time_eq_bytes;
use crate::error::CryptoError;
use crate::sha256::{SHA256_LEN, compute_sha256};

/// Minimum accepted RSA modulus size in bytes (2048 bits, NIST SP 800-57).
const MIN_RSA_MODULUS_BYTES: usize = 256;

/// Maximum accepted RSA modulus size in bytes (8192 bits) to bound verification CPU cost.
const MAX_RSA_MODULUS_BYTES: usize = 1024;

/// Maximum accepted RSA public exponent length in bytes (64-bit unsigned integer).
const MAX_RSA_EXPONENT_BYTES: usize = 8;

/// Minimum `0xFF` padding bytes required by RFC 8017 EMSA-PKCS1-v1_5.
const MIN_PKCS1_PS_BYTES: usize = 8;

/// DER-encoded `DigestInfo` prefix for SHA-256 (RFC 8017 Section 9.2).
const SHA256_DIGEST_INFO_PREFIX: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

/// Supported JWS signature algorithms for OIDC ID token verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JwsAlgorithm {
    /// Ed25519 signature (`EdDSA`, RFC 8037).
    EdDsa,
    /// ECDSA using P-256 and SHA-256 (`ES256`, RFC 7518).
    Es256,
    /// ECDSA using P-384 and SHA-384 (`ES384`, RFC 7518).
    Es384,
    /// RSASSA-PKCS1-v1_5 using SHA-256 (`RS256`, RFC 7518).
    Rs256,
}

impl JwsAlgorithm {
    /// Parses a standard JWA `alg` header identifier.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] if `name` is not a supported JWS algorithm.
    pub fn parse_jwa(name: &str) -> Result<Self, CryptoError> {
        match name {
            "EdDSA" => Ok(Self::EdDsa),
            "ES256" => Ok(Self::Es256),
            "ES384" => Ok(Self::Es384),
            "RS256" => Ok(Self::Rs256),
            _ => Err(CryptoError::KeyParsingFailed),
        }
    }

    /// Returns the canonical JWA `alg` header identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EdDsa => "EdDSA",
            Self::Es256 => "ES256",
            Self::Es384 => "ES384",
            Self::Rs256 => "RS256",
        }
    }
}

/// Public verifying key material decoded from a JSON Web Key (JWK).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwkPublicKey {
    /// Octet key pair (`kty = "OKP"`, `crv = "Ed25519"`).
    Ed25519 {
        /// Raw 32-byte Ed25519 verifying key (`x`).
        public_key: [u8; 32],
    },
    /// Elliptic-curve P-256 public key (`kty = "EC"`, `crv = "P-256"`).
    P256 {
        /// 32-byte big-endian affine `x` coordinate.
        x: [u8; 32],
        /// 32-byte big-endian affine `y` coordinate.
        y: [u8; 32],
    },
    /// Elliptic-curve P-384 public key (`kty = "EC"`, `crv = "P-384"`).
    P384 {
        /// 48-byte big-endian affine `x` coordinate.
        x: [u8; 48],
        /// 48-byte big-endian affine `y` coordinate.
        y: [u8; 48],
    },
    /// RSA public key (`kty = "RSA"`).
    Rsa {
        /// Big-endian unsigned modulus bytes (`n`).
        modulus_be: Vec<u8>,
        /// Big-endian unsigned public exponent bytes (`e`).
        exponent_be: Vec<u8>,
    },
}

/// Verifies a detached JWS signature over `signing_input` using `public_key`.
///
/// # Errors
///
/// Returns [`CryptoError::KeyParsingFailed`] if the key material is malformed or
/// incompatible with `algorithm`, [`CryptoError::InvalidSignatureLength`] if the
/// signature length does not match `algorithm`, or [`CryptoError::VerificationFailed`]
/// if cryptographic verification fails.
pub fn verify_jws_signature(
    algorithm: JwsAlgorithm,
    public_key: &JwkPublicKey,
    signing_input: impl AsRef<[u8]>,
    signature: impl AsRef<[u8]>,
) -> Result<(), CryptoError> {
    let msg = signing_input.as_ref();
    let sig = signature.as_ref();

    match (algorithm, public_key) {
        (JwsAlgorithm::EdDsa, JwkPublicKey::Ed25519 { public_key }) => {
            verify_ed25519(public_key, msg, sig)
        }
        (JwsAlgorithm::Es256, JwkPublicKey::P256 { x, y }) => verify_es256(x, y, msg, sig),
        (JwsAlgorithm::Es384, JwkPublicKey::P384 { x, y }) => verify_es384(x, y, msg, sig),
        (
            JwsAlgorithm::Rs256,
            JwkPublicKey::Rsa {
                modulus_be,
                exponent_be,
            },
        ) => verify_rs256(modulus_be, exponent_be, msg, sig),
        _ => Err(CryptoError::KeyParsingFailed),
    }
}

fn verify_ed25519(public_key: &[u8; 32], msg: &[u8], sig: &[u8]) -> Result<(), CryptoError> {
    let vk =
        Ed25519VerifyingKey::from_bytes(public_key).map_err(|_| CryptoError::KeyParsingFailed)?;
    let sig_arr: [u8; 64] = sig
        .try_into()
        .map_err(|_| CryptoError::InvalidSignatureLength {
            expected: 64,
            actual: sig.len(),
        })?;
    let parsed_sig = Ed25519Signature::from_bytes(&sig_arr);
    vk.verify_strict(msg, &parsed_sig)
        .map_err(|_| CryptoError::VerificationFailed)
}

fn verify_es256(x: &[u8; 32], y: &[u8; 32], msg: &[u8], sig: &[u8]) -> Result<(), CryptoError> {
    if sig.len() != 64 {
        return Err(CryptoError::InvalidSignatureLength {
            expected: 64,
            actual: sig.len(),
        });
    }
    let mut sec1 = [0_u8; 65];
    sec1[0] = 0x04;
    sec1[1..33].copy_from_slice(x);
    sec1[33..65].copy_from_slice(y);
    let vk = p256::ecdsa::VerifyingKey::from_sec1_bytes(&sec1)
        .map_err(|_| CryptoError::KeyParsingFailed)?;
    let parsed_sig =
        p256::ecdsa::Signature::from_slice(sig).map_err(|_| CryptoError::VerificationFailed)?;
    vk.verify(msg, &parsed_sig)
        .map_err(|_| CryptoError::VerificationFailed)
}

fn verify_es384(x: &[u8; 48], y: &[u8; 48], msg: &[u8], sig: &[u8]) -> Result<(), CryptoError> {
    if sig.len() != 96 {
        return Err(CryptoError::InvalidSignatureLength {
            expected: 96,
            actual: sig.len(),
        });
    }
    let mut sec1 = [0_u8; 97];
    sec1[0] = 0x04;
    sec1[1..49].copy_from_slice(x);
    sec1[49..97].copy_from_slice(y);
    let vk = p384::ecdsa::VerifyingKey::from_sec1_bytes(&sec1)
        .map_err(|_| CryptoError::KeyParsingFailed)?;
    let parsed_sig =
        p384::ecdsa::Signature::from_slice(sig).map_err(|_| CryptoError::VerificationFailed)?;
    vk.verify(msg, &parsed_sig)
        .map_err(|_| CryptoError::VerificationFailed)
}

fn verify_rs256(
    modulus_be: &[u8],
    exponent_be: &[u8],
    msg: &[u8],
    sig: &[u8],
) -> Result<(), CryptoError> {
    let n_trimmed = strip_leading_zeros(modulus_be);
    let e_trimmed = strip_leading_zeros(exponent_be);

    if n_trimmed.len() < MIN_RSA_MODULUS_BYTES || n_trimmed.len() > MAX_RSA_MODULUS_BYTES {
        return Err(CryptoError::KeyParsingFailed);
    }
    if e_trimmed.is_empty() || e_trimmed.len() > MAX_RSA_EXPONENT_BYTES {
        return Err(CryptoError::KeyParsingFailed);
    }
    let mut e_u64 = 0_u64;
    for &byte in e_trimmed {
        e_u64 = (e_u64 << 8) | u64::from(byte);
    }
    if e_u64 < 3 || e_u64.is_multiple_of(2) {
        return Err(CryptoError::KeyParsingFailed);
    }

    let k = n_trimmed.len();
    if sig.len() != k {
        return Err(CryptoError::InvalidSignatureLength {
            expected: k,
            actual: sig.len(),
        });
    }

    let bits = u32::try_from(k.saturating_mul(8)).map_err(|_| CryptoError::KeyParsingFailed)?;
    let n_uint =
        BoxedUint::from_be_slice(n_trimmed, bits).map_err(|_| CryptoError::KeyParsingFailed)?;
    let odd_n = Odd::new(n_uint)
        .into_option()
        .ok_or(CryptoError::KeyParsingFailed)?;
    let s_uint =
        BoxedUint::from_be_slice(sig, bits).map_err(|_| CryptoError::VerificationFailed)?;
    if s_uint >= *odd_n.as_ref() {
        return Err(CryptoError::VerificationFailed);
    }

    let params = BoxedMontyParams::new(odd_n);
    let base = BoxedMontyForm::new(s_uint, &params);
    let exp = BoxedUint::from(e_u64);
    let em_uint = base.pow(&exp).retrieve();
    let em_raw = em_uint.to_be_bytes();
    let em = pad_be_to_len(&em_raw, k).ok_or(CryptoError::VerificationFailed)?;

    let expected_em = build_emsa_pkcs1_v15_sha256(k, msg)?;
    if constant_time_eq_bytes(&em, &expected_em) {
        Ok(())
    } else {
        Err(CryptoError::VerificationFailed)
    }
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first_non_zero = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    &bytes[first_non_zero..]
}

pub(crate) fn pad_be_to_len(bytes: &[u8], target_len: usize) -> Option<Vec<u8>> {
    let trimmed = strip_leading_zeros(bytes);
    if trimmed.len() > target_len {
        return None;
    }
    let mut out = vec![0_u8; target_len];
    let offset = target_len - trimmed.len();
    out[offset..].copy_from_slice(trimmed);
    Some(out)
}

pub(crate) fn build_emsa_pkcs1_v15_sha256(k: usize, msg: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let t_len = SHA256_DIGEST_INFO_PREFIX.len() + SHA256_LEN;
    if k < t_len + MIN_PKCS1_PS_BYTES + 3 {
        return Err(CryptoError::KeyParsingFailed);
    }
    let ps_len = k - t_len - 3;
    let digest = compute_sha256(msg);
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x01);
    em.resize(2 + ps_len, 0xFF);
    em.push(0x00);
    em.extend_from_slice(&SHA256_DIGEST_INFO_PREFIX);
    em.extend_from_slice(&digest);
    Ok(em)
}
