//! Hybrid post-quantum KEM (`X25519 + ML-KEM-768/1024`) and `AES-256-GCM` AEAD envelopes.
//!
//! Combines classical X25519 Diffie-Hellman with FIPS 203 ML-KEM shared secrets using a
//! KMAC256 transcript-bound combiner before encrypting payloads with `AES-256-GCM`.

// Rust guideline compliant 2026-10-09

use core::fmt::{Debug, Formatter};

use aes_gcm::{
    Aes256Gcm, KeyInit as _, Nonce,
    aead::{Aead as _, Payload},
};
use ml_kem::{
    Decapsulate as _, DecapsulationKey768, DecapsulationKey1024, EncapsulationKey768,
    EncapsulationKey1024, KeyExport as _,
};
use sha2::{Digest as _, Sha512};
use subtle::ConstantTimeEq as _;
use tiny_keccak::{Hasher as _, Kmac};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::suite::{Domain, SuiteId, frame_domain_message};

/// Length of an AES-256 key in bytes.
const AES256_KEY_LEN: usize = 32;
/// Length of an AES-256-GCM nonce in bytes (96 bits).
const AES_GCM_NONCE_LEN: usize = 12;
/// Minimum AES-256-GCM ciphertext length (16-byte authentication tag).
const AES_GCM_TAG_LEN: usize = 16;
/// Length of an X25519 public key in bytes.
const X25519_PK_LEN: usize = 32;
/// Encoded ML-KEM-768 encapsulation key length per FIPS 203.
const ML_KEM_768_EK_LEN: usize = 1184;
/// Encoded ML-KEM-768 ciphertext length per FIPS 203.
const ML_KEM_768_CT_LEN: usize = 1088;
/// Encoded ML-KEM-1024 encapsulation key length per FIPS 203.
const ML_KEM_1024_EK_LEN: usize = 1568;
/// Encoded ML-KEM-1024 ciphertext length per FIPS 203.
const ML_KEM_1024_CT_LEN: usize = 1568;

/// Domain prefix for deterministic KEM sub-key derivation.
const KEM_KEYGEN_PREFIX: &[u8] = b"ZTK-KEM-KEYGEN-v1";
/// KMAC256 customization string for the hybrid shared-secret combiner.
const HYBRID_COMBINER_CUSTOM: &[u8] = b"ZTK-HYBRID-KEM-COMBINER-v1";

/// 256-bit symmetric key for `AES-256-GCM` authenticated encryption.
///
/// Key bytes are zeroized on drop and redacted in [`Debug`] output.
pub struct SymmetricKey {
    bytes: Zeroizing<[u8; AES256_KEY_LEN]>,
}

impl Debug for SymmetricKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str("SymmetricKey([REDACTED])")
    }
}

impl SymmetricKey {
    /// Creates a [`SymmetricKey`] from raw 32-byte key material.
    #[must_use]
    pub fn from_bytes(bytes: [u8; AES256_KEY_LEN]) -> Self {
        Self {
            bytes: Zeroizing::new(bytes),
        }
    }

    /// Generates a fresh 256-bit symmetric key from the system CSPRNG.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::RngFailure`] if the platform random source fails.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut bytes = [0_u8; AES256_KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|_| CryptoError::RngFailure)?;
        Ok(Self::from_bytes(bytes))
    }

    /// Borrows the underlying 32-byte key slice.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; AES256_KEY_LEN] {
        &self.bytes
    }
}

/// Encrypts `plaintext` with `AES-256-GCM` using `key`, 96-bit `nonce`, and associated data `aad`.
///
/// # Errors
///
/// Returns [`CryptoError::DecryptionFailed`] if the AEAD cipher rejects the input parameters.
pub fn encrypt_aead(
    key: &SymmetricKey,
    nonce: &[u8; AES_GCM_NONCE_LEN],
    aad: impl AsRef<[u8]>,
    plaintext: impl AsRef<[u8]>,
) -> Result<Vec<u8>, CryptoError> {
    let cipher =
        Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| CryptoError::KeyParsingFailed)?;
    let nonce_arr = Nonce::from(*nonce);
    cipher
        .encrypt(
            &nonce_arr,
            Payload {
                msg: plaintext.as_ref(),
                aad: aad.as_ref(),
            },
        )
        .map_err(|_| CryptoError::DecryptionFailed)
}

