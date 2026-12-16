//! Pure-Rust X.509 SPKI public-key extraction and `SHA-384` digest helpers for XML-DSig.

// Rust guideline compliant 2026-10-09

use sha2::{Digest as _, Sha384};

use crate::error::CryptoError;
use crate::jws::JwkPublicKey;

/// Maximum accepted DER-encoded X.509 certificate size in bytes (64 KiB).
///
/// Bounds untrusted certificate inputs before ASN.1 DER parsing.
pub const MAX_X509_CERT_DER_BYTES: usize = 65_536;

/// Length of a raw `SHA-384` digest in bytes.
///
/// Defined by FIPS 180-4 (`SHA-384` produces a 384-bit / 48-byte digest).
pub const SHA384_LEN: usize = 48;

/// ASN.1 DER tag for `INTEGER`.
const TAG_INTEGER: u8 = 0x02;
/// ASN.1 DER tag for `BIT STRING`.
const TAG_BIT_STRING: u8 = 0x03;
/// ASN.1 DER tag for `OBJECT IDENTIFIER`.
const TAG_OID: u8 = 0x06;
/// ASN.1 DER tag for `SEQUENCE`.
const TAG_SEQUENCE: u8 = 0x30;
/// ASN.1 DER tag for context-specific explicit `[0]` (`TBSCertificate.version`).
const TAG_EXPLICIT_0: u8 = 0xA0;

/// DER-encoded OID `1.3.101.112` (`id-Ed25519`).
const OID_ED25519: &[u8] = &[0x2B, 0x65, 0x70];
/// DER-encoded OID `1.2.840.10045.2.1` (`id-ecPublicKey`).
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
/// DER-encoded OID `1.2.840.10045.3.1.7` (`secp256r1` / `prime256v1`).
const OID_P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
/// DER-encoded OID `1.3.132.0.34` (`secp384r1`).
const OID_P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
/// DER-encoded OID `1.2.840.113549.1.1.1` (`rsaEncryption`).
const OID_RSA_ENCRYPTION: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];

/// Computes the raw 48-byte `SHA-384` digest of `content`.
///
/// # Examples
///
/// ```
/// use zetik_crypto::compute_sha384;
///
/// let digest = compute_sha384(b"abc");
/// assert_eq!(digest[..4], [0xcb, 0x00, 0x75, 0x3f]);
/// ```
#[must_use]
pub fn compute_sha384(content: impl AsRef<[u8]>) -> [u8; SHA384_LEN] {
    let digest = Sha384::digest(content.as_ref());
    let mut out = [0_u8; SHA384_LEN];
    out.copy_from_slice(&digest);
    out
}

/// Extracts a verifying public key from a DER-encoded X.509 certificate.
///
/// Supports Ed25519, ECDSA P-256, ECDSA P-384, and RSA `SubjectPublicKeyInfo` structures
/// for SAML 2.0 XML-DSig verification.
///
/// # Errors
///
/// Returns [`CryptoError::KeyParsingFailed`] if `cert_der` exceeds [`MAX_X509_CERT_DER_BYTES`],
/// is not valid ASN.1 DER, or carries an unsupported public key algorithm or encoding.
pub fn extract_public_key_from_x509_der(
    cert_der: impl AsRef<[u8]>,
) -> Result<JwkPublicKey, CryptoError> {
    let bytes = cert_der.as_ref();
    if bytes.is_empty() || bytes.len() > MAX_X509_CERT_DER_BYTES {
        return Err(CryptoError::KeyParsingFailed);
    }

    let mut outer = bytes;
    let cert_body = read_tlv(&mut outer, TAG_SEQUENCE)?;
    if !outer.is_empty() {
        return Err(CryptoError::KeyParsingFailed);
    }

    let mut cert_cursor = cert_body;
    let tbs_body = read_tlv(&mut cert_cursor, TAG_SEQUENCE)?;
    // Skip signatureAlgorithm and signatureValue, ensuring they are well-formed TLV elements.
    let _sig_alg = read_tlv(&mut cert_cursor, TAG_SEQUENCE)?;
    let _sig_val = read_tlv(&mut cert_cursor, TAG_BIT_STRING)?;
    if !cert_cursor.is_empty() {
        return Err(CryptoError::KeyParsingFailed);
    }

    let mut tbs = tbs_body;
    // Optional [0] EXPLICIT version (present in X.509 v2/v3).
    if tbs.first() == Some(&TAG_EXPLICIT_0) {
        let _version = read_tlv(&mut tbs, TAG_EXPLICIT_0)?;
    }
    let _serial = read_tlv(&mut tbs, TAG_INTEGER)?;
    let _tbs_sig_alg = read_tlv(&mut tbs, TAG_SEQUENCE)?;
    let _issuer = read_tlv(&mut tbs, TAG_SEQUENCE)?;
    let _validity = read_tlv(&mut tbs, TAG_SEQUENCE)?;
    let _subject = read_tlv(&mut tbs, TAG_SEQUENCE)?;
    let spki = read_tlv(&mut tbs, TAG_SEQUENCE)?;

    parse_subject_public_key_info(spki)
}

