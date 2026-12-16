//! Offline Cold Root `seal_release` and `verify_release` integration tests.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-16

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, Domain, SuiteId, compute_content_hash,
};
use zetik_os::{
    DEFAULT_COLD_ROOT_KEY_ID, MAX_RELEASE_FILES, MAX_RELEASE_SIGNATURE_BYTES, OsArch, OsEdition,
    OsError, OsUpdateManifest, ReleaseSealOptions, ReleaseVerifyOptions, SHA512SUMS_FILE,
    SHA512SUMS_SIG_FILE, ZosLimits, ZosPayloads, ZosVerifier, format_size_label, parse_sha512sums,
    seal_release, seal_zos, verify_release,
};

fn ci_ephemeral_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x11; 64])
            .expect("ci key")
    })
}

fn cold_root_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0xA5; 64])
            .expect("cold root key")
    })
}

fn synthetic_zos(version: &str, arch: OsArch, edition: OsEdition) -> Vec<u8> {
    let rootfs = vec![0x2A; 4096];
    let verity = vec![0x3B; 1024];
    let uki = vec![0x4C; 2048];
    let payloads = ZosPayloads {
        rootfs: &rootfs,
        verity: &verity,
        uki: &uki,
    };
    let manifest = OsUpdateManifest::for_payloads(version, arch, vec![0xDE; 32], 1, &payloads)
        .expect("manifest")
        .with_edition(edition);
    seal_zos(&manifest, &payloads, ci_ephemeral_key()).expect("seal synthetic zos")
}

fn populate_synthetic_release_dir(dir: &Path, version: &str) {
    let files: &[(&str, Vec<u8>)] = &[
        (
            &format!("zetik-os-community-{version}-x86_64.ova"),
            vec![0x10; 12_000],
        ),
        (
            &format!("zetik-os-community-{version}-x86_64.qcow2"),
            vec![0x11; 11_000],
        ),
        (
            &format!("zetik-os-community-{version}-aarch64.qcow2"),
            vec![0x12; 10_500],
        ),
        (
            &format!("zetik-os-community-{version}-x86_64.img.zst"),
            vec![0x13; 9_800],
        ),
        (
            &format!("zetik-os-community-{version}-aarch64.img.zst"),
            vec![0x14; 9_400],
        ),
        (
            &format!("zetik-os-community-{version}-x86_64.zos"),
            synthetic_zos(version, OsArch::X86_64, OsEdition::Community),
        ),
        (
            &format!("zetik-edge-{version}-x86_64-unknown-linux-musl.tar.zst"),
            vec![0x20; 8_000],
        ),
        (
            &format!("zetik-edge-{version}-aarch64-unknown-linux-musl.tar.zst"),
            vec![0x21; 7_800],
        ),
        ("odoo_zetik_print-18.0.1.0.0.zip", vec![0x30; 4_200]),
        (
            &format!("erpnext_zetik_print-{version}.tar.gz"),
            vec![0x31; 3_100],
        ),
        (
            &format!("dolibarr_zetik_print-{version}.zip"),
            vec![0x32; 2_900],
        ),
        (
            "zetik.cdx.json",
            br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#
                .to_vec(),
        ),
    ];
    for (name, bytes) in files {
        fs::write(dir.join(name), bytes).expect("write synthetic artifact");
    }
}

fn seal_opts(dir: &Path, manifest_out: Option<PathBuf>) -> ReleaseSealOptions {
    ReleaseSealOptions {
        release_dir: dir.to_path_buf(),
        version: "1.0.0-rc.1".to_owned(),
        release_date: "2026-12-16".to_owned(),
        key_id: DEFAULT_COLD_ROOT_KEY_ID.to_owned(),
        channel: OsEdition::Community,
        url_prefix: "/releases/v1.0.0-rc.1".to_owned(),
        manifest_out,
        manifest_template: None,
    }
}

fn flip_bit(path: &Path, offset: usize) {
    let mut bytes = fs::read(path).expect("read for tamper");
    bytes[offset] ^= 0x01;
    fs::write(path, bytes).expect("write tampered");
}

