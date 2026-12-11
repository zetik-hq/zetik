//! The Air-Gap SBOM catalog embedded in the binary at build time.

use std::collections::BTreeSet;
use std::path::PathBuf;

use zetik_compliance::{
    ComplianceError, ComponentClassification, EMBEDDED_SBOM, Ecosystem, HashAlgorithm,
    LockedPackage, SbomCatalog, SbomComponent, embedded_sbom, parse_cargo_lock, parse_pnpm_lock,
    sign_sbom, verify_sbom,
};
use zetik_crypto::{CompositeSigningKey, SuiteId, compute_content_hash};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<SbomCatalog>();
    assert_send_sync::<SbomComponent>();
};

const REGENERATE: &str = "regenerate it with `bash scripts/generate-sbom.sh`";

#[expect(clippy::expect_used, reason = "test helper")]
fn catalog() -> SbomCatalog {
    embedded_sbom().expect("embedded SBOM loads")
}

#[expect(clippy::expect_used, reason = "test helper")]
fn repo_file(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(relative);
    std::fs::read_to_string(&path).expect("repository lockfile")
}

#[test]
fn embedded_sbom_is_canonical_cyclonedx_1_6() {
    let catalog = catalog();
    assert_eq!(catalog.spec_version(), "1.6");
    assert_eq!(catalog.product_name(), "zetik");
    assert_eq!(catalog.json_bytes(), EMBEDDED_SBOM);
    assert_eq!(&catalog.sha512(), &compute_content_hash(EMBEDDED_SBOM));
}

#[test]
fn embedded_sbom_lists_rust_and_frontend_components_with_classification() {
    let catalog = catalog();
    let compliance = catalog
        .components()
        .iter()
        .find(|c| c.ecosystem == Ecosystem::Cargo && c.name == "zetik-compliance")
        .expect("zetik-compliance is listed");
    assert_eq!(
        compliance.classification,
        ComponentClassification::Commercial
    );
    assert_eq!(
        compliance.license.as_deref(),
        Some("LicenseRef-Zetik-Commercial")
    );
    let ir = catalog
        .components()
        .iter()
        .find(|c| c.ecosystem == Ecosystem::Cargo && c.name == "zetik-ir")
        .expect("zetik-ir is listed");
    assert_eq!(ir.classification, ComponentClassification::Agpl3Only);
    let hub_ui = catalog
        .components()
        .iter()
        .find(|c| c.ecosystem == Ecosystem::Npm && c.name == "@zetik/hub-ui")
        .expect("@zetik/hub-ui is listed");
    assert_eq!(hub_ui.classification, ComponentClassification::Agpl3Only);
    assert!(
        catalog
            .components()
            .iter()
            .any(|c| c.ecosystem == Ecosystem::Npm
                && c.classification == ComponentClassification::ThirdParty)
    );
}

#[test]
fn every_rust_component_carries_an_spdx_license() {
    let catalog = catalog();
    let missing: Vec<&str> = catalog
        .components()
        .iter()
        .filter(|c| c.ecosystem == Ecosystem::Cargo && c.license.is_none())
        .map(|c| c.purl.as_str())
        .collect();
    assert!(missing.is_empty(), "no license for {missing:?}");
}

#[test]
fn embedded_sbom_matches_the_repository_lockfiles() {
    let mut expected: BTreeSet<String> = parse_cargo_lock(&repo_file("Cargo.lock"))
        .expect("Cargo.lock")
        .iter()
        .map(LockedPackage::purl)
        .collect();
    expected.extend(
        parse_pnpm_lock(&repo_file("pnpm-lock.yaml"))
            .expect("pnpm-lock.yaml")
            .iter()
            .map(LockedPackage::purl),
    );
    let catalog = catalog();
    // First-party npm workspace packages are not pinned in the `packages:` section.
    let listed: BTreeSet<String> = catalog
        .components()
        .iter()
        .filter(|c| {
            c.ecosystem == Ecosystem::Cargo
                || c.classification == ComponentClassification::ThirdParty
        })
        .map(|c| c.purl.clone())
        .collect();
    let missing: Vec<_> = expected.difference(&listed).collect();
    let stale: Vec<_> = listed.difference(&expected).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "embedded SBOM is out of date ({REGENERATE}): missing {missing:?}, stale {stale:?}"
    );
}

#[test]
fn embedded_sbom_records_lockfile_hashes() {
    let catalog = catalog();
    let serde = catalog
        .components()
        .iter()
        .find(|c| c.ecosystem == Ecosystem::Cargo && c.name == "serde")
        .expect("serde is listed");
    assert_eq!(serde.hashes.len(), 1);
    assert_eq!(serde.hashes[0].algorithm, HashAlgorithm::Sha256);
    assert_eq!(serde.hashes[0].hex.len(), 64);
    assert!(serde.purl.starts_with("pkg:cargo/serde@"));
}

#[test]
fn embedded_sbom_signs_and_verifies_as_a_release_artifact() {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa87, &[3; 64]).expect("keygen");
    let catalog = catalog();
    let envelope = sign_sbom(catalog.json_bytes(), &key).expect("sign");
    assert_eq!(envelope.sbom_sha512(), &catalog.sha512());
    let verification = verify_sbom(
        catalog.json_bytes(),
        &envelope.to_bytes(),
        &key.verifying_key(),
    );
    assert!(verification.is_valid(), "{verification:?}");
}

#[test]
fn catalog_rejects_another_spec_version() {
    let text = std::str::from_utf8(EMBEDDED_SBOM).expect("UTF-8");
    let older = text.replacen(r#""specVersion":"1.6""#, r#""specVersion":"1.5""#, 1);
    let err = SbomCatalog::parse(older.into_bytes()).expect_err("1.5 is refused");
    assert!(matches!(err, ComplianceError::InvalidSbom(_)), "{err:?}");
}

#[test]
fn catalog_rejects_non_canonical_json() {
    let value: serde_json::Value = serde_json::from_slice(EMBEDDED_SBOM).expect("JSON");
    let pretty = serde_json::to_vec_pretty(&value).expect("pretty");
    let err = SbomCatalog::parse(pretty).expect_err("pretty JSON is refused");
    assert!(matches!(err, ComplianceError::InvalidSbom(_)), "{err:?}");
}

#[test]
fn catalog_rejects_a_component_without_classification() {
    let text = std::str::from_utf8(EMBEDDED_SBOM).expect("UTF-8");
    let broken = text.replacen("zetik:classification", "zetik:classificatio", 1);
    let err = SbomCatalog::parse(broken.into_bytes()).expect_err("missing classification");
    assert!(matches!(err, ComplianceError::InvalidSbom(_)), "{err:?}");
}
