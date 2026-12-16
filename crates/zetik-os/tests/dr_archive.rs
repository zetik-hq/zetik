//! `.zdr` sealing and opening fail closed on tamper, wrong key, and size abuse.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;

use tempfile::tempdir;
use zetik_crypto::{Domain, HybridEncapsulationKey};
use zetik_os::{
    DrBundle, DrError, DrLimits, DrRecoveryKey, MAX_ZDR_ARCHIVE_BYTES, OsError, ZDR_MAGIC,
    ZDR_SCHEMA_VERSION, open_zdr, open_zdr_with_limits, read_zdr_file, read_zdr_header, seal_zdr,
};

const SEED: [u8; 64] = [0x11; 64];
const OTHER_SEED: [u8; 64] = [0x22; 64];
/// 2026-12-12T10:00:00.000Z
const CREATED_AT_MS: i64 = 1_797_069_600_000;
const PREAMBLE_LEN: usize = 13;

fn key() -> DrRecoveryKey {
    DrRecoveryKey::from_seed(&SEED).expect("key")
}

fn bundle() -> DrBundle {
    let mut files = BTreeMap::new();
    files.insert("license/license.zlic".to_owned(), b"license-bytes".to_vec());
    files.insert(
        "network/10-eth0.network".to_owned(),
        b"[Match]\nName=eth0\n".to_vec(),
    );
    DrBundle {
        database: b"SQLite format 3\0 pretend database body".repeat(64),
        files,
    }
}

fn sealed() -> Vec<u8> {
    seal_zdr(&bundle(), key().public_key(), CREATED_AT_MS, "1.4.0").expect("seal")
}

fn header_len(archive: &[u8]) -> usize {
    usize::try_from(u32::from_be_bytes([
        archive[9],
        archive[10],
        archive[11],
        archive[12],
    ]))
    .expect("len")
}

#[test]
fn round_trip_restores_the_bundle_and_header() {
    let archive = sealed();
    assert_eq!(&archive[..8], &ZDR_MAGIC);
    assert_eq!(&archive[..8], b"ZTK\x01DR\0\0");
    assert_eq!(archive[8], 0x12);

    let opened = open_zdr(&archive, &key()).expect("open");
    assert_eq!(opened.bundle, bundle());
    assert_eq!(opened.header.schema_version, ZDR_SCHEMA_VERSION);
    assert_eq!(opened.header.created_at_utc, "2026-12-12T10:00:00.000Z");
    assert_eq!(opened.header.source_version, "1.4.0");
    assert_eq!(opened.header.recovery_key_id, key().public_key().key_id());

    let header = read_zdr_header(&archive).expect("header");
    assert_eq!(header, opened.header);
}

#[test]
fn the_payload_is_compressed_and_encrypted() {
    let archive = sealed();
    let raw = bundle();
    assert!(
        archive.len() < raw.database.len(),
        "repetitive DB must compress"
    );
    let needle = b"pretend database body";
    assert!(!archive.windows(needle.len()).any(|w| w == needle));
}

#[test]
fn every_one_bit_flip_in_aad_or_ciphertext_is_rejected() {
    let archive = sealed();
    let k = key();
    let hlen = header_len(&archive);
    let envelope_start = PREAMBLE_LEN + hlen;
    let positions = [
        ("magic", 0),
        ("magic tail", 7),
        ("suite", 8),
        ("header length", 12),
        ("header first byte", PREAMBLE_LEN),
        ("header middle", PREAMBLE_LEN + hlen / 2),
        ("header last byte", envelope_start - 1),
        ("envelope suite", envelope_start),
        ("x25519 ephemeral", envelope_start + 5),
        ("ml-kem ciphertext", envelope_start + 600),
        ("nonce", envelope_start + 1 + 32 + 1_568 + 3),
        ("ciphertext", envelope_start + 1 + 32 + 1_568 + 12 + 4),
        ("gcm tag", archive.len() - 1),
    ];
    for (what, index) in positions {
        let mut tampered = archive.clone();
        tampered[index] ^= 0x01;
        let result = open_zdr(&tampered, &k);
        assert!(result.is_err(), "flip in {what} at {index} was accepted");
    }
    // Flips inside the authenticated header that still decode surface as auth failures.
    let mut tampered = archive.clone();
    tampered[envelope_start - 2] ^= 0x01;
    assert!(matches!(
        open_zdr(&tampered, &k),
        Err(DrError::AuthenticationFailed | DrError::MalformedArchive { .. })
    ));
    let mut tampered = archive;
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(matches!(
        open_zdr(&tampered, &k),
        Err(DrError::AuthenticationFailed)
    ));
}

#[test]
fn a_wrong_recovery_key_is_rejected() {
    let other = DrRecoveryKey::from_seed(&OTHER_SEED).expect("other");
    assert!(matches!(
        open_zdr(&sealed(), &other),
        Err(DrError::AuthenticationFailed)
    ));
}

