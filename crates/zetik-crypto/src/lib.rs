//! Hybrid post-quantum cryptography, audit chain, and short anti-counterfeit tags for Zetik.
//!
//! All cryptographic operations across the Zetik workspace are isolated in this crate
//! so business crates never invoke raw primitives directly.

// Rust guideline compliant 2026-10-09

mod audit;
mod content_hash;
mod envelope;
mod error;
mod signature;
mod suite;
mod tag;

#[doc(inline)]
pub use audit::{
    AUDIT_HASH_LEN, AuditChainEntry, AuditHash, compute_audit_entry_hash, verify_audit_chain,
};
#[doc(inline)]
pub use content_hash::{CONTENT_HASH_LEN, ContentHash, compute_content_hash};
#[doc(inline)]
pub use envelope::{
    HybridDecapsulationKey, HybridEncapsulationKey, HybridEnvelope, SymmetricKey, decrypt_aead,
    encrypt_aead,
};
#[doc(inline)]
pub use error::CryptoError;
#[doc(inline)]
pub use signature::{CompositeSignature, CompositeSigningKey, CompositeVerifyingKey};
#[doc(inline)]
pub use suite::{Domain, SuiteId, frame_domain_message};
#[doc(inline)]
pub use tag::{ShortAuthTag, ShortAuthTagKey, TagBitLength};
