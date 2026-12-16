//! `.zos` OS Update Bundle codec: round trip and fail-closed verification.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use zetik_crypto::{CompositeSigningKey, Domain, SuiteId};
use zetik_os::{
    BundleRejection, MAX_ZOS_BUNDLE_BYTES, MAX_ZOS_MANIFEST_BYTES, OsArch, OsEdition, OsError,
    OsUpdateManifest, ZOS_MAGIC, ZosLimits, ZosPayload, ZosPayloads, ZosVerifier,
    inspect_zos_manifest, reseal_zos_file, seal_zos,
};

const ROOTFS: &[u8] = &[0x11; 9_000];
const VERITY: &[u8] = &[0x22; 1_500];
const UKI: &[u8] = &[0x33; 3_000];
const ROOTHASH: [u8; 32] = [0xAB; 32];
const LIMITS: ZosLimits = ZosLimits {
    rootfs_bytes: 64 * 1024,
    verity_bytes: 16 * 1024,
    uki_bytes: 16 * 1024,
};

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root key")
    })
}

fn payloads() -> ZosPayloads<'static> {
    ZosPayloads {
        rootfs: ROOTFS,
        verity: VERITY,
        uki: UKI,
    }
}

fn manifest(arch: OsArch) -> OsUpdateManifest {
    OsUpdateManifest::for_payloads("2027.1.0", arch, ROOTHASH.to_vec(), 3, &payloads())
        .expect("manifest")
}

/// Sealed bundles are cached: SLH-DSA signing takes seconds per call.
fn bundle(arch: OsArch) -> Vec<u8> {
    static X86_64: OnceLock<Vec<u8>> = OnceLock::new();
    static AARCH64: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = match arch {
        OsArch::Aarch64 => &AARCH64,
        _ => &X86_64,
    };
    cell.get_or_init(|| seal_zos(&manifest(arch), &payloads(), cold_root()).expect("seal"))
        .clone()
}

fn verifier(arch: OsArch) -> ZosVerifier {
    ZosVerifier::new(cold_root().verifying_key(), arch, LIMITS)
}

fn write(dir: &Path, bytes: &[u8]) {
    fs::write(dir.join("update.zos"), bytes).expect("write bundle");
}

fn verify(arch: OsArch, bytes: &[u8]) -> Result<zetik_os::VerifiedZos, OsError> {
    let inbox = tempfile::tempdir().expect("inbox");
    write(inbox.path(), bytes);
    verifier(arch).verify(inbox.path(), Path::new("update.zos"))
}

fn rejection(result: Result<zetik_os::VerifiedZos, OsError>) -> BundleRejection {
    match result {
        Err(OsError::BundleRejected { reason }) => reason,
        other => panic!("expected a bundle rejection, got {other:?}"),
    }
}

/// Offset of the composite signature inside a sealed bundle.
fn signature_offset(bytes: &[u8]) -> usize {
    let len = u32::from_be_bytes(bytes[9..13].try_into().expect("len"));
    13 + usize::try_from(len).expect("usize") + 4
}

#[test]
fn bundles_round_trip_for_both_architectures() {
    for arch in [OsArch::X86_64, OsArch::Aarch64] {
        let bytes = bundle(arch);
        assert_eq!(&bytes[..8], &ZOS_MAGIC);
        assert_eq!(bytes[8], 0x03, "Cold Root suite byte");

        let mut verified = verify(arch, &bytes).expect("valid bundle verifies");
        let mut decompressed_side = verified.manifest().clone();
        decompressed_side.zstd_sha512 = None;
        assert_eq!(decompressed_side, manifest(arch));
        assert_eq!(verified.manifest().arch, arch);
        for (payload, expected) in [
            (ZosPayload::Rootfs, ROOTFS),
            (ZosPayload::Verity, VERITY),
            (ZosPayload::Uki, UKI),
        ] {
            let mut out = Vec::new();
            let written = verified.write_payload(payload, &mut out).expect("payload");
            assert_eq!(out, expected, "{payload} payload");
            assert_eq!(written, u64::try_from(expected.len()).expect("u64"));
        }
    }
}

#[test]
fn manifest_cbor_round_trips_and_rejects_unknown_fields() {
    let original = manifest(OsArch::Aarch64);
    let cbor = original.to_cbor();
    assert_eq!(
        OsUpdateManifest::from_cbor(&cbor).expect("decode"),
        original
    );

    let mut tampered = cbor.clone();
    let at = tampered
        .windows(7)
        .position(|w| w == b"product")
        .expect("product key");
    tampered[at..at + 7].copy_from_slice(b"producx");
    assert!(OsUpdateManifest::from_cbor(&tampered).is_err());
}