#[test]
fn seal_and_verify_release_round_trip_and_reject_every_one_bit_tamper() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release_dir = dir.path().join("release");
    fs::create_dir(&release_dir).expect("mkdir");
    populate_synthetic_release_dir(&release_dir, "1.0.0-rc.1");

    let manifest_out = dir.path().join("release-manifest.json");
    let opts = seal_opts(&release_dir, Some(manifest_out.clone()));
    let report = seal_release(&opts, cold_root_key()).expect("seal_release");

    assert_eq!(report.version, "1.0.0-rc.1");
    assert_eq!(report.release_date, "2026-12-16");
    assert_eq!(
        report.sealed_zos,
        vec!["zetik-os-community-1.0.0-rc.1-x86_64.zos"]
    );
    assert_eq!(report.signed_sboms, vec!["zetik.cdx.json"]);
    assert_eq!(report.manifest_artifact_count, 11);

    let expected_vk_bytes = cold_root_key().verifying_key().to_bytes();
    assert_eq!(
        report.cold_root_fingerprint,
        compute_content_hash(&expected_vk_bytes)
    );
    assert_eq!(
        fs::read(&report.public_key_path).expect("read exported pubkey"),
        expected_vk_bytes
    );

    // Re-sealed .zos rejects the old CI ephemeral key and verifies under Cold Root.
    let limits = ZosLimits {
        rootfs_bytes: 64 * 1024,
        verity_bytes: 16 * 1024,
        uki_bytes: 16 * 1024,
    };
    assert!(
        ZosVerifier::new(ci_ephemeral_key().verifying_key(), OsArch::X86_64, limits)
            .verify(
                &release_dir,
                Path::new("zetik-os-community-1.0.0-rc.1-x86_64.zos")
            )
            .is_err()
    );

    // Signatures are bound to Domain::ColdRelease and rejected under Domain::License.
    let sums_bytes = fs::read(release_dir.join(SHA512SUMS_FILE)).expect("read SHA512SUMS");
    let sums_sig = CompositeSignature::from_bytes(
        fs::read(release_dir.join(SHA512SUMS_SIG_FILE)).expect("read SHA512SUMS.sig"),
    )
    .expect("parse sig");
    assert!(
        cold_root_key()
            .verifying_key()
            .verify(Domain::License, &sums_bytes, &sums_sig)
            .is_err()
    );

    // Regenerated manifest has real values and air-gap paths.
    let manifest_json: Value =
        serde_json::from_slice(&fs::read(&manifest_out).expect("read manifest"))
            .expect("parse manifest");
    assert_eq!(manifest_json["releaseVersion"], "1.0.0-rc.1");
    assert_eq!(manifest_json["releaseDate"], "2026-12-16");
    assert_eq!(
        manifest_json["coldRoot"]["sha512Fingerprint"],
        report.cold_root_fingerprint.to_string()
    );
    assert_eq!(
        manifest_json["coldRoot"]["publicKeyPath"],
        format!("/releases/v1.0.0-rc.1/{DEFAULT_COLD_ROOT_KEY_ID}.pub")
    );
    assert_eq!(
        manifest_json["nis2ComplianceMatrix"]
            .as_array()
            .expect("nis2 array")
            .len(),
        6
    );

    // Full offline verification succeeds cleanly.
    let verify_opts = ReleaseVerifyOptions {
        release_dir: release_dir.clone(),
        trust_root: report.public_key_path.clone(),
        manifest: Some(manifest_out.clone()),
    };
    let verified = verify_release(&verify_opts).expect("verify_release");
    assert_eq!(verified.cold_root_fingerprint, report.cold_root_fingerprint);
    assert_eq!(verified.verified_zos.len(), 1);
    assert_eq!(verified.verified_sboms, vec!["zetik.cdx.json"]);
    assert_eq!(verified.verified_manifest_artifacts, Some(11));

    // Wrong trust root key fails closed.
    let wrong_pub = dir.path().join("wrong.pub");
    fs::write(&wrong_pub, ci_ephemeral_key().verifying_key().to_bytes()).expect("write wrong pub");
    assert!(
        verify_release(&ReleaseVerifyOptions {
            release_dir: release_dir.clone(),
            trust_root: wrong_pub,
            manifest: Some(manifest_out.clone()),
        })
        .is_err()
    );

    assert_one_bit_tampers_fail(&release_dir, &verify_opts, &manifest_json, dir.path());
}

fn assert_one_bit_tampers_fail(
    release_dir: &Path,
    verify_opts: &ReleaseVerifyOptions,
    manifest_json: &Value,
    scratch_dir: &Path,
) {
    // 1-bit tamper in an artifact fails closed.
    let ova_path = release_dir.join("zetik-os-community-1.0.0-rc.1-x86_64.ova");
    flip_bit(&ova_path, 42);
    assert!(verify_release(verify_opts).is_err());
    flip_bit(&ova_path, 42);

    // 1-bit tamper in SHA512SUMS fails closed.
    let sums_path = release_dir.join(SHA512SUMS_FILE);
    flip_bit(&sums_path, 0);
    assert!(verify_release(verify_opts).is_err());
    flip_bit(&sums_path, 0);

    // 1-bit tamper in SHA512SUMS.sig (Ed25519 part and SLH-DSA part) fails closed.
    let sums_sig_path = release_dir.join(SHA512SUMS_SIG_FILE);
    flip_bit(&sums_sig_path, 5);
    assert!(verify_release(verify_opts).is_err());
    flip_bit(&sums_sig_path, 5);
    flip_bit(&sums_sig_path, 128);
    assert!(verify_release(verify_opts).is_err());
    flip_bit(&sums_sig_path, 128);

    // 1-bit tamper in SBOM signature fails closed.
    let sbom_sig_path = release_dir.join("zetik.cdx.json.sig");
    flip_bit(&sbom_sig_path, 10);
    assert!(verify_release(verify_opts).is_err());
    flip_bit(&sbom_sig_path, 10);

    // 1-bit tamper in release-manifest.json fails closed.
    let mut bad_manifest = manifest_json.clone();
    bad_manifest["artifacts"][0]["downloadPath"] =
        Value::String("https://cdn.example.com/bad.ova".to_owned());
    let bad_manifest_path = scratch_dir.join("bad-manifest.json");
    fs::write(
        &bad_manifest_path,
        serde_json::to_vec(&bad_manifest).expect("json"),
    )
    .expect("write bad manifest");
    assert!(
        verify_release(&ReleaseVerifyOptions {
            release_dir: release_dir.to_path_buf(),
            trust_root: verify_opts.trust_root.clone(),
            manifest: Some(bad_manifest_path),
        })
        .is_err()
    );

    // Restored directory still verifies cleanly.
    verify_release(verify_opts).expect("clean after restoring flips");
}

