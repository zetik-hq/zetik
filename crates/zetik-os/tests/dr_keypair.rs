//! `dr keygen` keeps only the public key on the appliance and verifies the offline export.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::fs;
use std::path::Path;

use tempfile::tempdir;
use zetik_crypto::{HybridDecapsulationKey, SuiteId};
use zetik_os::{
    DR_PUBLIC_KEY_REL_PATH, DrError, DrPublicKey, DrRecoveryKey, MAX_DR_PUBLIC_KEY_BYTES,
    MAX_DR_RECOVERY_KEY_EXPORT_BYTES, OsError, dr_keygen, load_dr_public_key,
    verify_recovery_key_export,
};

const SEED: [u8; 64] = [0x5A; 64];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn all_files(root: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(root).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            all_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[test]
fn keygen_persists_only_the_public_key_under_the_state_root() {
    let state = tempdir().expect("state");
    let offline = tempdir().expect("offline");
    let export_path = offline.path().join("recovery-key.txt");

    let outcome = dr_keygen(state.path(), &export_path).expect("keygen");

    let mut files = Vec::new();
    all_files(state.path(), &mut files);
    assert_eq!(files, vec![state.path().join(DR_PUBLIC_KEY_REL_PATH)]);

    let stored = fs::read(state.path().join(DR_PUBLIC_KEY_REL_PATH)).expect("ek");
    assert_eq!(stored, outcome.public_key.to_bytes());
    assert_eq!(
        stored.len(),
        1_601,
        "suite byte + X25519 key + ML-KEM-1024 key"
    );

    let export = fs::read_to_string(&export_path).expect("export");
    let recovered = DrRecoveryKey::from_export_text(&export).expect("parse export");
    assert_eq!(recovered.public_key(), &outcome.public_key);
    let seed_hex = export
        .lines()
        .find_map(|line| line.strip_prefix("seed: "))
        .expect("seed line")
        .to_owned();
    assert_eq!(seed_hex.len(), 128);
    for file in &files {
        let bytes = fs::read(file).expect("read");
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(&seed_hex), "seed leaked into {file:?}");
    }
}

#[cfg(unix)]
#[test]
fn the_offline_export_is_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let state = tempdir().expect("state");
    let offline = tempdir().expect("offline");
    let export_path = offline.path().join("recovery-key.txt");
    dr_keygen(state.path(), &export_path).expect("keygen");
    let mode = fs::metadata(&export_path)
        .expect("meta")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn keygen_refuses_an_export_path_inside_the_state_root() {
    let state = tempdir().expect("state");
    let inside = state.path().join("recovery-key.txt");
    let err = dr_keygen(state.path(), &inside).expect_err("must refuse");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");
    assert!(!inside.exists());
    assert!(!state.path().join(DR_PUBLIC_KEY_REL_PATH).exists());
}

#[test]
fn keygen_refuses_to_overwrite_an_existing_export() {
    let state = tempdir().expect("state");
    let offline = tempdir().expect("offline");
    let export_path = offline.path().join("recovery-key.txt");
    fs::write(&export_path, b"previous key").expect("seed file");
    let err = dr_keygen(state.path(), &export_path).expect_err("must refuse");
    assert!(matches!(err, DrError::Os(OsError::Io { .. })), "{err:?}");
    assert_eq!(fs::read(&export_path).expect("read"), b"previous key");
}

#[test]
fn export_verification_matches_the_installed_public_key() {
    let state = tempdir().expect("state");
    let offline = tempdir().expect("offline");
    let export_path = offline.path().join("recovery-key.txt");
    let outcome = dr_keygen(state.path(), &export_path).expect("keygen");

    let verified = verify_recovery_key_export(state.path(), &export_path).expect("verify");
    assert_eq!(verified, outcome.public_key);
    assert_eq!(
        load_dr_public_key(state.path()).expect("load"),
        outcome.public_key
    );

    let other = offline.path().join("other-key.txt");
    fs::write(
        &other,
        DrRecoveryKey::from_seed(&SEED)
            .expect("key")
            .export_text()
            .as_str(),
    )
    .expect("write other");
    let err = verify_recovery_key_export(state.path(), &other).expect_err("mismatch");
    assert!(matches!(err, DrError::RecoveryKey { .. }), "{err:?}");
}