#[test]
fn a_one_bit_tamper_of_the_ed25519_signature_fails_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    let at = signature_offset(&bytes) + 1 + 10;
    bytes[at] ^= 0x01;
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::Signature
    );
}

#[test]
fn a_one_bit_tamper_of_the_slh_dsa_signature_fails_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    let at = signature_offset(&bytes) + 1 + 64 + 100;
    bytes[at] ^= 0x01;
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::Signature
    );
}

#[test]
fn a_one_bit_tamper_of_the_manifest_fails_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    bytes[20] ^= 0x01;
    assert!(matches!(
        verify(OsArch::X86_64, &bytes),
        Err(OsError::BundleRejected { .. })
    ));
}

#[test]
fn a_signature_under_the_wrong_domain_fails_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    let sig_at = signature_offset(&bytes);
    let mut message = bytes[..9].to_vec();
    message.extend_from_slice(&bytes[13..sig_at - 4]);
    let wrong = cold_root()
        .sign(Domain::License, &message)
        .expect("sign")
        .to_bytes();
    bytes[sig_at..sig_at + wrong.len()].copy_from_slice(&wrong);
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::Signature
    );
}

#[test]
fn a_bundle_signed_by_another_key_fails_closed() {
    let rogue = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x7E; 64])
        .expect("rogue key");
    let bytes = seal_zos(&manifest(OsArch::X86_64), &payloads(), &rogue).expect("seal");
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::Signature
    );
}

#[test]
fn an_image_for_another_architecture_fails_closed() {
    let bytes = bundle(OsArch::Aarch64);
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::ArchMismatch {
            expected: OsArch::X86_64,
            found: OsArch::Aarch64,
        }
    );
}

#[test]
fn a_payload_that_does_not_match_its_sha512_fails_closed() {
    let other = ZosPayloads {
        rootfs: &[0x44; 9_000],
        ..payloads()
    };
    let bytes = seal_zos(&manifest(OsArch::X86_64), &other, cold_root()).expect("seal");
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::PayloadDigest(ZosPayload::Rootfs)
    );
}

/// Replaces the UKI stream of a sealed bundle, keeping its signed header.
fn with_uki_stream(bytes: &[u8], stream: &[u8]) -> Vec<u8> {
    let sig_at = signature_offset(bytes);
    let sig_len = u32::from_be_bytes(bytes[sig_at - 4..sig_at].try_into().expect("len"));
    let mut at = sig_at + usize::try_from(sig_len).expect("usize");
    for _ in 0..2 {
        let len = u64::from_be_bytes(bytes[at..at + 8].try_into().expect("len"));
        at += 8 + usize::try_from(len).expect("usize");
    }
    let mut out = bytes[..at].to_vec();
    out.extend_from_slice(&u64::try_from(stream.len()).expect("u64").to_be_bytes());
    out.extend_from_slice(stream);
    out
}

#[test]
fn a_re_encoded_payload_stream_fails_closed_even_when_it_decodes_the_same() {
    let bytes = bundle(OsArch::X86_64);
    let stored =
        ruzstd::encoding::compress_to_vec(UKI, ruzstd::encoding::CompressionLevel::Uncompressed);
    let swapped = with_uki_stream(&bytes, &stored);
    assert_ne!(
        swapped, bytes,
        "the stored frame differs from the sealed one"
    );
    assert_eq!(
        rejection(verify(OsArch::X86_64, &swapped)),
        BundleRejection::PayloadDigest(ZosPayload::Uki)
    );
}

#[test]
fn sealed_manifests_pin_the_compressed_stream_digests() {
    let verified = verify(OsArch::X86_64, &bundle(OsArch::X86_64)).expect("verifies");
    for payload in ZosPayload::ALL {
        assert!(
            verified.manifest().zstd_digest(payload).is_some(),
            "{payload} compressed digest is signed"
        );
    }
    assert!(
        manifest(OsArch::X86_64)
            .zstd_digest(ZosPayload::Rootfs)
            .is_none(),
        "an unsealed manifest has no compressed digests yet"
    );
}

#[test]
fn a_format_1_manifest_without_compressed_digests_still_decodes() {
    let original = manifest(OsArch::X86_64);
    let decoded = OsUpdateManifest::from_cbor(&original.to_cbor()).expect("format 1 decodes");
    assert_eq!(decoded, original);
}

