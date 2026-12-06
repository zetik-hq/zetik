//! Composite classical + post-quantum digital signatures.
//!
//! Supports `Ed25519 + ML-DSA-65` (ANSSI / FIPS 204), `Ed25519 + ML-DSA-87` (CNSA 2.0 / FIPS 204),
//! and `Ed25519 + SLH-DSA-SHA2-256s` (cold root / FIPS 205). Verification requires both classical
//! and post-quantum signatures to be valid under the same domain separation context.

// Rust guideline compliant 2026-10-09

use core::fmt::{Debug, Formatter};

use ed25519_dalek::{
    Signature as Ed25519Signature, Signer as _, SigningKey as Ed25519SigningKey,
    VerifyingKey as Ed25519VerifyingKey,
};
use ml_dsa::{
    Keypair as _, MlDsa65, MlDsa87, SigningKey as MlDsaSigningKey,
    VerifyingKey as MlDsaVerifyingKey,
};
use sha2::{Digest as _, Sha512};
use slh_dsa::{
    Sha2_256s, Signature as SlhDsaSignature, SigningKey as SlhDsaSigningKey,
    VerifyingKey as SlhDsaVerifyingKey,
};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::suite::{Domain, SuiteId, frame_domain_message};

/// Length of an encoded Ed25519 public key in bytes.
const ED25519_PK_LEN: usize = 32;
/// Length of an encoded Ed25519 signature in bytes.
const ED25519_SIG_LEN: usize = 64;
/// Encoded ML-DSA-65 verifying key length per FIPS 204.
const ML_DSA_65_PK_LEN: usize = 1952;
/// Encoded ML-DSA-65 signature length per FIPS 204.
const ML_DSA_65_SIG_LEN: usize = 3309;
/// Encoded ML-DSA-87 verifying key length per FIPS 204.
const ML_DSA_87_PK_LEN: usize = 2592;
/// Encoded ML-DSA-87 signature length per FIPS 204.
const ML_DSA_87_SIG_LEN: usize = 4627;
/// Encoded SLH-DSA-SHA2-256s verifying key length per FIPS 205.
const SLH_DSA_SHA2_256S_PK_LEN: usize = 64;
/// Encoded SLH-DSA-SHA2-256s signature length per FIPS 205.
const SLH_DSA_SHA2_256S_SIG_LEN: usize = 29_792;

/// Domain prefix for deterministic sub-key derivation from a 64-byte master seed.
const KEYGEN_KDF_PREFIX: &[u8] = b"ZTK-SIG-KEYGEN-v1";

fn derive_subseed_32(suite: SuiteId, label: &[u8], master_seed: &[u8; 64]) -> Zeroizing<[u8; 32]> {
    let mut hasher = Sha512::new();
    hasher.update(KEYGEN_KDF_PREFIX);
    hasher.update([suite.as_byte()]);
    hasher.update(label);
    hasher.update(master_seed);
    let digest = Zeroizing::new(hasher.finalize());
    let mut out = Zeroizing::new([0_u8; 32]);
    out.copy_from_slice(&digest[..32]);
    out
}

enum CompositeSigningKeyInner {
    Ed25519MlDsa65 {
        ed: Ed25519SigningKey,
        pq: Box<MlDsaSigningKey<MlDsa65>>,
    },
    Ed25519MlDsa87 {
        ed: Ed25519SigningKey,
        pq: Box<MlDsaSigningKey<MlDsa87>>,
    },
    Ed25519SlhDsaSha2_256s {
        ed: Ed25519SigningKey,
        pq: Box<SlhDsaSigningKey<Sha2_256s>>,
    },
}

/// Private signing key for a composite classical + post-quantum signature suite.
///
/// Secret key material is zeroized on drop and redacted in [`Debug`] output.
pub struct CompositeSigningKey {
    inner: CompositeSigningKeyInner,
}

impl Debug for CompositeSigningKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        write!(f, "CompositeSigningKey({}, [REDACTED])", self.suite())
    }
}