#[test]
fn seeded_keys_are_deterministic_and_match_zetik_crypto() {
    let key = DrRecoveryKey::from_seed(&SEED).expect("key");
    let reference = HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem1024Aes256Gcm, &SEED)
        .expect("reference");
    assert_eq!(
        key.public_key().to_bytes(),
        reference.encapsulation_key().to_bytes()
    );
    let again = DrRecoveryKey::from_seed(&SEED).expect("key");
    assert_eq!(key.public_key(), again.public_key());
    assert_eq!(key.public_key().key_id().len(), "dr-".len() + 16);
    assert!(key.public_key().key_id().starts_with("dr-"));
}

#[test]
fn generated_keys_differ() {
    let a = DrRecoveryKey::generate().expect("a");
    let b = DrRecoveryKey::generate().expect("b");
    assert_ne!(a.public_key(), b.public_key());
}

#[test]
fn export_text_round_trips_and_rejects_typos() {
    let key = DrRecoveryKey::from_seed(&SEED).expect("key");
    let text = key.export_text();
    assert!(text.as_str().contains(&hex(&SEED)));
    let back = DrRecoveryKey::from_export_text(text.as_str()).expect("round trip");
    assert_eq!(back.public_key(), key.public_key());

    let seed_line = format!("seed: {}", hex(&SEED));
    let mut typo_seed = SEED;
    typo_seed[10] ^= 0x01;
    let typo = text
        .as_str()
        .replace(&seed_line, &format!("seed: {}", hex(&typo_seed)));
    assert!(matches!(
        DrRecoveryKey::from_export_text(&typo),
        Err(DrError::RecoveryKey { .. })
    ));

    let wrong_header = text.as_str().replacen("V1", "V9", 1);
    assert!(matches!(
        DrRecoveryKey::from_export_text(&wrong_header),
        Err(DrError::RecoveryKey { .. })
    ));

    let short = text
        .as_str()
        .replace(&seed_line, &seed_line[..seed_line.len() - 2]);
    assert!(matches!(
        DrRecoveryKey::from_export_text(&short),
        Err(DrError::RecoveryKey { .. })
    ));
}

#[test]
fn debug_output_never_shows_the_seed() {
    let key = DrRecoveryKey::from_seed(&SEED).expect("key");
    let debug = format!("{key:?} {:?}", key.export_text());
    assert!(!debug.contains(&hex(&SEED)), "{debug}");
    assert!(!debug.contains("5a5a5a5a"), "{debug}");
    assert!(debug.contains("REDACTED"), "{debug}");
}

#[test]
fn public_keys_of_another_suite_are_refused() {
    let other = HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem768Aes256Gcm, &SEED)
        .expect("768 key");
    let err = DrPublicKey::from_bytes(&other.encapsulation_key().to_bytes()).expect_err("suite");
    assert!(matches!(err, DrError::RecoveryKey { .. }), "{err:?}");
    let good = DrRecoveryKey::from_seed(&SEED)
        .expect("key")
        .public_key()
        .to_bytes();
    assert!(DrPublicKey::from_bytes(&good[..good.len() - 1]).is_err());
}

#[test]
fn oversized_key_files_are_refused() {
    let state = tempdir().expect("state");
    let ek = state.path().join(DR_PUBLIC_KEY_REL_PATH);
    fs::create_dir_all(ek.parent().expect("parent")).expect("mkdir");
    fs::write(
        &ek,
        vec![0_u8; usize::try_from(MAX_DR_PUBLIC_KEY_BYTES + 1).expect("cap")],
    )
    .expect("write");
    assert!(matches!(
        load_dr_public_key(state.path()),
        Err(DrError::Os(OsError::InputTooLarge { .. }))
    ));

    let offline = tempdir().expect("offline");
    let export = offline.path().join("big.txt");
    fs::write(
        &export,
        vec![b'a'; usize::try_from(MAX_DR_RECOVERY_KEY_EXPORT_BYTES + 1).expect("cap")],
    )
    .expect("write");
    assert!(matches!(
        verify_recovery_key_export(state.path(), &export),
        Err(DrError::Os(OsError::InputTooLarge { .. }))
    ));
}

#[cfg(unix)]
#[test]
fn a_symlinked_public_key_is_refused() {
    let state = tempdir().expect("state");
    let elsewhere = tempdir().expect("elsewhere");
    let key = DrRecoveryKey::from_seed(&SEED).expect("key");
    let real = elsewhere.path().join("recovery.ek");
    fs::write(&real, key.public_key().to_bytes()).expect("write");
    fs::create_dir_all(state.path().join("dr")).expect("mkdir");
    std::os::unix::fs::symlink(&real, state.path().join(DR_PUBLIC_KEY_REL_PATH)).expect("link");
    assert!(matches!(
        load_dr_public_key(state.path()),
        Err(DrError::Os(OsError::SymlinkRefused { .. }))
    ));
}
