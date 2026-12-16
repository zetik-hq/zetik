//! RSA-OAEP-SHA1 and RSASSA-PKCS1-v1_5-SHA256 (RFC 8017) for OPC-UA `Basic256Sha256`.
//!
//! Keys come from PKCS#8 or PKCS#1 DER (private) and X.509 DER (public). Modular
//! exponentiation uses `crypto-bigint`'s constant-time Montgomery ladder.

// Rust guideline compliant 2026-12-13

use std::fmt::{self, Debug, Formatter};

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::{BoxedUint, Odd};
use subtle::{Choice, ConditionallySelectable as _, ConstantTimeEq as _};
use zeroize::Zeroizing;

use crate::assist_channel::constant_time_eq_bytes;
use crate::error::CryptoError;
use crate::jws::{JwkPublicKey, build_emsa_pkcs1_v15_sha256, pad_be_to_len};
use crate::secret::SecretBytes;
use crate::sha1::{SHA1_LEN, compute_sha1};
use crate::x509::{extract_public_key_from_x509_der, parse_positive_der_integer, read_tlv};

/// Smallest accepted RSA modulus in bytes (2048 bits, the `Basic256Sha256` floor).
pub const MIN_RSA_MODULUS_BYTES: usize = 256;

/// Largest accepted RSA modulus in bytes (4096 bits, the `Basic256Sha256` ceiling).
pub const MAX_RSA_MODULUS_BYTES: usize = 512;

/// Largest accepted DER private key, in bytes.
const MAX_PRIVATE_KEY_DER_BYTES: usize = 16_384;

/// Largest accepted public exponent length, in bytes.
const MAX_EXPONENT_BYTES: usize = 8;

/// ASN.1 DER tag for `INTEGER`.
const TAG_INTEGER: u8 = 0x02;
/// ASN.1 DER tag for `OCTET STRING`.
const TAG_OCTET_STRING: u8 = 0x04;
/// ASN.1 DER tag for `NULL`.
const TAG_NULL: u8 = 0x05;
/// ASN.1 DER tag for `OBJECT IDENTIFIER`.
const TAG_OID: u8 = 0x06;
/// ASN.1 DER tag for `SEQUENCE`.
const TAG_SEQUENCE: u8 = 0x30;
/// DER-encoded OID `1.2.840.113549.1.1.1` (`rsaEncryption`).
const OID_RSA_ENCRYPTION: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];

/// `SHA-1` of the empty OAEP label (RFC 8017 7.1.1 step 2a).
const EMPTY_LABEL_SHA1: [u8; SHA1_LEN] = [
    0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90,
    0xaf, 0xd8, 0x07, 0x09,
];

/// RSA public key (modulus and exponent) for encryption and verification.
#[derive(Clone, PartialEq, Eq)]
pub struct RsaPublicKey {
    modulus: Vec<u8>,
    exponent: u64,
}

impl Debug for RsaPublicKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("RsaPublicKey")
            .field("bits", &(self.modulus.len() * 8))
            .field("exponent", &self.exponent)
            .finish()
    }
}

impl RsaPublicKey {
    /// Reads the RSA public key of a DER-encoded X.509 certificate.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] for malformed DER, a non-RSA key,
    /// or a modulus outside 2048..=4096 bits.
    pub fn from_x509_der(cert_der: &[u8]) -> Result<Self, CryptoError> {
        match extract_public_key_from_x509_der(cert_der)? {
            JwkPublicKey::Rsa {
                modulus_be,
                exponent_be,
            } => Self::from_parts(&modulus_be, &exponent_be),
            _ => Err(CryptoError::KeyParsingFailed),
        }
    }