impl CompositeSigningKey {
    /// Generates a fresh composite signing keypair using the system CSPRNG.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnsupportedSuite`] if `suite` is not a supported signature suite,
    /// or [`CryptoError::RngFailure`] if the platform random source fails.
    pub fn generate(suite: SuiteId) -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0_u8; 64]);
        getrandom::fill(&mut *seed).map_err(|_| CryptoError::RngFailure)?;
        Self::from_seed(suite, &seed)
    }

    /// Deterministically derives a composite signing keypair from a 64-byte master seed.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnsupportedSuite`] if `suite` is not a supported signature suite.
    pub fn from_seed(suite: SuiteId, seed: &[u8; 64]) -> Result<Self, CryptoError> {
        match suite {
            SuiteId::Ed25519MlDsa65 => {
                let ed_seed = derive_subseed_32(suite, b"ed25519", seed);
                let pq_seed = derive_subseed_32(suite, b"ml-dsa-65", seed);
                let ed = Ed25519SigningKey::from_bytes(&ed_seed);
                let pq = Box::new(MlDsaSigningKey::<MlDsa65>::from_seed(&(*pq_seed).into()));
                Ok(Self {
                    inner: CompositeSigningKeyInner::Ed25519MlDsa65 { ed, pq },
                })
            }
            SuiteId::Ed25519MlDsa87 => {
                let ed_seed = derive_subseed_32(suite, b"ed25519", seed);
                let pq_seed = derive_subseed_32(suite, b"ml-dsa-87", seed);
                let ed = Ed25519SigningKey::from_bytes(&ed_seed);
                let pq = Box::new(MlDsaSigningKey::<MlDsa87>::from_seed(&(*pq_seed).into()));
                Ok(Self {
                    inner: CompositeSigningKeyInner::Ed25519MlDsa87 { ed, pq },
                })
            }
            SuiteId::Ed25519SlhDsaSha2_256s => {
                let ed_seed = derive_subseed_32(suite, b"ed25519", seed);
                let sk_seed = derive_subseed_32(suite, b"slh-dsa-sk-seed", seed);
                let sk_prf = derive_subseed_32(suite, b"slh-dsa-sk-prf", seed);
                let pk_seed = derive_subseed_32(suite, b"slh-dsa-pk-seed", seed);
                let ed = Ed25519SigningKey::from_bytes(&ed_seed);
                let pq = Box::new(SlhDsaSigningKey::<Sha2_256s>::slh_keygen_internal(
                    &*sk_seed, &*sk_prf, &*pk_seed,
                ));
                Ok(Self {
                    inner: CompositeSigningKeyInner::Ed25519SlhDsaSha2_256s { ed, pq },
                })
            }
            other => Err(CryptoError::UnsupportedSuite(other)),
        }
    }

    /// Returns the cryptographic suite identifier of this signing key.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        match &self.inner {
            CompositeSigningKeyInner::Ed25519MlDsa65 { .. } => SuiteId::Ed25519MlDsa65,
            CompositeSigningKeyInner::Ed25519MlDsa87 { .. } => SuiteId::Ed25519MlDsa87,
            CompositeSigningKeyInner::Ed25519SlhDsaSha2_256s { .. } => {
                SuiteId::Ed25519SlhDsaSha2_256s
            }
        }
    }

    /// Derives the corresponding public [`CompositeVerifyingKey`].
    #[must_use]
    pub fn verifying_key(&self) -> CompositeVerifyingKey {
        match &self.inner {
            CompositeSigningKeyInner::Ed25519MlDsa65 { ed, pq } => CompositeVerifyingKey {
                suite: SuiteId::Ed25519MlDsa65,
                ed_bytes: ed.verifying_key().to_bytes(),
                pq_bytes: pq.verifying_key().encode().as_slice().to_vec(),
            },
            CompositeSigningKeyInner::Ed25519MlDsa87 { ed, pq } => CompositeVerifyingKey {
                suite: SuiteId::Ed25519MlDsa87,
                ed_bytes: ed.verifying_key().to_bytes(),
                pq_bytes: pq.verifying_key().encode().as_slice().to_vec(),
            },
            CompositeSigningKeyInner::Ed25519SlhDsaSha2_256s { ed, pq } => CompositeVerifyingKey {
                suite: SuiteId::Ed25519SlhDsaSha2_256s,
                ed_bytes: ed.verifying_key().to_bytes(),
                pq_bytes: pq.verifying_key().to_vec(),
            },
        }
    }

    /// Signs `message` under strict `domain` separation using both classical and post-quantum keys.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::VerificationFailed`] if the underlying post-quantum signing primitive
    /// rejects the context.
    pub fn sign(
        &self,
        domain: Domain,
        message: impl AsRef<[u8]>,
    ) -> Result<CompositeSignature, CryptoError> {
        let suite = self.suite();
        let framed = frame_domain_message(suite, domain, message);
        let ctx = domain.as_bytes();

        match &self.inner {
            CompositeSigningKeyInner::Ed25519MlDsa65 { ed, pq } => {
                let ed_sig = ed.sign(&framed);
                let pq_sig = pq
                    .expanded_key()
                    .sign_deterministic(&framed, ctx)
                    .map_err(|_| CryptoError::VerificationFailed)?;
                Ok(CompositeSignature {
                    suite,
                    ed_bytes: ed_sig.to_bytes(),
                    pq_bytes: pq_sig.encode().as_slice().to_vec(),
                })
            }
            CompositeSigningKeyInner::Ed25519MlDsa87 { ed, pq } => {
                let ed_sig = ed.sign(&framed);
                let pq_sig = pq
                    .expanded_key()
                    .sign_deterministic(&framed, ctx)
                    .map_err(|_| CryptoError::VerificationFailed)?;
                Ok(CompositeSignature {
                    suite,
                    ed_bytes: ed_sig.to_bytes(),
                    pq_bytes: pq_sig.encode().as_slice().to_vec(),
                })
            }
            CompositeSigningKeyInner::Ed25519SlhDsaSha2_256s { ed, pq } => {
                let ed_sig = ed.sign(&framed);
                let pq_sig = pq
                    .try_sign_with_context(&framed, ctx, None)
                    .map_err(|_| CryptoError::VerificationFailed)?;
                Ok(CompositeSignature {
                    suite,
                    ed_bytes: ed_sig.to_bytes(),
                    pq_bytes: pq_sig.to_vec(),
                })
            }
        }
    }
}

