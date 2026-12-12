//! Deterministic keys, payloads, and a manual clock shared by the license tests.

// Rust guideline compliant 2026-12-11

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, Ordering};

use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_license::{
    Edition, FingerprintBinding, HardwareFingerprint, HostSignals, LicenseClock, LicensePayload,
    NodeSeed,
};

/// One day in milliseconds.
pub const DAY_MS: i64 = 86_400_000;
/// `issued_at_utc` of the default payload (2023-11-14T22:13:20Z).
pub const ISSUED_AT: i64 = 1_700_000_000_000;
/// `expires_at_utc` of the default payload: one year after issue.
pub const EXPIRES_AT: i64 = ISSUED_AT + 365 * DAY_MS;
/// Key id of the primary issuing key.
pub const ISSUER_KEY_ID: &str = "la-2026-01";

fn key(suite: SuiteId, seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("deterministic key from seed")
}

/// Primary operational License Authority key (`Ed25519 + ML-DSA-87`).
pub fn license_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519MlDsa87, 0x11))
}

/// A second, unrelated `Ed25519 + ML-DSA-87` key.
pub fn other_license_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519MlDsa87, 0x22))
}

/// The offline Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`).
pub fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519SlhDsaSha2_256s, 0x33))
}

/// A Cold Root that the verifier does not pin.
pub fn rogue_cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519SlhDsaSha2_256s, 0x44))
}

/// Host signals of the licensed test node.
pub fn host_signals() -> HostSignals {
    HostSignals::new(
        Some("0123456789abcdef0123456789abcdef"),
        Some("4c4c4544-0042-3510-8051-b4c04f4e3132"),
    )
}

/// Node seed of the licensed test node.
pub fn node_seed() -> NodeSeed {
    NodeSeed::from_bytes([0x5A; 32])
}

/// Fingerprint binding of the licensed test node.
pub fn binding() -> FingerprintBinding {
    FingerprintBinding::bind(&node_seed(), &host_signals())
}

/// Hardware Fingerprint of the licensed test node.
pub fn fingerprint() -> HardwareFingerprint {
    binding().fingerprint().clone()
}

/// A valid Enterprise payload issued by [`ISSUER_KEY_ID`] for the test node.
pub fn payload(edition: Edition) -> LicensePayload {
    LicensePayload {
        license_id: "lic-0001".to_owned(),
        issuer_key_id: ISSUER_KEY_ID.to_owned(),
        tenant_id: "tenant-acme".to_owned(),
        edition,
        max_sites: 12,
        hardware_fingerprint: fingerprint(),
        issued_at_unix_ms: ISSUED_AT,
        expires_at_unix_ms: EXPIRES_AT,
        grace_days: 30,
        partner_id: Some("partner-eu-01".to_owned()),
        modules: vec!["airgap-diagnostics".to_owned()],
    }
}

/// Signed `.zlic` bytes for the default Enterprise payload.
pub fn signed_enterprise_zlic() -> Vec<u8> {
    payload(Edition::Enterprise)
        .sign(license_key())
        .expect("sign default payload")
}

/// Flips one bit at `index`.
pub fn flip_bit(bytes: &[u8], index: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[index] ^= 0x01;
    out
}

/// Test clock moved by hand.
///
/// [`ManualClock::set`] models real time passing: a forward move also advances the
/// monotonic reading. [`ManualClock::spike`] moves only the wall clock.
#[derive(Debug)]
pub struct ManualClock {
    wall: AtomicI64,
    monotonic: AtomicI64,
}

impl ManualClock {
    /// Creates a clock reading `now_unix_ms`.
    pub fn new(now_unix_ms: i64) -> Self {
        Self {
            wall: AtomicI64::new(now_unix_ms),
            monotonic: AtomicI64::new(0),
        }
    }

    /// Sets the reading; a forward move counts as elapsed monotonic time.
    pub fn set(&self, now_unix_ms: i64) {
        let previous = self.wall.swap(now_unix_ms, Ordering::SeqCst);
        if now_unix_ms > previous {
            self.monotonic
                .fetch_add(now_unix_ms - previous, Ordering::SeqCst);
        }
    }

    /// Jumps the wall clock without any monotonic time passing.
    pub fn spike(&self, now_unix_ms: i64) {
        self.wall.store(now_unix_ms, Ordering::SeqCst);
    }
}

impl LicenseClock for ManualClock {
    fn now_unix_ms(&self) -> i64 {
        self.wall.load(Ordering::SeqCst)
    }

    fn monotonic_ms(&self) -> i64 {
        self.monotonic.load(Ordering::SeqCst)
    }
}