fn parse_subject_public_key_info(spki: &[u8]) -> Result<JwkPublicKey, CryptoError> {
    let mut cursor = spki;
    let alg_seq = read_tlv(&mut cursor, TAG_SEQUENCE)?;
    let bit_string = read_tlv(&mut cursor, TAG_BIT_STRING)?;
    if !cursor.is_empty() {
        return Err(CryptoError::KeyParsingFailed);
    }

    let Some((&unused_bits, key_bytes)) = bit_string.split_first() else {
        return Err(CryptoError::KeyParsingFailed);
    };
    if unused_bits != 0 {
        return Err(CryptoError::KeyParsingFailed);
    }

    let mut alg_cursor = alg_seq;
    let oid = read_tlv(&mut alg_cursor, TAG_OID)?;

    if oid == OID_ED25519 {
        let public_key: [u8; 32] = key_bytes
            .try_into()
            .map_err(|_| CryptoError::KeyParsingFailed)?;
        return Ok(JwkPublicKey::Ed25519 { public_key });
    }

    if oid == OID_EC_PUBLIC_KEY {
        let curve_oid = read_tlv(&mut alg_cursor, TAG_OID)?;
        if !alg_cursor.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        if curve_oid == OID_P256 {
            if key_bytes.len() != 65 || key_bytes[0] != 0x04 {
                return Err(CryptoError::KeyParsingFailed);
            }
            let mut x = [0_u8; 32];
            let mut y = [0_u8; 32];
            x.copy_from_slice(&key_bytes[1..33]);
            y.copy_from_slice(&key_bytes[33..65]);
            return Ok(JwkPublicKey::P256 { x, y });
        }
        if curve_oid == OID_P384 {
            if key_bytes.len() != 97 || key_bytes[0] != 0x04 {
                return Err(CryptoError::KeyParsingFailed);
            }
            let mut x = [0_u8; 48];
            let mut y = [0_u8; 48];
            x.copy_from_slice(&key_bytes[1..49]);
            y.copy_from_slice(&key_bytes[49..97]);
            return Ok(JwkPublicKey::P384 { x, y });
        }
        return Err(CryptoError::KeyParsingFailed);
    }

    if oid == OID_RSA_ENCRYPTION {
        let mut rsa_outer = key_bytes;
        let rsa_seq = read_tlv(&mut rsa_outer, TAG_SEQUENCE)?;
        if !rsa_outer.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        let mut rsa_cursor = rsa_seq;
        let n_raw = read_tlv(&mut rsa_cursor, TAG_INTEGER)?;
        let e_raw = read_tlv(&mut rsa_cursor, TAG_INTEGER)?;
        if !rsa_cursor.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        let modulus_be = parse_positive_der_integer(n_raw)?;
        let exponent_be = parse_positive_der_integer(e_raw)?;
        return Ok(JwkPublicKey::Rsa {
            modulus_be,
            exponent_be,
        });
    }

    Err(CryptoError::KeyParsingFailed)
}

pub(crate) fn parse_positive_der_integer(raw: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if raw.is_empty() {
        return Err(CryptoError::KeyParsingFailed);
    }
    // Negative ASN.1 INTEGER (high bit set without leading 0x00) is invalid for RSA n/e.
    if (raw[0] & 0x80) != 0 {
        return Err(CryptoError::KeyParsingFailed);
    }
    let trimmed = if raw[0] == 0x00 && raw.len() > 1 {
        &raw[1..]
    } else {
        raw
    };
    Ok(trimmed.to_vec())
}

pub(crate) fn read_tlv<'a>(
    cursor: &mut &'a [u8],
    expected_tag: u8,
) -> Result<&'a [u8], CryptoError> {
    let Some((&tag, rest)) = cursor.split_first() else {
        return Err(CryptoError::KeyParsingFailed);
    };
    if tag != expected_tag {
        return Err(CryptoError::KeyParsingFailed);
    }
    let Some((&first_len, mut after_len)) = rest.split_first() else {
        return Err(CryptoError::KeyParsingFailed);
    };

    let len = if (first_len & 0x80) == 0 {
        usize::from(first_len)
    } else {
        let num_octets = usize::from(first_len & 0x7F);
        // Reject indefinite length (0) and lengths exceeding 4 bytes.
        if num_octets == 0 || num_octets > 4 || after_len.len() < num_octets {
            return Err(CryptoError::KeyParsingFailed);
        }
        let (len_bytes, tail) = after_len.split_at(num_octets);
        // Strict DER: reject non-canonical leading 0x00 in long-form length.
        if len_bytes[0] == 0x00 {
            return Err(CryptoError::KeyParsingFailed);
        }
        let mut computed = 0_usize;
        for &b in len_bytes {
            computed = (computed << 8) | usize::from(b);
        }
        if computed < 128 {
            return Err(CryptoError::KeyParsingFailed);
        }
        after_len = tail;
        computed
    };

    if after_len.len() < len {
        return Err(CryptoError::KeyParsingFailed);
    }
    let (value, remaining) = after_len.split_at(len);
    *cursor = remaining;
    Ok(value)
}