/// Public verifying key for a composite classical + post-quantum signature suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeVerifyingKey {
    suite: SuiteId,
    ed_bytes: [u8; ED25519_PK_LEN],
    pq_bytes: Vec<u8>,
}

impl CompositeVerifyingKey {
    /// Returns the cryptographic suite identifier of this verifying key.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        self.suite
    }

    /// Serializes the verifying key as `[suite_id: 1B] || [ed25519_pk: 32B] || [pq_pk]`.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + ED25519_PK_LEN + self.pq_bytes.len());
        out.push(self.suite.as_byte());
        out.extend_from_slice(&self.ed_bytes);
        out.extend_from_slice(&self.pq_bytes);
        out
    }

    /// Parses a serialized verifying key from wire bytes.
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
        let expected_pq_len = match suite {
            SuiteId::Ed25519MlDsa65 => ML_DSA_65_PK_LEN,
            SuiteId::Ed25519MlDsa87 => ML_DSA_87_PK_LEN,
            SuiteId::Ed25519SlhDsaSha2_256s => SLH_DSA_SHA2_256S_PK_LEN,
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        let expected_total = 1 + ED25519_PK_LEN + expected_pq_len;
        if data.len() != expected_total {
            return Err(CryptoError::InvalidKeyLength {
                expected: expected_total,
                actual: data.len(),
            });
        }

        let mut ed_bytes = [0_u8; ED25519_PK_LEN];
        ed_bytes.copy_from_slice(&data[1..=ED25519_PK_LEN]);
        // Validate that the Ed25519 public key represents a valid curve point.
        let _ = Ed25519VerifyingKey::from_bytes(&ed_bytes)
            .map_err(|_| CryptoError::KeyParsingFailed)?;

        let pq_bytes = data[1 + ED25519_PK_LEN..].to_vec();
        Ok(Self {
            suite,
            ed_bytes,
            pq_bytes,
        })
    }

    /// Verifies a composite signature under `domain`, requiring both classical and post-quantum checks to pass.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::SuiteMismatch`] if `signature.suite()` differs from `self.suite()`,
    /// or [`CryptoError::VerificationFailed`] if either signature component is invalid.
    pub fn verify(
        &self,
        domain: Domain,
        message: impl AsRef<[u8]>,
        signature: &CompositeSignature,
    ) -> Result<(), CryptoError> {
        if signature.suite != self.suite {
            return Err(CryptoError::SuiteMismatch {
                expected: self.suite,
                actual: signature.suite,
            });
        }

        let framed = frame_domain_message(self.suite, domain, message);
        let ctx = domain.as_bytes();

        // 1. Classical Ed25519 strict verification (rejects malleable / small-order signatures)
        let ed_vk = Ed25519VerifyingKey::from_bytes(&self.ed_bytes)
            .map_err(|_| CryptoError::VerificationFailed)?;
        let ed_sig = Ed25519Signature::from_bytes(&signature.ed_bytes);
        let classical_valid = ed_vk.verify_strict(&framed, &ed_sig).is_ok();

        // 2. Post-quantum verification (always executed; both halves must succeed)
        let pq_valid = match self.suite {
            SuiteId::Ed25519MlDsa65 => {
                let Ok(vk_arr) = self.pq_bytes.as_slice().try_into() else {
                    return Err(CryptoError::VerificationFailed);
                };
                let Ok(sig_arr) = signature.pq_bytes.as_slice().try_into() else {
                    return Err(CryptoError::VerificationFailed);
                };
                let pq_vk = MlDsaVerifyingKey::<MlDsa65>::decode(&vk_arr);
                let Some(pq_sig) = ml_dsa::Signature::<MlDsa65>::decode(&sig_arr) else {
                    return Err(CryptoError::VerificationFailed);
                };
                pq_vk.verify_with_context(&framed, ctx, &pq_sig)
            }
            SuiteId::Ed25519MlDsa87 => {
                let Ok(vk_arr) = self.pq_bytes.as_slice().try_into() else {
                    return Err(CryptoError::VerificationFailed);
                };
                let Ok(sig_arr) = signature.pq_bytes.as_slice().try_into() else {
                    return Err(CryptoError::VerificationFailed);
                };
                let pq_vk = MlDsaVerifyingKey::<MlDsa87>::decode(&vk_arr);
                let Some(pq_sig) = ml_dsa::Signature::<MlDsa87>::decode(&sig_arr) else {
                    return Err(CryptoError::VerificationFailed);
                };
                pq_vk.verify_with_context(&framed, ctx, &pq_sig)
            }
            SuiteId::Ed25519SlhDsaSha2_256s => {
                let Ok(pq_vk) = SlhDsaVerifyingKey::<Sha2_256s>::try_from(self.pq_bytes.as_slice())
                else {
                    return Err(CryptoError::VerificationFailed);
                };
                let Ok(pq_sig) =
                    SlhDsaSignature::<Sha2_256s>::try_from(signature.pq_bytes.as_slice())
                else {
                    return Err(CryptoError::VerificationFailed);
                };
                pq_vk.try_verify_with_context(&framed, ctx, &pq_sig).is_ok()
            }
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        if classical_valid && pq_valid {
            Ok(())
        } else {
            Err(CryptoError::VerificationFailed)
        }
    }
}

