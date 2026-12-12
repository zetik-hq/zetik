//! Hardware Fingerprint format, persistence, host signals, and re-bind tests.

// Rust guideline compliant 2026-12-11

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use zetik_license::{
    BindingCheck, FingerprintBinding, HardwareFingerprint, HostSignals, LicenseError,
    MAX_BINDING_BYTES, MAX_HOST_SIGNAL_BYTES, NodeSeed,
};

use crate::support::{binding, host_signals, node_seed};

fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("zetik-license-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn assert_node_format(text: &str) {
    let bytes = text.as_bytes();
    assert_eq!(bytes.len(), 19, "{text}");
    assert!(text.starts_with("NODE-"), "{text}");
    assert_eq!(bytes[9], b'-');
    assert_eq!(bytes[14], b'-');
    for (i, b) in bytes.iter().enumerate().skip(5) {
        if i != 9 && i != 14 {
            assert!(
                b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(b),
                "non-Crockford symbol in {text}"
            );
        }
    }
}

#[test]
fn derived_fingerprint_has_node_format_and_is_deterministic() {
    let fp = HardwareFingerprint::derive(&node_seed(), &host_signals());
    assert_node_format(fp.as_str());
    assert_eq!(fp.to_string(), fp.as_str());
    assert_eq!(
        fp,
        HardwareFingerprint::derive(&node_seed(), &host_signals())
    );
}

#[test]
fn fingerprint_depends_on_seed_and_signals() {
    let base = HardwareFingerprint::derive(&node_seed(), &host_signals());
    let other_seed = HardwareFingerprint::derive(&NodeSeed::from_bytes([1; 32]), &host_signals());
    let other_host = HardwareFingerprint::derive(
        &node_seed(),
        &HostSignals::new(Some("ffffffffffffffffffffffffffffffff"), None),
    );
    assert_ne!(base, other_seed);
    assert_ne!(base, other_host);
}

#[test]
fn parse_normalizes_case_and_rejects_bad_shapes() {
    let parsed = HardwareFingerprint::parse("node-abcd-efgh-jkmn").expect("lowercase parses");
    assert_eq!(parsed.as_str(), "NODE-ABCD-EFGH-JKMN");
    for bad in [
        "",
        "NODE-ABCD-EFGH-JKM",
        "NODE-ABCD-EFGH-JKMNP",
        "HOST-ABCD-EFGH-JKMN",
        "NODE-ABCD_EFGH-JKMN",
        "NODE-ABCI-EFGH-JKMN",
        "NODE-ABCD-EFGH-JKMU",
    ] {
        assert_eq!(
            HardwareFingerprint::parse(bad),
            Err(LicenseError::InvalidFingerprint),
            "{bad}"
        );
    }
}

#[test]
fn node_seed_debug_is_redacted() {
    let seed = NodeSeed::from_bytes([0xAB; 32]);
    let debug = format!("{seed:?}");
    assert!(!debug.contains("171"), "{debug}");
    assert!(!debug.to_lowercase().contains("ab, "), "{debug}");
    assert!(debug.contains("redacted"));
}

#[test]
fn seed_persists_so_fingerprint_is_stable_across_restart() {
    let dir = temp_dir("seed");
    let path = dir.join("node.seed");
    let first = NodeSeed::load_or_create(&path).expect("create seed");
    assert_eq!(fs::metadata(&path).expect("seed file").len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).expect("seed file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let second = NodeSeed::load_or_create(&path).expect("reload seed");
    assert_eq!(first, second);
    assert_eq!(
        HardwareFingerprint::derive(&first, &host_signals()),
        HardwareFingerprint::derive(&second, &host_signals())
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn seed_file_of_wrong_length_is_refused() {
    let dir = temp_dir("seed-len");
    let path = dir.join("node.seed");
    fs::write(&path, [0_u8; 33]).expect("write oversized seed");
    assert!(matches!(
        NodeSeed::load_or_create(&path),
        Err(LicenseError::InvalidState(_))
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn seed_symlink_is_refused() {
    let dir = temp_dir("seed-link");
    let target = dir.join("real.seed");
    fs::write(&target, [7_u8; 32]).expect("write target");
    let link = dir.join("node.seed");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");
    assert!(matches!(
        NodeSeed::load_or_create(&link),
        Err(LicenseError::InvalidState(_))
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn host_signals_are_read_bounded_and_normalized() {
    let dir = temp_dir("signals");
    let machine_id = dir.join("machine-id");
    let product_uuid = dir.join("product_uuid");
    fs::write(&machine_id, "  0123ABCD\n").expect("write machine-id");
    fs::write(&product_uuid, "A".repeat(300)).expect("write product uuid");

    let signals = HostSignals::read_from(&machine_id, &product_uuid);
    assert_eq!(signals.machine_id.as_deref(), Some("0123abcd"));
    let uuid_len = signals.dmi_product_uuid.as_deref().map(str::len);
    assert_eq!(uuid_len, usize::try_from(MAX_HOST_SIGNAL_BYTES).ok());

    let missing = HostSignals::read_from(&dir.join("absent"), &dir.join("absent-too"));
    assert_eq!(missing, HostSignals::default());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn binding_detects_host_drift_and_rebind_keeps_fingerprint() {
    let mut bound = binding();
    let original = bound.fingerprint().clone();
    assert_eq!(bound.check(&host_signals()), BindingCheck::Match);

    let swapped = HostSignals::new(Some("feedfacefeedfacefeedfacefeedface"), None);
    assert_eq!(bound.check(&swapped), BindingCheck::HostDrift);

    let record = bound.rebind(&swapped, "admin-jdoe").expect("rebind");
    assert_eq!(record.fingerprint, original);
    assert_eq!(record.admin_id, "admin-jdoe");
    assert_eq!(record.previous_signals_digest, host_signals().digest());
    assert_eq!(record.new_signals_digest, swapped.digest());
    assert_eq!(bound.fingerprint(), &original);
    assert_eq!(bound.check(&swapped), BindingCheck::Match);
    assert_eq!(bound.check(&host_signals()), BindingCheck::HostDrift);
}

#[test]
fn rebind_requires_valid_admin_id() {
    let mut bound = binding();
    assert!(matches!(
        bound.rebind(&host_signals(), ""),
        Err(LicenseError::InvalidField {
            field: "admin_id",
            ..
        })
    ));
}

#[test]
fn binding_round_trips_and_caps_input() {
    let bound = binding();
    let bytes = bound.to_bytes();
    assert_eq!(FingerprintBinding::from_bytes(&bytes), Ok(bound));
    let oversized = vec![0_u8; MAX_BINDING_BYTES + 1];
    assert_eq!(
        FingerprintBinding::from_bytes(&oversized),
        Err(LicenseError::InputTooLarge {
            len: MAX_BINDING_BYTES + 1,
            max: MAX_BINDING_BYTES,
        })
    );
}
