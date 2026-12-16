//! Hybrid post-quantum cryptography, audit chain, and short anti-counterfeit tags for Zetik.
//!
//! All cryptographic operations across the Zetik workspace are isolated in this crate
//! so business crates never invoke raw primitives directly.

// Rust guideline compliant 2026-10-09

mod aes_cbc;
mod assist_channel;
mod audit;
pub mod cbor;
mod content_hash;
mod envelope;
mod error;
mod hmac;
mod jws;
mod p_sha256;
mod password;
mod rsa;
mod secret;
mod sha1;
mod sha256;
mod signature;
mod suite;
mod tag;
mod totp;
mod x509;

#[doc(inline)]
pub use aes_cbc::{AES_BLOCK_LEN, AES256_KEY_LEN, aes256_cbc_decrypt, aes256_cbc_encrypt};
#[doc(inline)]
pub use assist_channel::{
    AssistCipherState, AssistEdgeHandshake, AssistRole, AssistSessionKeys, AssistSupportHandshake,
    Ed25519TlsKey, EdgeHello, Pkcs8DerKey, SupportAuth, constant_time_eq_bytes,
};
#[doc(inline)]
pub use audit::{
    AUDIT_HASH_LEN, AuditChainEntry, AuditHash, compute_audit_entry_hash, verify_audit_chain,
};
#[doc(inline)]
pub use content_hash::{CONTENT_HASH_LEN, ContentHash, ContentHasher, compute_content_hash};
#[doc(inline)]
pub use envelope::{
    HybridDecapsulationKey, HybridEncapsulationKey, HybridEnvelope, SymmetricKey, decrypt_aead,
    encrypt_aead,
};
#[doc(inline)]
pub use error::CryptoError;
#[doc(inline)]
pub use hmac::{
    HMAC_SHA1_LEN, HMAC_SHA256_LEN, compute_hmac_sha1, compute_hmac_sha256, verify_hmac_sha1,
    verify_hmac_sha256,
};
#[doc(inline)]
pub use jws::{JwkPublicKey, JwsAlgorithm, verify_jws_signature};
#[doc(inline)]
pub use p_sha256::{MAX_P_SHA256_OUTPUT_BYTES, derive_p_sha256};
#[doc(inline)]
pub use password::{hash_password, verify_password};
#[doc(inline)]
pub use rsa::{
    MAX_RSA_MODULUS_BYTES, MIN_RSA_MODULUS_BYTES, RsaPrivateKey, RsaPublicKey, random_bytes,
};
#[doc(inline)]
pub use secret::{SecretBytes, SecretString};
#[doc(inline)]
pub use sha1::{SHA1_LEN, compute_sha1};
#[doc(inline)]
pub use sha256::{SHA256_LEN, Sha256Hasher, compute_sha256};
#[doc(inline)]
pub use signature::{CompositeSignature, CompositeSigningKey, CompositeVerifyingKey};
#[doc(inline)]
pub use suite::{Domain, SuiteId, frame_domain_message};
#[doc(inline)]
pub use tag::{ShortAuthTag, ShortAuthTagKey, TagBitLength};
#[doc(inline)]
pub use totp::{
    TOTP_DIGITS, TOTP_PERIOD_SECS, TOTP_SECRET_LEN, TOTP_SKEW_STEPS, TotpSecret, base32_decode,
    base32_encode, compute_hotp_code, compute_totp_code, verify_totp_code,
};
#[doc(inline)]
pub use x509::{
    MAX_X509_CERT_DER_BYTES, SHA384_LEN, compute_sha384, extract_public_key_from_x509_der,
};