#[test]
fn an_envelope_sealed_under_another_domain_is_rejected() {
    let good = sealed();
    let envelope_start = PREAMBLE_LEN + header_len(&good);
    let aad = &good[..envelope_start];
    let ek = HybridEncapsulationKey::from_bytes(key().public_key().to_bytes()).expect("ek");
    let envelope = ek
        .seal(Domain::License, aad, b"anything")
        .expect("seal under License");
    let mut forged = aad.to_vec();
    forged.extend_from_slice(&envelope.to_bytes());
    assert!(matches!(
        open_zdr(&forged, &key()),
        Err(DrError::AuthenticationFailed)
    ));
}

#[test]
fn a_wrong_suite_byte_is_rejected_before_decryption() {
    let mut archive = sealed();
    archive[8] = 0x11;
    assert!(matches!(
        read_zdr_header(&archive),
        Err(DrError::MalformedArchive { .. })
    ));
}

#[test]
fn truncated_archives_are_rejected() {
    let archive = sealed();
    let k = key();
    for cut in [0, 7, PREAMBLE_LEN - 1, PREAMBLE_LEN + 3, archive.len() - 1] {
        let result = open_zdr(&archive[..cut], &k);
        assert!(result.is_err(), "archive cut at {cut} was accepted");
    }
    assert!(matches!(
        open_zdr(&archive[..PREAMBLE_LEN + 3], &k),
        Err(DrError::MalformedArchive { .. })
    ));
}

#[test]
fn appended_bytes_are_rejected() {
    let mut archive = sealed();
    archive.push(0);
    assert!(open_zdr(&archive, &key()).is_err());
}

#[test]
fn archives_over_the_cap_are_rejected() {
    let archive = sealed();
    let len = u64::try_from(archive.len()).expect("len");
    let at_cap = DrLimits {
        max_archive_bytes: len,
        ..DrLimits::DEFAULT
    };
    assert!(open_zdr_with_limits(&archive, &key(), &at_cap).is_ok());
    let under = DrLimits {
        max_archive_bytes: len - 1,
        ..DrLimits::DEFAULT
    };
    assert!(matches!(
        open_zdr_with_limits(&archive, &key(), &under),
        Err(DrError::Os(OsError::InputTooLarge { .. }))
    ));
}

#[test]
fn a_bundle_inflating_past_its_cap_is_rejected() {
    let archive = sealed();
    let real = open_zdr(&archive, &key()).expect("open");
    let inflated = real.header.bundle_len;
    let exact = DrLimits {
        max_bundle_bytes: inflated,
        ..DrLimits::DEFAULT
    };
    assert!(open_zdr_with_limits(&archive, &key(), &exact).is_ok());
    let tight = DrLimits {
        max_bundle_bytes: inflated - 1,
        ..DrLimits::DEFAULT
    };
    assert!(matches!(
        open_zdr_with_limits(&archive, &key(), &tight),
        Err(DrError::Os(OsError::InputTooLarge { .. }))
    ));
}

#[test]
fn archive_files_over_the_cap_are_refused_before_reading() {
    let dir = tempdir().expect("dir");
    let path = dir.path().join("huge.zdr");
    let file = fs::File::create(&path).expect("create");
    file.set_len(MAX_ZDR_ARCHIVE_BYTES + 1).expect("sparse");
    drop(file);
    assert!(matches!(
        read_zdr_file(&path),
        Err(DrError::Os(OsError::InputTooLarge { .. }))
    ));

    let ok = dir.path().join("ok.zdr");
    fs::write(&ok, sealed()).expect("write");
    assert_eq!(
        read_zdr_file(&ok).expect("read"),
        fs::read(&ok).expect("raw")
    );
}

#[cfg(unix)]
#[test]
fn symlinked_archive_files_are_refused() {
    let dir = tempdir().expect("dir");
    let real = dir.path().join("real.zdr");
    fs::write(&real, sealed()).expect("write");
    let link = dir.path().join("link.zdr");
    std::os::unix::fs::symlink(&real, &link).expect("link");
    assert!(matches!(
        read_zdr_file(&link),
        Err(DrError::Os(OsError::SymlinkRefused { .. }))
    ));
}

#[test]
fn unsafe_bundle_paths_are_refused_when_sealing() {
    let k = key();
    for bad in [
        "../escape",
        "/etc/passwd",
        "a//b",
        "license/.hidden",
        "",
        "a/../b",
    ] {
        let mut b = bundle();
        b.files.insert(bad.to_owned(), b"x".to_vec());
        let result = seal_zdr(&b, k.public_key(), CREATED_AT_MS, "1.4.0");
        assert!(result.is_err(), "path {bad:?} was accepted");
    }
}