/// Decrypts `ciphertext` with `AES-256-GCM` using `key`, 96-bit `nonce`, and associated data `aad`.
///
/// # Errors
///
/// Returns [`CryptoError::DecryptionFailed`] if authentication fails or parameters do not match.
pub fn decrypt_aead(
    key: &SymmetricKey,
    nonce: &[u8; AES_GCM_NONCE_LEN],
    aad: impl AsRef<[u8]>,
    ciphertext: impl AsRef<[u8]>,
) -> Result<Vec<u8>, CryptoError> {
    let cipher =
        Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| CryptoError::KeyParsingFailed)?;
    let nonce_arr = Nonce::from(*nonce);
    cipher
        .decrypt(
            &nonce_arr,
            Payload {
                msg: ciphertext.as_ref(),
                aad: aad.as_ref(),
            },
        )
        .map_err(|_| CryptoError::DecryptionFailed)
}

fn derive_subseed_64(suite: SuiteId, label: &[u8], master_seed: &[u8; 64]) -> Zeroizing<[u8; 64]> {
    let mut hasher = Sha512::new();
    hasher.update(KEM_KEYGEN_PREFIX);
    hasher.update([suite.as_byte()]);
    hasher.update(label);
    hasher.update(master_seed);
    let digest = Zeroizing::new(hasher.finalize());
    let mut out = Zeroizing::new([0_u8; 64]);
    out.copy_from_slice(&digest[..64]);
    out
}

fn combine_hybrid_secret(
    suite: SuiteId,
    domain: Domain,
    x25519_ss: &[u8; 32],
    ml_kem_ss: &[u8; 32],
    x25519_eph_pk: &[u8; X25519_PK_LEN],
    x25519_rec_pk: &[u8; X25519_PK_LEN],
    ml_kem_ct: &[u8],
) -> Result<SymmetricKey, CryptoError> {
    // Reject contributory all-zero X25519 shared secrets in constant time.
    let zero_32 = [0_u8; 32];
    if bool::from(x25519_ss.ct_eq(&zero_32)) {
        return Err(CryptoError::DecryptionFailed);
    }

    let mut ikm = Zeroizing::new([0_u8; 64]);
    ikm[..32].copy_from_slice(x25519_ss);
    ikm[32..].copy_from_slice(ml_kem_ss);

    let mut kmac = Kmac::v256(&*ikm, HYBRID_COMBINER_CUSTOM);
    kmac.update(&[suite.as_byte()]);
    kmac.update(domain.as_bytes());
    kmac.update(x25519_eph_pk);
    kmac.update(x25519_rec_pk);
    kmac.update(ml_kem_ct);

    let mut key_bytes = [0_u8; AES256_KEY_LEN];
    kmac.finalize(&mut key_bytes);
    Ok(SymmetricKey::from_bytes(key_bytes))
}

enum HybridDecapsulationKeyInner {
    X25519MlKem768 {
        x25519: X25519StaticSecret,
        ml_kem: Box<DecapsulationKey768>,
    },
    X25519MlKem1024 {
        x25519: X25519StaticSecret,
        ml_kem: Box<DecapsulationKey1024>,
    },
}

/// Private decapsulation key for a hybrid `X25519 + ML-KEM` envelope suite.
///
/// Secret key material is zeroized on drop and redacted in [`Debug`] output.
pub struct HybridDecapsulationKey {
    inner: HybridDecapsulationKeyInner,
}

impl Debug for HybridDecapsulationKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        write!(f, "HybridDecapsulationKey({}, [REDACTED])", self.suite())
    }
}