#[test]
fn a_payload_one_byte_over_its_cap_fails_closed() {
    let exact = ZosLimits {
        uki_bytes: u64::try_from(UKI.len()).expect("u64"),
        ..LIMITS
    };
    let bytes = bundle(OsArch::X86_64);
    let inbox = tempfile::tempdir().expect("inbox");
    write(inbox.path(), &bytes);
    let name = Path::new("update.zos");

    ZosVerifier::new(cold_root().verifying_key(), OsArch::X86_64, exact)
        .verify(inbox.path(), name)
        .expect("a payload exactly at its cap verifies");

    let under = ZosLimits {
        uki_bytes: exact.uki_bytes - 1,
        ..LIMITS
    };
    let result = ZosVerifier::new(cold_root().verifying_key(), OsArch::X86_64, under)
        .verify(inbox.path(), name);
    assert!(
        matches!(result, Err(OsError::InputTooLarge { limit, .. }) if limit == under.uki_bytes),
        "{result:?}"
    );
}

#[test]
fn a_file_one_byte_over_the_bundle_cap_fails_before_parsing() {
    let inbox = tempfile::tempdir().expect("inbox");
    let file = fs::File::create(inbox.path().join("update.zos")).expect("create");
    file.set_len(MAX_ZOS_BUNDLE_BYTES + 1).expect("sparse file");
    let result = verifier(OsArch::X86_64).verify(inbox.path(), Path::new("update.zos"));
    assert!(
        matches!(result, Err(OsError::InputTooLarge { limit, .. }) if limit == MAX_ZOS_BUNDLE_BYTES),
        "{result:?}"
    );
}

#[test]
fn a_manifest_one_byte_over_its_cap_fails_before_allocation() {
    let mut bytes = ZOS_MAGIC.to_vec();
    bytes.push(0x03);
    bytes.extend_from_slice(&(MAX_ZOS_MANIFEST_BYTES + 1).to_be_bytes());
    let result = verify(OsArch::X86_64, &bytes);
    assert!(
        matches!(result, Err(OsError::InputTooLarge { limit, .. }) if limit == u64::from(MAX_ZOS_MANIFEST_BYTES)),
        "{result:?}"
    );
}

#[test]
fn trailing_bytes_after_the_last_payload_fail_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    bytes.push(0);
    assert!(matches!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::Framing(_)
    ));
}

#[test]
fn a_truncated_bundle_fails_closed() {
    let bytes = bundle(OsArch::X86_64);
    assert!(matches!(
        rejection(verify(OsArch::X86_64, &bytes[..bytes.len() - 1])),
        BundleRejection::Framing(_)
    ));
}

#[test]
fn a_wrong_magic_or_suite_fails_closed() {
    let mut bytes = bundle(OsArch::X86_64);
    bytes[8] = 0x01;
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::UnsupportedSuite(0x01)
    );
    bytes[0] = b'X';
    assert_eq!(
        rejection(verify(OsArch::X86_64, &bytes)),
        BundleRejection::BadMagic
    );
}

#[cfg(unix)]
#[test]
fn symlinked_or_escaping_bundle_paths_are_refused() {
    let outside = tempfile::tempdir().expect("outside");
    write(outside.path(), &bundle(OsArch::X86_64));
    let inbox = tempfile::tempdir().expect("inbox");
    std::os::unix::fs::symlink(
        outside.path().join("update.zos"),
        inbox.path().join("link.zos"),
    )
    .expect("symlink");

    let verifier = verifier(OsArch::X86_64);
    assert!(matches!(
        verifier.verify(inbox.path(), Path::new("link.zos")),
        Err(OsError::SymlinkRefused { .. })
    ));
    assert!(matches!(
        verifier.verify(inbox.path(), Path::new("../update.zos")),
        Err(OsError::PathEscape { .. })
    ));
    assert!(matches!(
        verifier.verify(inbox.path(), &outside.path().join("update.zos")),
        Err(OsError::PathEscape { .. })
    ));
}

#[test]
fn a_directory_in_the_inbox_is_not_a_bundle() {
    let inbox = tempfile::tempdir().expect("inbox");
    fs::create_dir(inbox.path().join("update.zos")).expect("dir");
    assert_eq!(
        rejection(verifier(OsArch::X86_64).verify(inbox.path(), Path::new("update.zos"))),
        BundleRejection::NotRegularFile
    );
}

/// A FIFO must be refused from the opened handle without blocking the open.
#[cfg(target_os = "linux")]
#[test]
fn a_fifo_in_the_inbox_is_refused_without_blocking() {
    let inbox = tempfile::tempdir().expect("inbox");
    let fifo = inbox.path().join("update.zos");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let inbox_path = inbox.path().to_path_buf();
    let _worker = std::thread::spawn(move || {
        let result = verifier(OsArch::X86_64).verify(&inbox_path, Path::new("update.zos"));
        let _ = done_tx.send(result.map(|_| ()));
    });
    let result = done_rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("verify returned instead of blocking on the FIFO");
    assert!(
        matches!(
            result,
            Err(OsError::BundleRejected {
                reason: BundleRejection::NotRegularFile
            })
        ),
        "{result:?}"
    );
}