/// Serialized composite signature combining classical Ed25519 and post-quantum signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeSignature {
    suite: SuiteId,
    ed_bytes: [u8; ED25519_SIG_LEN],
    pq_bytes: Vec<u8>,
}

impl CompositeSignature {
    /// Returns the cryptographic suite identifier of this signature.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        self.suite
    }

    /// Serializes the signature as `[suite_id: 1B] || [ed25519_sig: 64B] || [pq_sig]`.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + ED25519_SIG_LEN + self.pq_bytes.len());
        out.push(self.suite.as_byte());
        out.extend_from_slice(&self.ed_bytes);
        out.extend_from_slice(&self.pq_bytes);
        out
    }

    /// Parses a composite signature from wire bytes.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidSignatureLength`], [`CryptoError::UnknownSuiteId`],
    /// or [`CryptoError::UnsupportedSuite`] on malformed input.
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let data = bytes.as_ref();
        let Some(&suite_byte) = data.first() else {
            return Err(CryptoError::InvalidSignatureLength {
                expected: 1,
                actual: 0,
            });
        };
        let suite = SuiteId::from_byte(suite_byte)?;
        let expected_pq_len = match suite {
            SuiteId::Ed25519MlDsa65 => ML_DSA_65_SIG_LEN,
            SuiteId::Ed25519MlDsa87 => ML_DSA_87_SIG_LEN,
            SuiteId::Ed25519SlhDsaSha2_256s => SLH_DSA_SHA2_256S_SIG_LEN,
            other => return Err(CryptoError::UnsupportedSuite(other)),
        };

        let expected_total = 1 + ED25519_SIG_LEN + expected_pq_len;
        if data.len() != expected_total {
            return Err(CryptoError::InvalidSignatureLength {
                expected: expected_total,
                actual: data.len(),
            });
        }

        let mut ed_bytes = [0_u8; ED25519_SIG_LEN];
        ed_bytes.copy_from_slice(&data[1..=ED25519_SIG_LEN]);
        let pq_bytes = data[1 + ED25519_SIG_LEN..].to_vec();

        Ok(Self {
            suite,
            ed_bytes,
            pq_bytes,
        })
    }
}