    fn from_parts(modulus: &[u8], exponent: &[u8]) -> Result<Self, CryptoError> {
        let modulus = strip_leading_zeros(modulus);
        if !(MIN_RSA_MODULUS_BYTES..=MAX_RSA_MODULUS_BYTES).contains(&modulus.len())
            || modulus.last().is_none_or(|byte| byte & 1 == 0)
        {
            return Err(CryptoError::KeyParsingFailed);
        }
        let exponent = strip_leading_zeros(exponent);
        if exponent.is_empty() || exponent.len() > MAX_EXPONENT_BYTES {
            return Err(CryptoError::KeyParsingFailed);
        }
        let value = exponent
            .iter()
            .fold(0_u64, |acc, byte| (acc << 8) | u64::from(*byte));
        if value < 3 || value.is_multiple_of(2) {
            return Err(CryptoError::KeyParsingFailed);
        }
        Ok(Self {
            modulus: modulus.to_vec(),
            exponent: value,
        })
    }

    /// Returns the modulus length in bytes (the ciphertext and signature length).
    #[must_use]
    pub fn modulus_len(&self) -> usize {
        self.modulus.len()
    }

    /// Returns the largest plaintext one RSA-OAEP-SHA1 block can carry.
    #[must_use]
    pub fn oaep_sha1_max_plaintext_len(&self) -> usize {
        self.modulus.len() - 2 * SHA1_LEN - 2
    }

    /// Checks an RSASSA-PKCS1-v1_5 `SHA-256` signature over `message`.
    #[must_use]
    pub fn verify_pkcs1v15_sha256(&self, message: &[u8], signature: &[u8]) -> bool {
        let k = self.modulus.len();
        if signature.len() != k {
            return false;
        }
        let Ok(expected) = build_emsa_pkcs1_v15_sha256(k, message) else {
            return false;
        };
        match mod_pow(&self.modulus, signature, &self.exponent.to_be_bytes()) {
            Ok(em) => constant_time_eq_bytes(&em, &expected),
            Err(_) => false,
        }
    }