impl HybridDecapsulationKey {
    /// Generates a fresh hybrid decapsulation keypair using the system CSPRNG.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnsupportedSuite`] if `suite` is not an implemented KEM suite,
    /// or [`CryptoError::RngFailure`] if the platform random source fails.
    pub fn generate(suite: SuiteId) -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0_u8; 64]);
        getrandom::fill(&mut *seed).map_err(|_| CryptoError::RngFailure)?;
        Self::from_seed(suite, &seed)
    }

    /// Deterministically derives a hybrid decapsulation keypair from a 64-byte master seed.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnsupportedSuite`] if `suite` is not an implemented KEM suite.
    pub fn from_seed(suite: SuiteId, seed: &[u8; 64]) -> Result<Self, CryptoError> {
        match suite {
            SuiteId::X25519MlKem768Aes256Gcm => {
                let x_full = derive_subseed_64(suite, b"x25519", seed);
                let mut x_seed = Zeroizing::new([0_u8; 32]);
                x_seed.copy_from_slice(&x_full[..32]);
                let ml_seed = derive_subseed_64(suite, b"ml-kem-768", seed);

                let x25519 = X25519StaticSecret::from(*x_seed);
                let ml_kem = Box::new(DecapsulationKey768::from_seed((*ml_seed).into()));
                Ok(Self {
                    inner: HybridDecapsulationKeyInner::X25519MlKem768 { x25519, ml_kem },
                })
            }
            SuiteId::X25519MlKem1024Aes256Gcm => {
                let x_full = derive_subseed_64(suite, b"x25519", seed);
                let mut x_seed = Zeroizing::new([0_u8; 32]);
                x_seed.copy_from_slice(&x_full[..32]);
                let ml_seed = derive_subseed_64(suite, b"ml-kem-1024", seed);

                let x25519 = X25519StaticSecret::from(*x_seed);
                let ml_kem = Box::new(DecapsulationKey1024::from_seed((*ml_seed).into()));
                Ok(Self {
                    inner: HybridDecapsulationKeyInner::X25519MlKem1024 { x25519, ml_kem },
                })
            }
            other => Err(CryptoError::UnsupportedSuite(other)),
        }
    }

    /// Returns the cryptographic suite identifier of this decapsulation key.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        match &self.inner {
            HybridDecapsulationKeyInner::X25519MlKem768 { .. } => SuiteId::X25519MlKem768Aes256Gcm,
            HybridDecapsulationKeyInner::X25519MlKem1024 { .. } => {
                SuiteId::X25519MlKem1024Aes256Gcm
            }
        }
    }

    /// Derives the corresponding public [`HybridEncapsulationKey`].
    #[must_use]
    pub fn encapsulation_key(&self) -> HybridEncapsulationKey {
        match &self.inner {
            HybridDecapsulationKeyInner::X25519MlKem768 { x25519, ml_kem } => {
                HybridEncapsulationKey {
                    suite: SuiteId::X25519MlKem768Aes256Gcm,
                    x25519_pk: X25519PublicKey::from(x25519).to_bytes(),
                    ml_kem_ek: ml_kem.encapsulation_key().to_bytes().as_slice().to_vec(),
                }
            }
            HybridDecapsulationKeyInner::X25519MlKem1024 { x25519, ml_kem } => {
                HybridEncapsulationKey {
                    suite: SuiteId::X25519MlKem1024Aes256Gcm,
                    x25519_pk: X25519PublicKey::from(x25519).to_bytes(),
                    ml_kem_ek: ml_kem.encapsulation_key().to_bytes().as_slice().to_vec(),
                }
            }
        }
    }

    /// Decapsulates and decrypts a [`HybridEnvelope`] under `domain` and associated data `aad`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::SuiteMismatch`] if the envelope suite does not match this key,
    /// or [`CryptoError::DecryptionFailed`] if decapsulation or AEAD authentication fails.
    pub fn open(
        &self,
        domain: Domain,
        aad: impl AsRef<[u8]>,
        envelope: &HybridEnvelope,
    ) -> Result<Vec<u8>, CryptoError> {
        let suite = self.suite();
        if envelope.suite != suite {
            return Err(CryptoError::SuiteMismatch {
                expected: suite,
                actual: envelope.suite,
            });
        }

        let eph_pk = X25519PublicKey::from(envelope.x25519_eph_pk);
        let (x25519_ss, rec_pk, ml_kem_ss) = match &self.inner {
            HybridDecapsulationKeyInner::X25519MlKem768 { x25519, ml_kem } => {
                let x_ss = Zeroizing::new(x25519.diffie_hellman(&eph_pk).to_bytes());
                let rec = X25519PublicKey::from(x25519).to_bytes();
                let Ok(ct_arr) = envelope.ml_kem_ct.as_slice().try_into() else {
                    return Err(CryptoError::DecryptionFailed);
                };
                let ml_ss_raw = ml_kem.decapsulate(&ct_arr);
                let mut ml_ss = Zeroizing::new([0_u8; 32]);
                ml_ss.copy_from_slice(ml_ss_raw.as_slice());
                (x_ss, rec, ml_ss)
            }
            HybridDecapsulationKeyInner::X25519MlKem1024 { x25519, ml_kem } => {
                let x_ss = Zeroizing::new(x25519.diffie_hellman(&eph_pk).to_bytes());
                let rec = X25519PublicKey::from(x25519).to_bytes();
                let Ok(ct_arr) = envelope.ml_kem_ct.as_slice().try_into() else {
                    return Err(CryptoError::DecryptionFailed);
                };
                let ml_ss_raw = ml_kem.decapsulate(&ct_arr);
                let mut ml_ss = Zeroizing::new([0_u8; 32]);
                ml_ss.copy_from_slice(ml_ss_raw.as_slice());
                (x_ss, rec, ml_ss)
            }
        };

        let sym_key = combine_hybrid_secret(
            suite,
            domain,
            &x25519_ss,
            &ml_kem_ss,
            &envelope.x25519_eph_pk,
            &rec_pk,
            &envelope.ml_kem_ct,
        )?;
        let framed_aad = frame_domain_message(suite, domain, aad);
        decrypt_aead(&sym_key, &envelope.nonce, framed_aad, &envelope.ciphertext)
    }
}

