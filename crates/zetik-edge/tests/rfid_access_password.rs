//! Per-tag RFID access password derivation through the public lock secret API.

// Rust guideline compliant 2026-12-09

use std::path::{Path, PathBuf};

use zetik_edge::{EdgeError, RFID_LOCK_SECRET_LEN, RfidLockSecret, default_rfid_lock_key_path};

fn fixture_secret() -> RfidLockSecret {
    let mut bytes = [0_u8; RFID_LOCK_SECRET_LEN];
    for (idx, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::try_from(idx).unwrap_or_default();
    }
    RfidLockSecret::from_bytes(bytes)
}

// Expected values computed independently with Python's `hmac` module:
// HMAC-SHA256(key = 00..1F, msg = b"zetik/rfid-access/v1\0" || EPC bytes).
const EPC_A: &str = "3174257BF4499602D2000000";
const EPC_B: &str = "3174257BF4499602D2000001";

#[test]
fn same_epc_and_secret_give_the_same_password() -> Result<(), EdgeError> {
    let secret = fixture_secret();
    let first = secret.access_password(EPC_A)?;
    let second = secret.access_password(EPC_A)?;
    assert_eq!(first, second);
    assert_eq!(first.get(), 0xAB7D_D6C2);
    Ok(())
}

#[test]
fn different_epc_gives_a_different_password() -> Result<(), EdgeError> {
    let secret = fixture_secret();
    let a = secret.access_password(EPC_A)?;
    let b = secret.access_password(EPC_B)?;
    assert_ne!(a, b);
    assert_eq!(b.get(), 0xDE58_F33B);
    Ok(())
}

#[test]
fn epc_hex_case_does_not_change_the_password() -> Result<(), EdgeError> {
    let secret = fixture_secret();
    assert_eq!(
        secret.access_password(EPC_A)?,
        secret.access_password(&EPC_A.to_ascii_lowercase())?
    );
    Ok(())
}

#[test]
fn different_secret_gives_a_different_password() -> Result<(), EdgeError> {
    let other = RfidLockSecret::from_bytes([0xA5; RFID_LOCK_SECRET_LEN]);
    assert_ne!(
        fixture_secret().access_password(EPC_A)?,
        other.access_password(EPC_A)?
    );
    Ok(())
}

#[test]
fn malformed_epc_is_rejected() {
    let secret = fixture_secret();
    assert!(secret.access_password("").is_err());
    assert!(secret.access_password("ABC").is_err());
    assert!(secret.access_password("ZZ").is_err());
    // Gen2 EPC banks hold whole 16-bit words, so a lone byte is rejected too.
    assert!(secret.access_password("AB").is_err());
}

#[test]
fn lock_key_defaults_next_to_the_database() {
    assert_eq!(
        default_rfid_lock_key_path(Path::new("/var/lib/zetik/edge.db")),
        PathBuf::from("/var/lib/zetik/edge.db.rfid-lock.key")
    );
}

#[test]
fn lock_key_is_created_once_then_reloaded_unchanged() -> Result<(), EdgeError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("keys").join("edge.db.rfid-lock.key");

    let created = RfidLockSecret::load_or_create(&path)?;
    let reloaded = RfidLockSecret::load_or_create(&path)?;

    assert_eq!(
        created.access_password(EPC_A)?,
        reloaded.access_password(EPC_A)?
    );
    assert_eq!(std::fs::metadata(&path)?.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&path)?.permissions().mode() & 0o777,
            0o600
        );
    }
    Ok(())
}

#[test]
fn lock_key_with_a_wrong_length_is_refused() -> Result<(), EdgeError> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("short.key");
    std::fs::write(&path, [7_u8; 16])?;

    let Err(err) = RfidLockSecret::load_or_create(&path) else {
        panic!("a 16-byte key must be refused");
    };
    assert!(
        err.to_string().contains("expected 32 bytes, found 16"),
        "{err}"
    );
    Ok(())
}

#[test]
fn debug_output_redacts_the_secret() {
    let rendered = format!("{:?}", fixture_secret());
    assert_eq!(rendered, "RfidLockSecret([REDACTED])");
    assert!(!rendered.contains("1F"));
}