    /// Encrypts one block with RSA-OAEP (`SHA-1`, MGF1-`SHA-1`, empty label).
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidCiphertext`] when `plaintext` exceeds
    /// [`RsaPublicKey::oaep_sha1_max_plaintext_len`], or [`CryptoError::RngFailure`].
    pub fn encrypt_oaep_sha1(&self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let k = self.modulus.len();
        if plaintext.len() > self.oaep_sha1_max_plaintext_len() {
            return Err(CryptoError::InvalidCiphertext);
        }
        let db_len = k - SHA1_LEN - 1;
        let mut db = Zeroizing::new(vec![0_u8; db_len]);
        db[..SHA1_LEN].copy_from_slice(&EMPTY_LABEL_SHA1);
        let message_start = db_len - plaintext.len();
        db[message_start - 1] = 0x01;
        db[message_start..].copy_from_slice(plaintext);

        let mut seed = Zeroizing::new([0_u8; SHA1_LEN]);
        getrandom::fill(seed.as_mut_slice()).map_err(|_| CryptoError::RngFailure)?;
        xor_in_place(&mut db, &mgf1_sha1(seed.as_slice(), db_len));
        xor_in_place(seed.as_mut_slice(), &mgf1_sha1(&db, SHA1_LEN));

        let mut em = Zeroizing::new(Vec::with_capacity(k));
        em.push(0x00);
        em.extend_from_slice(seed.as_slice());
        em.extend_from_slice(&db);
        mod_pow(&self.modulus, &em, &self.exponent.to_be_bytes())
    }
}

/// RSA private key for decryption and signing; `Debug` is redacted.
#[derive(Clone)]
pub struct RsaPrivateKey {
    public: RsaPublicKey,
    private_exponent: SecretBytes,
}

impl Debug for RsaPrivateKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RsaPrivateKey([REDACTED; {} bits])",
            self.public.modulus.len() * 8
        )
    }
}

impl RsaPrivateKey {
    /// Reads an unencrypted PKCS#8 `PrivateKeyInfo` holding an RSA key.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] for malformed or non-RSA DER.
    pub fn from_pkcs8_der(der: &[u8]) -> Result<Self, CryptoError> {
        check_der_len(der)?;
        let mut outer = der;
        let mut info = read_tlv(&mut outer, TAG_SEQUENCE)?;
        if !outer.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        let version = read_tlv(&mut info, TAG_INTEGER)?;
        if version != [0x00] {
            return Err(CryptoError::KeyParsingFailed);
        }
        let mut algorithm = read_tlv(&mut info, TAG_SEQUENCE)?;
        if read_tlv(&mut algorithm, TAG_OID)? != OID_RSA_ENCRYPTION {
            return Err(CryptoError::KeyParsingFailed);
        }
        if !algorithm.is_empty() && !read_tlv(&mut algorithm, TAG_NULL)?.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        let key = read_tlv(&mut info, TAG_OCTET_STRING)?;
        Self::from_pkcs1_der(key)
    }

    /// Reads a PKCS#1 two-prime `RSAPrivateKey`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] for malformed DER or a key outside
    /// 2048..=4096 bits.
    pub fn from_pkcs1_der(der: &[u8]) -> Result<Self, CryptoError> {
        check_der_len(der)?;
        let mut outer = der;
        let mut key = read_tlv(&mut outer, TAG_SEQUENCE)?;
        if !outer.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        if read_tlv(&mut key, TAG_INTEGER)? != [0x00] {
            return Err(CryptoError::KeyParsingFailed);
        }
        let modulus = parse_positive_der_integer(read_tlv(&mut key, TAG_INTEGER)?)?;
        let exponent = parse_positive_der_integer(read_tlv(&mut key, TAG_INTEGER)?)?;
        let private_exponent = SecretBytes::new(parse_positive_der_integer(read_tlv(
            &mut key,
            TAG_INTEGER,
        )?)?);
        // prime1, prime2, exponent1, exponent2, coefficient: present but unused.
        for _ in 0..5 {
            let _component = read_tlv(&mut key, TAG_INTEGER)?;
        }
        if !key.is_empty() {
            return Err(CryptoError::KeyParsingFailed);
        }
        let public = RsaPublicKey::from_parts(&modulus, &exponent)?;
        if strip_leading_zeros(private_exponent.as_slice()).len() > public.modulus.len() {
            return Err(CryptoError::KeyParsingFailed);
        }
        Ok(Self {
            public,
            private_exponent,
        })
    }

    /// Returns the matching public key.
    #[must_use]
    pub fn public_key(&self) -> RsaPublicKey {
        self.public.clone()
    }

    /// Returns the modulus length in bytes (the ciphertext and signature length).
    #[must_use]
    pub fn modulus_len(&self) -> usize {
        self.public.modulus_len()
    }

    /// Signs `message` with RSASSA-PKCS1-v1_5 and `SHA-256`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] when the key is inconsistent.
    pub fn sign_pkcs1v15_sha256(&self, message: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let em = build_emsa_pkcs1_v15_sha256(self.modulus_len(), message)?;
        let signature = self.raw_private(&em)?;
        // Fault check: a signature that does not verify must never leave the key.
        if self.public.verify_pkcs1v15_sha256(message, &signature) {
            Ok(signature)
        } else {
            Err(CryptoError::KeyParsingFailed)
        }
    }

    /// Decrypts one RSA-OAEP block (`SHA-1`, MGF1-`SHA-1`, empty label).
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::DecryptionFailed`] for a ciphertext of the wrong
    /// length, out of range, or with invalid OAEP padding.
    pub fn decrypt_oaep_sha1(&self, ciphertext: &[u8]) -> Result<SecretBytes, CryptoError> {
        let k = self.modulus_len();
        if ciphertext.len() != k {
            return Err(CryptoError::DecryptionFailed);
        }
        let em = Zeroizing::new(
            self.raw_private(ciphertext)
                .map_err(|_| CryptoError::DecryptionFailed)?,
        );
        let mut seed = Zeroizing::new(em[1..=SHA1_LEN].to_vec());
        let mut db = Zeroizing::new(em[SHA1_LEN + 1..].to_vec());
        xor_in_place(&mut seed, &mgf1_sha1(&db, SHA1_LEN));
        let db_mask = mgf1_sha1(&seed, db.len());
        xor_in_place(&mut db, &db_mask);

        let mut valid = em[0].ct_eq(&0) & db[..SHA1_LEN].ct_eq(&EMPTY_LABEL_SHA1);
        // Scan the whole padding string without branching on secret bytes.
        let mut found = Choice::from(0);
        let mut separator = 0_u64;
        for (index, byte) in (0_u64..).zip(db.iter()).skip(SHA1_LEN) {
            let is_one = byte.ct_eq(&1);
            let is_zero = byte.ct_eq(&0);
            separator.conditional_assign(&index, !found & is_one);
            valid &= found | is_zero | is_one;
            found |= is_one;
        }
        valid &= found;
        let start = usize::try_from(separator)
            .map_err(|_| CryptoError::DecryptionFailed)?
            .saturating_add(1);
        if bool::from(valid) {
            Ok(SecretBytes::new(db[start..].to_vec()))
        } else {
            Err(CryptoError::DecryptionFailed)
        }
    }

    fn raw_private(&self, input: &[u8]) -> Result<Vec<u8>, CryptoError> {
        mod_pow(
            &self.public.modulus,
            input,
            self.private_exponent.as_slice(),
        )
    }
}