/// Public encapsulation key for a hybrid `X25519 + ML-KEM` envelope suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridEncapsulationKey {
    suite: SuiteId,
    x25519_pk: [u8; X25519_PK_LEN],
    ml_kem_ek: Vec<u8>,
}

impl HybridEncapsulationKey {
    /// Returns the cryptographic suite identifier of this encapsulation key.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        self.suite
    }

    /// Serializes the encapsulation key as `[suite_id: 1B] || [x25519_pk: 32B] || [ml_kem_ek]`.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + X25519_PK_LEN + self.ml_kem_ek.len());
        out.push(self.suite.as_byte());
        out.extend_from_slice(&self.x25519_pk);
        out.extend_from_slice(&self.ml_kem_ek);
        out
    }

    /// Parses a serialized hybrid encapsulation key from wire bytes.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidKeyLength`], [`CryptoError::UnknownSuiteId`],
    /// [`CryptoError::UnsupportedSuite`], or [`CryptoError::KeyParsingFailed`] on malformed input.
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let data = bytes.as_ref();
        let Some(&suite_byte) = data.first() else {
            return Err(CryptoError::InvalidKeyLength {
                expected: 1,
                actual: 0,
            });
        };
        let suite = SuiteId::from_byte(suite_byte)?;
        let expected_ek_len = match suite {
            SuiteId::X25519MlKem768Aes256Gcm => ML_KEM_768_EK_LEN,
            SuiteId::X25519MlKem1024Aes256Gcm => ML_KEM_1024_EK_LEN,
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        let expected_total = 1 + X25519_PK_LEN + expected_ek_len;
        if data.len() != expected_total {
            return Err(CryptoError::InvalidKeyLength {
                expected: expected_total,
                actual: data.len(),
            });
        }

        let mut x25519_pk = [0_u8; X25519_PK_LEN];
        x25519_pk.copy_from_slice(&data[1..=X25519_PK_LEN]);
        let ml_kem_ek = data[1 + X25519_PK_LEN..].to_vec();

        // Validate ML-KEM encapsulation key structure per FIPS 203.
        match suite {
            SuiteId::X25519MlKem768Aes256Gcm => {
                let arr = ml_kem_ek
                    .as_slice()
                    .try_into()
                    .map_err(|_| CryptoError::KeyParsingFailed)?;
                let _ =
                    EncapsulationKey768::new(&arr).map_err(|_| CryptoError::KeyParsingFailed)?;
            }
            SuiteId::X25519MlKem1024Aes256Gcm => {
                let arr = ml_kem_ek
                    .as_slice()
                    .try_into()
                    .map_err(|_| CryptoError::KeyParsingFailed)?;
                let _ =
                    EncapsulationKey1024::new(&arr).map_err(|_| CryptoError::KeyParsingFailed)?;
            }
            other => return Err(CryptoError::UnsupportedSuite(other)),
        }

        Ok(Self {
            suite,
            x25519_pk,
            ml_kem_ek,
        })
    }

    /// Seals `plaintext` into a hybrid post-quantum [`HybridEnvelope`] under `domain` and `aad`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::RngFailure`], [`CryptoError::KeyParsingFailed`], or
    /// [`CryptoError::DecryptionFailed`] if sealing fails.
    pub fn seal(
        &self,
        domain: Domain,
        aad: impl AsRef<[u8]>,
        plaintext: impl AsRef<[u8]>,
    ) -> Result<HybridEnvelope, CryptoError> {
        let mut eph_seed = Zeroizing::new([0_u8; 32]);
        let mut ml_rand = Zeroizing::new([0_u8; 32]);
        let mut nonce = [0_u8; AES_GCM_NONCE_LEN];
        getrandom::fill(&mut *eph_seed).map_err(|_| CryptoError::RngFailure)?;
        getrandom::fill(&mut *ml_rand).map_err(|_| CryptoError::RngFailure)?;
        getrandom::fill(&mut nonce).map_err(|_| CryptoError::RngFailure)?;

        let eph_secret = X25519StaticSecret::from(*eph_seed);
        let x25519_eph_pk = X25519PublicKey::from(&eph_secret).to_bytes();
        let recipient_pk = X25519PublicKey::from(self.x25519_pk);
        let x25519_ss = Zeroizing::new(eph_secret.diffie_hellman(&recipient_pk).to_bytes());

        let (ml_kem_ct, ml_kem_ss) = match self.suite {
            SuiteId::X25519MlKem768Aes256Gcm => {
                let arr = self
                    .ml_kem_ek
                    .as_slice()
                    .try_into()
                    .map_err(|_| CryptoError::KeyParsingFailed)?;
                let ek =
                    EncapsulationKey768::new(&arr).map_err(|_| CryptoError::KeyParsingFailed)?;
                let (ct, ss_raw) = ek.encapsulate_deterministic(&(*ml_rand).into());
                let mut ss = Zeroizing::new([0_u8; 32]);
                ss.copy_from_slice(ss_raw.as_slice());
                (ct.as_slice().to_vec(), ss)
            }
            SuiteId::X25519MlKem1024Aes256Gcm => {
                let arr = self
                    .ml_kem_ek
                    .as_slice()
                    .try_into()
                    .map_err(|_| CryptoError::KeyParsingFailed)?;
                let ek =
                    EncapsulationKey1024::new(&arr).map_err(|_| CryptoError::KeyParsingFailed)?;
                let (ct, ss_raw) = ek.encapsulate_deterministic(&(*ml_rand).into());
                let mut ss = Zeroizing::new([0_u8; 32]);
                ss.copy_from_slice(ss_raw.as_slice());
                (ct.as_slice().to_vec(), ss)
            }
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        let sym_key = combine_hybrid_secret(
            self.suite,
            domain,
            &x25519_ss,
            &ml_kem_ss,
            &x25519_eph_pk,
            &self.x25519_pk,
            &ml_kem_ct,
        )?;
        let framed_aad = frame_domain_message(self.suite, domain, aad);
        let ciphertext = encrypt_aead(&sym_key, &nonce, framed_aad, plaintext)?;

        Ok(HybridEnvelope {
            suite: self.suite,
            x25519_eph_pk,
            ml_kem_ct,
            nonce,
            ciphertext,
        })
    }
}

