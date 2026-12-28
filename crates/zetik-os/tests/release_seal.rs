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
            &format!("zetik-os-community-{version}-x86_64.vhdx"),
            vec![0x15; 10_200],
        ),
        (
            &format!("zetik-os-community-{version}-aarch64.vhdx"),
            vec![0x16; 10_100],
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
        (
            &format!("zetik-printer-sim-{version}-x86_64-unknown-linux-musl.tar.zst"),
            vec![0x22; 2_100],
        ),
        (
            &format!("zetik-printer-sim-{version}-aarch64-unknown-linux-musl.tar.zst"),
            vec![0x23; 2_000],
        ),
        ("odoo_zetik_print-18.0.1.0.0.zip", vec![0x30; 4_200]),
        ("erpnext_zetik_print-1.0.0.tar.gz", vec![0x31; 3_100]),
        ("module_zetikprint-2.0.0.zip", vec![0x32; 2_900]),
        (&format!("zetik-docs-{version}.tar.gz"), vec![0x40; 5_500]),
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
    assert_eq!(report.manifest_artifact_count, 16);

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

    assert_community_vhdx_entries(&manifest_json);
    assert_community_docs_entry(&manifest_json);
    assert_erp_addon_entries(&manifest_json);
    assert_printer_simulator_entries(&manifest_json, &sums_bytes);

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
    assert_eq!(verified.verified_manifest_artifacts, Some(16));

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

fn assert_community_vhdx_entries(manifest_json: &Value) {
    let artifacts = manifest_json["artifacts"]
        .as_array()
        .expect("artifacts array");
    let vhdx_x86 = artifacts
        .iter()
        .find(|a| a["id"] == "zetik-os-vhdx-x86_64")
        .expect("community x86_64 vhdx entry");
    assert_eq!(vhdx_x86["category"], "appliance");
    assert_eq!(vhdx_x86["format"], ".vhdx");
    assert_eq!(vhdx_x86["arch"], "x86_64");
    assert_eq!(vhdx_x86["license"], "AGPL-3.0-only");
    assert_eq!(
        vhdx_x86["fileName"],
        "zetik-os-community-1.0.0-rc.1-x86_64.vhdx"
    );
    assert_eq!(
        vhdx_x86["downloadPath"],
        "/releases/v1.0.0-rc.1/zetik-os-community-1.0.0-rc.1-x86_64.vhdx"
    );
    assert_eq!(
        vhdx_x86["name"],
        "Zetik OS Appliance — Hyper-V Gen2 (x86_64)"
    );
    assert_eq!(
        vhdx_x86["nameFr"],
        "Appliance Zetik OS — Hyper-V Gen2 (x86_64)"
    );
    assert!(
        vhdx_x86["targetSummary"]
            .as_str()
            .expect("targetSummary")
            .contains("Hyper-V Gen2")
    );
    assert!(
        vhdx_x86["targetSummaryFr"]
            .as_str()
            .expect("targetSummaryFr")
            .contains("Hyper-V Gen2")
    );
    let vhdx_arm = artifacts
        .iter()
        .find(|a| a["id"] == "zetik-os-vhdx-arm64")
        .expect("community arm64 vhdx entry");
    assert_eq!(vhdx_arm["category"], "appliance");
    assert_eq!(vhdx_arm["format"], ".vhdx");
    assert_eq!(vhdx_arm["arch"], "ARM64");
    assert_eq!(vhdx_arm["license"], "AGPL-3.0-only");
    assert_eq!(
        vhdx_arm["fileName"],
        "zetik-os-community-1.0.0-rc.1-aarch64.vhdx"
    );
    assert_eq!(
        vhdx_arm["name"],
        "Zetik OS Appliance — Hyper-V Gen2 (ARM64)"
    );
    assert_eq!(
        vhdx_arm["nameFr"],
        "Appliance Zetik OS — Hyper-V Gen2 (ARM64)"
    );
}

fn assert_community_docs_entry(manifest_json: &Value) {
    let artifacts = manifest_json["artifacts"]
        .as_array()
        .expect("artifacts array");
    let docs = artifacts
        .iter()
        .find(|a| a["id"] == "zetik-docs-offline")
        .expect("community offline docs entry");
    assert_eq!(docs["category"], "documentation");
    assert_eq!(docs["format"], ".tar.gz");
    assert_eq!(docs["arch"], "noarch");
    assert_eq!(docs["license"], "AGPL-3.0-only");
    assert_eq!(docs["fileName"], "zetik-docs-1.0.0-rc.1.tar.gz");
    assert_eq!(
        docs["downloadPath"],
        "/releases/v1.0.0-rc.1/zetik-docs-1.0.0-rc.1.tar.gz"
    );
    assert_eq!(
        docs["name"],
        "Zetik Offline Documentation (EN / FR + Pagefind)"
    );
    assert_eq!(
        docs["nameFr"],
        "Documentation hors-ligne Zetik (EN / FR + Pagefind)"
    );
    assert_eq!(
        docs["targetSummary"],
        "Self-contained bilingual EN/FR documentation with offline Pagefind search and local fonts"
    );
    assert_eq!(
        docs["targetSummaryFr"],
        "Documentation bilingue EN/FR autonome avec recherche Pagefind hors-ligne et polices locales"
    );
}

/// Addon files keep their own version, and each entry carries the license its addon declares.
fn assert_erp_addon_entries(manifest_json: &Value) {
    let artifacts = manifest_json["artifacts"]
        .as_array()
        .expect("artifacts array");
    let addon = |id: &str| {
        artifacts
            .iter()
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("missing {id} entry"))
    };

    let odoo = addon("erp-addon-odoo");
    assert_eq!(odoo["fileName"], "odoo_zetik_print-18.0.1.0.0.zip");
    assert_eq!(odoo["license"], "LGPL-3");

    let erpnext = addon("erp-addon-erpnext");
    assert_eq!(erpnext["fileName"], "erpnext_zetik_print-1.0.0.tar.gz");
    assert_eq!(erpnext["license"], "GPL-3.0-or-later");

    // Dolistore requires the `module_<directory>-<version>.zip` name.
    let dolibarr = addon("erp-addon-dolibarr");
    assert_eq!(dolibarr["fileName"], "module_zetikprint-2.0.0.zip");
    assert_eq!(dolibarr["license"], "GPL-3.0-or-later");
    assert_eq!(
        dolibarr["targetSummary"],
        "Label printing from shipments, orders, products, and manufacturing orders in Dolibarr ERP/CRM"
    );
    assert_eq!(
        dolibarr["targetSummaryFr"],
        "Impression d'étiquettes depuis les expéditions, commandes, produits et ordres de fabrication de Dolibarr ERP/CRM"
    );
}