#[test]
fn edition_metadata_round_trips_and_cross_edition_bundles_fail_closed() {
    assert_eq!(OsEdition::Community.as_str(), "community");
    assert_eq!(OsEdition::Enterprise.as_str(), "enterprise");
    assert_eq!(OsEdition::Community.edge_binary(), "zetik-edge");
    assert_eq!(OsEdition::Enterprise.edge_binary(), "zetik-edge-enterprise");
    assert_eq!(OsEdition::parse("community"), Some(OsEdition::Community));
    assert_eq!(OsEdition::parse("enterprise"), Some(OsEdition::Enterprise));
    assert_eq!(OsEdition::parse("commercial"), None);

    let enterprise_manifest = manifest(OsArch::X86_64).with_edition(OsEdition::Enterprise);
    let cbor = enterprise_manifest.to_cbor();
    let decoded = OsUpdateManifest::from_cbor(&cbor).expect("decode enterprise manifest");
    assert_eq!(decoded.edition, OsEdition::Enterprise);

    let enterprise_bytes =
        seal_zos(&enterprise_manifest, &payloads(), cold_root()).expect("seal enterprise");
    let inbox = tempfile::tempdir().expect("inbox");
    write(inbox.path(), &enterprise_bytes);

    // Community verifier (default) refuses an Enterprise bundle.
    let err = verifier(OsArch::X86_64).verify(inbox.path(), Path::new("update.zos"));
    assert_eq!(
        rejection(err),
        BundleRejection::EditionMismatch {
            expected: OsEdition::Community,
            found: OsEdition::Enterprise,
        }
    );

    // Enterprise verifier accepts the Enterprise bundle and refuses a Community bundle.
    let enterprise_verifier = verifier(OsArch::X86_64).with_edition(OsEdition::Enterprise);
    let verified = enterprise_verifier
        .verify(inbox.path(), Path::new("update.zos"))
        .expect("enterprise bundle verifies");
    assert_eq!(verified.manifest().edition, OsEdition::Enterprise);

    write(inbox.path(), &bundle(OsArch::X86_64));
    let err = enterprise_verifier.verify(inbox.path(), Path::new("update.zos"));
    assert_eq!(
        rejection(err),
        BundleRejection::EditionMismatch {
            expected: OsEdition::Enterprise,
            found: OsEdition::Community,
        }
    );
}

#[test]
fn reseal_zos_file_transfers_trust_and_rejects_tampered_payload() {
    let inbox = tempfile::tempdir().expect("inbox");
    write(inbox.path(), &bundle(OsArch::X86_64));

    let inspected =
        inspect_zos_manifest(inbox.path(), Path::new("update.zos")).expect("inspect manifest");
    assert_eq!(inspected.arch, OsArch::X86_64);
    assert_eq!(inspected.edition, OsEdition::Community);

    // Re-seal with a fresh Cold Root key.
    let new_root = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x99; 64])
        .expect("new cold root");
    let resealed_manifest =
        reseal_zos_file(inbox.path(), Path::new("update.zos"), &new_root, LIMITS)
            .expect("reseal succeeds");
    assert_eq!(resealed_manifest, inspected);

    // Old Cold Root now rejects; new Cold Root verifies cleanly.
    let old_err = verifier(OsArch::X86_64).verify(inbox.path(), Path::new("update.zos"));
    assert_eq!(rejection(old_err), BundleRejection::Signature);
    let verified = ZosVerifier::new(new_root.verifying_key(), OsArch::X86_64, LIMITS)
        .verify(inbox.path(), Path::new("update.zos"))
        .expect("new cold root verifies");
    assert_eq!(verified.manifest(), &inspected);

    // Reject a non-Cold-Root signing key.
    let wrong_suite =
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x77; 64]).expect("ml-dsa key");
    let wrong_err = reseal_zos_file(inbox.path(), Path::new("update.zos"), &wrong_suite, LIMITS);
    assert!(matches!(
        wrong_err,
        Err(OsError::BundleRejected {
            reason: BundleRejection::RootKeySuite
        })
    ));

    // Tamper 1 bit in the last byte (UKI payload) and confirm reseal refuses to blind-sign.
    let mut tampered = fs::read(inbox.path().join("update.zos")).expect("read");
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    write(inbox.path(), &tampered);
    let err = reseal_zos_file(inbox.path(), Path::new("update.zos"), &new_root, LIMITS);
    assert!(
        matches!(err, Err(OsError::BundleRejected { .. })),
        "{err:?}"
    );
}