#[test]
fn seal_release_rejects_missing_sbom_wrong_suite_and_external_url_prefix() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path()
            .join("zetik-edge-1.0.0-x86_64-unknown-linux-musl.tar.zst"),
        b"bin",
    )
    .expect("write");

    // Missing SBOM fails closed.
    let opts = seal_opts(dir.path(), None);
    assert!(matches!(
        seal_release(&opts, cold_root_key()),
        Err(OsError::InvalidValue { .. })
    ));

    // Wrong suite key fails closed.
    let wrong_suite =
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x22; 64]).expect("ml-dsa");
    assert!(matches!(
        seal_release(&opts, &wrong_suite),
        Err(OsError::InvalidValue { .. })
    ));

    // External URL prefix fails closed.
    let mut bad_url = opts;
    bad_url.url_prefix = "https://cdn.example.com/releases".to_owned();
    assert!(matches!(
        seal_release(&bad_url, cold_root_key()),
        Err(OsError::InvalidValue { .. })
    ));
}

#[test]
fn format_size_label_and_parse_sha512sums_enforce_invariants() {
    assert_eq!(format_size_label(0), "0 B");
    assert_eq!(format_size_label(512), "512 B");
    assert_eq!(format_size_label(142 * 1024), "142 KiB");
    assert_eq!(format_size_label(26_004_685), "24.8 MiB");
    assert_eq!(format_size_label(384 * 1024 * 1024), "384 MiB");
    assert_eq!(format_size_label(1_610_612_736), "1.5 GiB");

    let valid_hex = "a".repeat(128);
    let parsed = parse_sha512sums(&format!("{valid_hex}  artifact.tar.zst\n")).expect("parse");
    assert_eq!(parsed.len(), 1);

    // Reject path traversal, duplicate filenames, and truncated digests.
    assert!(parse_sha512sums(&format!("{valid_hex}  ../escape.bin\n")).is_err());
    assert!(parse_sha512sums(&format!("{valid_hex}  dup.bin\n{valid_hex}  dup.bin\n")).is_err());
    assert!(parse_sha512sums("deadbeef  short.bin\n").is_err());
}

#[test]
fn seal_and_verify_release_enforce_file_count_and_signature_size_caps() {
    // 1. MAX_RELEASE_FILES + 1 files in release_dir fails closed with InputTooLarge.
    let many_dir = tempfile::tempdir().expect("many tempdir");
    for idx in 0..=MAX_RELEASE_FILES {
        fs::write(many_dir.path().join(format!("artifact-{idx:04}.bin")), b"x")
            .expect("write artifact");
    }
    let opts = seal_opts(many_dir.path(), None);
    assert!(matches!(
        seal_release(&opts, cold_root_key()),
        Err(OsError::InputTooLarge { limit, .. })
            if limit == u64::try_from(MAX_RELEASE_FILES).expect("limit u64")
    ));

    // 2. MAX_RELEASE_SIGNATURE_BYTES + 1 signature file fails closed with InputTooLarge.
    let sig_dir = tempfile::tempdir().expect("sig tempdir");
    let pub_path = sig_dir.path().join("cold-root.pub");
    fs::write(&pub_path, cold_root_key().verifying_key().to_bytes()).expect("write pub");
    fs::write(sig_dir.path().join(SHA512SUMS_FILE), b"").expect("write sums");
    let oversized_len = usize::try_from(MAX_RELEASE_SIGNATURE_BYTES).expect("usize") + 1;
    fs::write(
        sig_dir.path().join(SHA512SUMS_SIG_FILE),
        vec![0_u8; oversized_len],
    )
    .expect("write oversized sig");
    assert!(matches!(
        verify_release(&ReleaseVerifyOptions {
            release_dir: sig_dir.path().to_path_buf(),
            trust_root: pub_path,
            manifest: None,
        }),
        Err(OsError::InputTooLarge { limit, .. }) if limit == MAX_RELEASE_SIGNATURE_BYTES
    ));
}