/// Generates `len` bytes from the operating system CSPRNG (OPC-UA nonces).
///
/// # Errors
///
/// Returns [`CryptoError::RngFailure`] when the CSPRNG is unavailable.
pub fn random_bytes(len: usize) -> Result<Vec<u8>, CryptoError> {
    let mut bytes = vec![0_u8; len];
    getrandom::fill(&mut bytes).map_err(|_| CryptoError::RngFailure)?;
    Ok(bytes)
}

fn check_der_len(der: &[u8]) -> Result<(), CryptoError> {
    if der.is_empty() || der.len() > MAX_PRIVATE_KEY_DER_BYTES {
        return Err(CryptoError::KeyParsingFailed);
    }
    Ok(())
}

fn bit_len(bytes: usize) -> Result<u32, CryptoError> {
    u32::try_from(bytes.saturating_mul(8)).map_err(|_| CryptoError::KeyParsingFailed)
}

/// Computes `input^exponent mod modulus`, left-padded to the modulus length.
fn mod_pow(modulus: &[u8], input: &[u8], exponent: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let k = modulus.len();
    if input.len() != k {
        return Err(CryptoError::InvalidCiphertext);
    }
    let bits = bit_len(k)?;
    let n = BoxedUint::from_be_slice(modulus, bits).map_err(|_| CryptoError::KeyParsingFailed)?;
    let odd_n = Odd::new(n)
        .into_option()
        .ok_or(CryptoError::KeyParsingFailed)?;
    let value =
        BoxedUint::from_be_slice(input, bits).map_err(|_| CryptoError::InvalidCiphertext)?;
    if value >= *odd_n.as_ref() {
        return Err(CryptoError::InvalidCiphertext);
    }
    let exponent =
        pad_be_to_len(strip_leading_zeros(exponent), k).ok_or(CryptoError::KeyParsingFailed)?;
    let exponent =
        BoxedUint::from_be_slice(&exponent, bits).map_err(|_| CryptoError::KeyParsingFailed)?;
    let params = BoxedMontyParams::new(odd_n);
    let result = BoxedMontyForm::new(value, &params)
        .pow(&exponent)
        .retrieve();
    pad_be_to_len(&result.to_be_bytes(), k).ok_or(CryptoError::InvalidCiphertext)
}

/// MGF1 with `SHA-1` (RFC 8017 B.2.1).
fn mgf1_sha1(seed: &[u8], len: usize) -> Zeroizing<Vec<u8>> {
    let mut mask = Zeroizing::new(Vec::with_capacity(len + SHA1_LEN));
    let mut input = Zeroizing::new(Vec::with_capacity(seed.len() + 4));
    let mut counter = 0_u32;
    while mask.len() < len {
        input.clear();
        input.extend_from_slice(seed);
        input.extend_from_slice(&counter.to_be_bytes());
        mask.extend_from_slice(&compute_sha1(input.as_slice()));
        counter = counter.wrapping_add(1);
    }
    mask.truncate(len);
    mask
}

fn xor_in_place(target: &mut [u8], mask: &[u8]) {
    for (byte, mask_byte) in target.iter_mut().zip(mask) {
        *byte ^= mask_byte;
    }
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first = bytes
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(bytes.len());
    &bytes[first..]
}
