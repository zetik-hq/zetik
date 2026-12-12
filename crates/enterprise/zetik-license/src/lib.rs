//! Offline PQC licensing for Zetik Pro and Enterprise.
//!
//! - [`zlic`](LicensePayload): the signed `.zlic` artifact (`Ed25519 + ML-DSA-87`).
//! - [`LicenseDelegationCertificate`]: Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`)
//!   authorization of an operational issuing key.
//! - [`LicenseVerifier`]: the two-tier trust chain.
//! - [`evaluate_status`]: the Valid / Grace / Expired state machine.
//! - [`ClockGuard`]: rollback detection and forward-spike bounding for a high-water mark.
//! - [`HardwareFingerprint`] and [`FingerprintBinding`]: node identity and re-bind.
//! - [`ZlicEntitlementProvider`]: the runtime `EntitlementProvider` and `LicensePort`.
//! - [`FountainEncoder`] and [`FountainDecoder`]: optical `.zlic` transfer over Base45 QR
//!   Fountain Code Frames, with [`qr_svg`] for offline rendering.

// Rust guideline compliant 2026-12-11

mod clock;
mod delegation;
mod error;
mod fingerprint;
mod fountain;
mod grace;
mod provider;
mod trust;
mod wire;
mod zlic;

#[doc(inline)]
pub use clock::{
    ClockForwardJump, ClockGuard, ClockReading, ClockRollback, DEFAULT_CLOCK_DRIFT_TOLERANCE_MS,
    LicenseClock, SystemLicenseClock,
};
#[doc(inline)]
pub use delegation::{
    DELEGATION_MAGIC, LicenseDelegationCertificate, MAX_DELEGATION_CERT_BYTES, MAX_REVOKED_KEY_IDS,
};
#[doc(inline)]
pub use error::LicenseError;
#[doc(inline)]
pub use fingerprint::{
    BindingCheck, DMI_PRODUCT_UUID_PATH, FingerprintBinding, HardwareFingerprint, HostSignals,
    MACHINE_ID_PATH, MAX_BINDING_BYTES, MAX_HOST_SIGNAL_BYTES, NODE_SEED_LEN, NodeSeed,
    RebindRecord,
};
#[doc(inline)]
pub use fountain::{
    DEFAULT_FOUNTAIN_K, FOUNTAIN_FRAME_PREFIX, FountainDecoder, FountainEncoder, FountainError,
    FountainPreset, FountainProgress, FountainSession, HIGH_LEGIBILITY_FOUNTAIN_K,
    MAX_FOUNTAIN_FRAME_CHARS, MAX_FOUNTAIN_PAYLOAD_BYTES, MAX_FOUNTAIN_SLICES,
    MAX_PENDING_REPAIR_FRAMES, base45_decode, base45_encode, hardware_fingerprint_qr_svg, qr_svg,
};
#[doc(inline)]
pub use grace::{StatusSignals, evaluate_status};
#[doc(inline)]
pub use provider::{LicenseEvent, MAX_PENDING_LICENSE_EVENTS, ZlicEntitlementProvider};
#[doc(inline)]
pub use trust::{LicenseVerifier, MAX_TRUSTED_DELEGATIONS, TrustAnchor, VerifiedLicense};
#[doc(inline)]
pub use zlic::{
    DEFAULT_GRACE_DAYS, Edition, LicensePayload, MAX_GRACE_DAYS, MAX_LICENSE_MODULES,
    MAX_ZLIC_BYTES, ZLIC_MAGIC,
};