/// The manifest and the signed checksums both list the simulator, with the same digest.
fn assert_printer_simulator_entries(manifest_json: &Value, sums_bytes: &[u8]) {
    let sums = std::str::from_utf8(sums_bytes).expect("SHA512SUMS is UTF-8");
    let artifacts = manifest_json["artifacts"]
        .as_array()
        .expect("artifacts array");
    for (slug, arch) in [("x86_64", "x86_64"), ("aarch64", "ARM64")] {
        let id = format!("zetik-printer-sim-linux-{slug}-musl");
        let entry = artifacts
            .iter()
            .find(|a| a["id"] == id.as_str())
            .unwrap_or_else(|| panic!("missing {id} entry"));
        let file_name = format!("zetik-printer-sim-1.0.0-rc.1-{slug}-unknown-linux-musl.tar.zst");
        assert_eq!(entry["fileName"], file_name);
        assert_eq!(entry["category"], "edge_binary");
        assert_eq!(entry["format"], ".tar.zst");
        assert_eq!(entry["arch"], arch);
        assert_eq!(entry["license"], "AGPL-3.0-only");
        assert_eq!(
            entry["targetSummary"],
            "Virtual thermal printer to try Zetik without printer hardware"
        );
        assert_eq!(
            entry["targetSummaryFr"],
            "Imprimante thermique virtuelle pour essayer Zetik sans matériel"
        );
        let digest = entry["sha512"].as_str().expect("sha512");
        assert!(
            sums.lines()
                .any(|line| line == format!("{digest}  {file_name}")),
            "SHA512SUMS must list {file_name}"
        );
    }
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

#[test]
fn seal_release_classifies_enterprise_vhdx() {
    let sbom = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#;
    let ent_tmp = tempfile::tempdir().expect("enterprise tempdir");
    let ent_dir = ent_tmp.path().join("release");
    fs::create_dir(&ent_dir).expect("mkdir ent");
    fs::write(ent_dir.join("zetik.cdx.json"), sbom).expect("sbom");
    for (name, byte) in [
        ("zetik-os-enterprise-1.2.0-x86_64.vhdx", 0x41),
        ("zetik-os-enterprise-1.2.0-aarch64.vhdx", 0x42),
        ("zetik-os-community-1.2.0-x86_64.vhdx", 0x43),
    ] {
        fs::write(ent_dir.join(name), vec![byte; 4096]).expect("write vhdx fixture");
    }
    let ent_manifest_out = ent_tmp.path().join("enterprise-manifest.json");
    let ent_opts = ReleaseSealOptions {
        release_dir: ent_dir,
        version: "1.2.0".to_owned(),
        release_date: "2026-12-20".to_owned(),
        key_id: DEFAULT_COLD_ROOT_KEY_ID.to_owned(),
        channel: OsEdition::Enterprise,
        url_prefix: "/releases/v1.2.0".to_owned(),
        manifest_out: Some(ent_manifest_out.clone()),
        manifest_template: None,
    };
    let ent_report = seal_release(&ent_opts, cold_root_key()).expect("seal enterprise");
    assert_eq!(ent_report.manifest_artifact_count, 2);
    let ent_json: Value =
        serde_json::from_slice(&fs::read(&ent_manifest_out).expect("read ent manifest"))
            .expect("parse ent manifest");
    let ent_artifacts = ent_json["artifacts"].as_array().expect("ent artifacts");
    assert_eq!(ent_artifacts.len(), 2);
    assert_eq!(ent_artifacts[0]["id"], "zetik-os-vhdx-x86_64");
    assert_eq!(ent_artifacts[0]["category"], "appliance");
    assert_eq!(ent_artifacts[0]["format"], ".vhdx");
    assert_eq!(ent_artifacts[0]["arch"], "x86_64");
    assert_eq!(ent_artifacts[0]["license"], "Commercial");
    assert_eq!(
        ent_artifacts[0]["fileName"],
        "zetik-os-enterprise-1.2.0-x86_64.vhdx"
    );
    assert!(
        ent_artifacts[0]["targetSummary"]
            .as_str()
            .expect("targetSummary")
            .contains("Hyper-V Gen2")
    );
    assert!(
        ent_artifacts[0]["targetSummaryFr"]
            .as_str()
            .expect("targetSummaryFr")
            .contains("Hyper-V Gen2")
    );
    assert_eq!(ent_artifacts[1]["id"], "zetik-os-vhdx-arm64");
    assert_eq!(ent_artifacts[1]["arch"], "ARM64");
    assert_eq!(ent_artifacts[1]["license"], "Commercial");
    assert_eq!(
        ent_artifacts[1]["fileName"],
        "zetik-os-enterprise-1.2.0-aarch64.vhdx"
    );
    assert!(
        ent_artifacts[1]["targetSummary"]
            .as_str()
            .expect("targetSummary")
            .contains("Hyper-V Gen2")
    );
    assert!(
        ent_artifacts[1]["targetSummaryFr"]
            .as_str()
            .expect("targetSummaryFr")
            .contains("Hyper-V Gen2")
    );
}

#[test]
fn seal_release_excludes_enterprise_appliances_from_community_manifest() {
    let sbom = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#;
    let comm_tmp = tempfile::tempdir().expect("community tempdir");
    let comm_dir = comm_tmp.path().join("release");
    fs::create_dir(&comm_dir).expect("mkdir comm");
    fs::write(comm_dir.join("zetik.cdx.json"), sbom).expect("sbom");
    fs::write(
        comm_dir.join("zetik-os-community-1.2.0-x86_64.vhdx"),
        vec![0x51; 4096],
    )
    .expect("comm x86 vhdx");
    for leaked in [
        "zetik-os-enterprise-1.2.0-x86_64.ova",
        "zetik-os-enterprise-1.2.0-x86_64.qcow2",
        "zetik-os-enterprise-1.2.0-x86_64.vhdx",
        "zetik-os-enterprise-1.2.0-aarch64.vhdx",
        "zetik-os-enterprise-1.2.0-x86_64.img.zst",
        "zetik-os-1.2.0-x86_64.vhdx",
    ] {
        fs::write(comm_dir.join(leaked), vec![0x52; 1024]).expect("write leaked fixture");
    }
    fs::write(
        comm_dir.join("zetik-os-enterprise-1.2.0-x86_64.zos"),
        synthetic_zos("1.2.0", OsArch::X86_64, OsEdition::Enterprise),
    )
    .expect("write leaked zos fixture");
    let comm_manifest_out = comm_tmp.path().join("community-manifest.json");
    let comm_opts = ReleaseSealOptions {
        release_dir: comm_dir,
        version: "1.2.0".to_owned(),
        release_date: "2026-12-20".to_owned(),
        key_id: DEFAULT_COLD_ROOT_KEY_ID.to_owned(),
        channel: OsEdition::Community,
        url_prefix: "/releases/v1.2.0".to_owned(),
        manifest_out: Some(comm_manifest_out.clone()),
        manifest_template: None,
    };
    let comm_report = seal_release(&comm_opts, cold_root_key()).expect("seal community");
    assert_eq!(comm_report.manifest_artifact_count, 1);
    let comm_json: Value =
        serde_json::from_slice(&fs::read(&comm_manifest_out).expect("read comm manifest"))
            .expect("parse comm manifest");
    let comm_artifacts = comm_json["artifacts"].as_array().expect("comm artifacts");
    assert_eq!(comm_artifacts.len(), 1);
    assert_eq!(
        comm_artifacts[0]["fileName"],
        "zetik-os-community-1.2.0-x86_64.vhdx"
    );
    assert_eq!(comm_artifacts[0]["license"], "AGPL-3.0-only");
}

#[test]
fn seal_release_scopes_docs_archive_to_community_and_validates_semver() {
    let sbom = br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#;

    // 1. Community classifies only valid SemVer zetik-docs-<ver>.tar.gz.
    let comm_tmp = tempfile::tempdir().expect("comm docs tempdir");
    let comm_dir = comm_tmp.path().join("release");
    fs::create_dir(&comm_dir).expect("mkdir comm docs");
    fs::write(comm_dir.join("zetik.cdx.json"), sbom).expect("sbom");
    for name in [
        "zetik-docs-1.2.0.tar.gz",
        "zetik-docs-.tar.gz",
        "zetik-docs-latest.tar.gz",
        "zetik-docs-01.2.0.tar.gz",
        "zetik-docs-1.2.0-.tar.gz",
        "zetik-docs-1.2.0.zip",
    ] {
        fs::write(comm_dir.join(name), vec![0x61; 512]).expect("write docs fixture");
    }
    let comm_manifest_out = comm_tmp.path().join("comm-manifest.json");
    let comm_report = seal_release(
        &ReleaseSealOptions {
            release_dir: comm_dir,
            version: "1.2.0".to_owned(),
            release_date: "2026-12-20".to_owned(),
            key_id: DEFAULT_COLD_ROOT_KEY_ID.to_owned(),
            channel: OsEdition::Community,
            url_prefix: "/releases/v1.2.0".to_owned(),
            manifest_out: Some(comm_manifest_out.clone()),
            manifest_template: None,
        },
        cold_root_key(),
    )
    .expect("seal comm docs");
    assert_eq!(comm_report.manifest_artifact_count, 1);
    let comm_json: Value =
        serde_json::from_slice(&fs::read(&comm_manifest_out).expect("read comm manifest"))
            .expect("parse comm manifest");
    assert_eq!(comm_json["artifacts"][0]["category"], "documentation");
    assert_eq!(
        comm_json["artifacts"][0]["fileName"],
        "zetik-docs-1.2.0.tar.gz"
    );

    // 2. Enterprise channel excludes Community offline docs archive.
    let ent_tmp = tempfile::tempdir().expect("ent docs tempdir");
    let ent_dir = ent_tmp.path().join("release");
    fs::create_dir(&ent_dir).expect("mkdir ent docs");
    fs::write(ent_dir.join("zetik.cdx.json"), sbom).expect("sbom");
    fs::write(ent_dir.join("zetik-docs-1.2.0.tar.gz"), vec![0x62; 512]).expect("docs fixture");
    fs::write(
        ent_dir.join("zetik-os-enterprise-1.2.0-x86_64.vhdx"),
        vec![0x63; 512],
    )
    .expect("ent vhdx fixture");
    let ent_manifest_out = ent_tmp.path().join("ent-manifest.json");
    let ent_report = seal_release(
        &ReleaseSealOptions {
            release_dir: ent_dir,
            version: "1.2.0".to_owned(),
            release_date: "2026-12-20".to_owned(),
            key_id: DEFAULT_COLD_ROOT_KEY_ID.to_owned(),
            channel: OsEdition::Enterprise,
            url_prefix: "/releases/v1.2.0".to_owned(),
            manifest_out: Some(ent_manifest_out.clone()),
            manifest_template: None,
        },
        cold_root_key(),
    )
    .expect("seal ent docs");
    assert_eq!(ent_report.manifest_artifact_count, 1);
    let ent_json: Value =
        serde_json::from_slice(&fs::read(&ent_manifest_out).expect("read ent manifest"))
            .expect("parse ent manifest");
    assert_eq!(
        ent_json["artifacts"][0]["fileName"],
        "zetik-os-enterprise-1.2.0-x86_64.vhdx"
    );
}
