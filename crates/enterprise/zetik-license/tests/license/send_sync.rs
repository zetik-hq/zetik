//! Every public type is `Send + Sync`, so hosts can share it across async tasks.

// Rust guideline compliant 2026-12-11

use zetik_license::{
    BindingCheck, ClockForwardJump, ClockGuard, ClockReading, ClockRollback, Edition,
    FingerprintBinding, FountainDecoder, FountainEncoder, FountainError, FountainPreset,
    FountainProgress, FountainSession, HardwareFingerprint, HostSignals,
    LicenseDelegationCertificate, LicenseError, LicenseEvent, LicensePayload, LicenseVerifier,
    NodeSeed, RebindRecord, StatusSignals, SystemLicenseClock, TrustAnchor, VerifiedLicense,
    ZlicEntitlementProvider,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<ClockGuard>();
    assert_send_sync::<ClockReading>();
    assert_send_sync::<ClockRollback>();
    assert_send_sync::<ClockForwardJump>();
    assert_send_sync::<SystemLicenseClock>();
    assert_send_sync::<LicenseDelegationCertificate>();
    assert_send_sync::<LicenseError>();
    assert_send_sync::<BindingCheck>();
    assert_send_sync::<FingerprintBinding>();
    assert_send_sync::<HardwareFingerprint>();
    assert_send_sync::<HostSignals>();
    assert_send_sync::<NodeSeed>();
    assert_send_sync::<RebindRecord>();
    assert_send_sync::<StatusSignals>();
    assert_send_sync::<LicenseEvent>();
    assert_send_sync::<ZlicEntitlementProvider>();
    assert_send_sync::<LicenseVerifier>();
    assert_send_sync::<TrustAnchor>();
    assert_send_sync::<VerifiedLicense>();
    assert_send_sync::<Edition>();
    assert_send_sync::<LicensePayload>();
    assert_send_sync::<FountainDecoder>();
    assert_send_sync::<FountainEncoder>();
    assert_send_sync::<FountainError>();
    assert_send_sync::<FountainPreset>();
    assert_send_sync::<FountainProgress>();
    assert_send_sync::<FountainSession>();
}
