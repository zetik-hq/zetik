//! Negative security tests for confined operator secret paths, symlinks, and signing keys.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert confinement and signing key persistence with expect"
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use zetik_edge_enterprise::{
    EdgeEnterpriseError, load_or_generate_signing_key, persist_confined_secret_file,
};

fn unique_test_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "zetik-confinement-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create test temp root");
    dir
}

#[test]
fn escaping_absolute_path_fails_without_creating_outside_directory() {
    let base = unique_test_dir("escape");
    let confined = base.join("confined");
    let outside_dir = base.join("outside_never_created");
    let outside_file = outside_dir.join("secret.key");

    let err = persist_confined_secret_file(&confined, &outside_file, b"secret-material")
        .expect_err("path outside confined_root must be rejected");
    assert!(matches!(err, EdgeEnterpriseError::InvalidInput(_)));
    assert!(
        !outside_dir.exists(),
        "escaping path must fail BEFORE creating any parent directory outside confined_root"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parent_traversal_fails_without_creating_directory() {
    let base = unique_test_dir("dotdot");
    let confined = base.join("confined");
    let escaping = PathBuf::from("../escaped_dir/secret.key");

    let err = persist_confined_secret_file(&confined, &escaping, b"secret-material")
        .expect_err("parent traversal must be rejected");
    assert!(matches!(err, EdgeEnterpriseError::InvalidInput(_)));
    assert!(
        !base.join("escaped_dir").exists(),
        "parent traversal must not create any directory outside confined_root"
    );

    let _ = fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn symlinked_ancestor_and_target_are_rejected() {
    use std::os::unix::fs::symlink;

    let base = unique_test_dir("symlink");
    let confined = base.join("confined");
    let outside = base.join("outside");
    fs::create_dir_all(&confined).expect("create confined");
    fs::create_dir_all(&outside).expect("create outside");

    let link_dir = confined.join("sub");
    symlink(&outside, &link_dir).expect("create ancestor symlink");
    let target_via_link = link_dir.join("nested").join("secret.key");
    let err = persist_confined_secret_file(&confined, &target_via_link, b"secret-material")
        .expect_err("symlinked ancestor must be rejected");
    assert!(matches!(err, EdgeEnterpriseError::InvalidInput(_)));
    assert!(
        !outside.join("nested").exists(),
        "must not create directories through symlinked ancestor"
    );

    let outside_target = outside.join("victim.key");
    fs::write(&outside_target, b"original").expect("seed outside target");
    let link_file = confined.join("victim-link.key");
    symlink(&outside_target, &link_file).expect("create target symlink");
    let err = persist_confined_secret_file(&confined, &link_file, b"overwritten")
        .expect_err("symlinked target file must be rejected");
    assert!(matches!(err, EdgeEnterpriseError::InvalidInput(_)));
    assert_eq!(
        fs::read(&outside_target).expect("read outside target"),
        b"original",
        "symlink target must never be overwritten"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn signing_key_persists_atomically_with_0600_and_survives_restart_roundtrip() {
    let base = unique_test_dir("signing-key-persist");
    let confined = base.join("edge-state");
    let db_path = confined.join("edge.db");

    let key1 = load_or_generate_signing_key(&confined, &db_path)
        .expect("generate and persist initial signing key");
    let key_file = confined.join("edge.db.key");
    assert!(key_file.exists(), "signing key file must be persisted");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&key_file)
            .expect("key file metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "signing key file must have 0600 permissions");
    }

    let key2 = load_or_generate_signing_key(&confined, &db_path)
        .expect("reload persisted signing key after restart");
    assert_eq!(
        key1.verifying_key().to_bytes(),
        key2.verifying_key().to_bytes(),
        "reloaded signing key must match original public key for ledger seal continuity"
    );

    let _ = fs::remove_dir_all(&base);
}