/// Self-describing hybrid encrypted envelope (`X25519 + ML-KEM + AES-256-GCM`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridEnvelope {
    suite: SuiteId,
    x25519_eph_pk: [u8; X25519_PK_LEN],
    ml_kem_ct: Vec<u8>,
    nonce: [u8; AES_GCM_NONCE_LEN],
    ciphertext: Vec<u8>,
}

impl HybridEnvelope {
    /// Returns the cryptographic suite identifier of this envelope.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        self.suite
    }

    /// Serializes the hybrid envelope into its canonical binary wire format.
    ///
    /// Format: `[suite: 1B] || [x25519_eph_pk: 32B] || [ml_kem_ct] || [nonce: 12B] || [aead_ct]`.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            1 + X25519_PK_LEN + self.ml_kem_ct.len() + AES_GCM_NONCE_LEN + self.ciphertext.len(),
        );
        out.push(self.suite.as_byte());
        out.extend_from_slice(&self.x25519_eph_pk);
        out.extend_from_slice(&self.ml_kem_ct);
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.ciphertext);
        out
    }

    /// Parses a serialized hybrid envelope from wire bytes.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidCiphertext`], [`CryptoError::UnknownSuiteId`],
    /// or [`CryptoError::UnsupportedSuite`] on malformed or truncated input.
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let data = bytes.as_ref();
        let Some(&suite_byte) = data.first() else {
            return Err(CryptoError::InvalidCiphertext);
        };
        let suite = SuiteId::from_byte(suite_byte)?;
        let kem_ct_len = match suite {
            SuiteId::X25519MlKem768Aes256Gcm => ML_KEM_768_CT_LEN,
            SuiteId::X25519MlKem1024Aes256Gcm => ML_KEM_1024_CT_LEN,
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        let header_len = 1 + X25519_PK_LEN + kem_ct_len + AES_GCM_NONCE_LEN;
        if data.len() < header_len + AES_GCM_TAG_LEN {
            return Err(CryptoError::InvalidCiphertext);
        }

        let mut x25519_eph_pk = [0_u8; X25519_PK_LEN];
        x25519_eph_pk.copy_from_slice(&data[1..=X25519_PK_LEN]);

        let ct_start = 1 + X25519_PK_LEN;
        let ct_end = ct_start + kem_ct_len;
        let ml_kem_ct = data[ct_start..ct_end].to_vec();

        let mut nonce = [0_u8; AES_GCM_NONCE_LEN];
        nonce.copy_from_slice(&data[ct_end..header_len]);

        let ciphertext = data[header_len..].to_vec();
        Ok(Self {
            suite,
            x25519_eph_pk,
            ml_kem_ct,
            nonce,
            ciphertext,
        })
    }
}
