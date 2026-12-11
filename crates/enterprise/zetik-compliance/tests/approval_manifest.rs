//! Integration tests for canonical `ApprovalManifest` signing and verification.

// Rust guideline compliant 2026-12-10

use zetik_compliance::{
    APPROVAL_MANIFEST_VERSION, ApprovalDecision, ApprovalManifest, ApprovalTargetKind,
    ComplianceError, ReauthMethod, SignatureMeaning, SignedApprovalManifest,
};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, ContentHash, CryptoError, Domain, SuiteId,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<ApprovalManifest>();
    assert_send_sync::<SignedApprovalManifest>();
    assert_send_sync::<ComplianceError>();
    assert_send_sync::<ApprovalDecision>();
    assert_send_sync::<ApprovalTargetKind>();
    assert_send_sync::<ReauthMethod>();
    assert_send_sync::<SignatureMeaning>();
};

fn sample_manifest() -> ApprovalManifest {
    ApprovalManifest {
        manifest_version: APPROVAL_MANIFEST_VERSION,
        target_kind: ApprovalTargetKind::TemplateCommit,
        target_id: "tpl-42".to_owned(),
        commit_id: "commit-7".to_owned(),
        content_hash: ContentHash::from_bytes([0xAB; 64]),
        approver_id: "user-9".to_owned(),
        approver_subject: "oidc|qa-9".to_owned(),
        approver_display_name: "Dana QA".to_owned(),
        approver_role: "QUALITY_APPROVER".to_owned(),
        decision: ApprovalDecision::Approved,
        signature_meaning: SignatureMeaning::ApprovedForProduction,
        regulatory_reason: "Label artwork verified against spec".to_owned(),
        reauth_method: ReauthMethod::Oidc,
        reauth_proof_hash: ContentHash::from_bytes([0x01; 64]),
        key_id: "hub-ca-2026".to_owned(),
        signed_at_utc: "2026-12-10T09:30:00Z".to_owned(),
    }
}

#[expect(clippy::expect_used, reason = "integration test helper")]
fn signing_key(suite: SuiteId, seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("deterministic keygen")
}

#[test]
fn canonical_bytes_are_compact_sorted_key_json() {
    let expected = format!(
        concat!(
            "{{",
            "\"approver_display_name\":\"Dana QA\",",
            "\"approver_id\":\"user-9\",",
            "\"approver_role\":\"QUALITY_APPROVER\",",
            "\"approver_subject\":\"oidc|qa-9\",",
            "\"commit_id\":\"commit-7\",",
            "\"content_hash\":\"{content}\",",
            "\"decision\":\"APPROVED\",",
            "\"key_id\":\"hub-ca-2026\",",
            "\"manifest_version\":1,",
            "\"reauth_method\":\"OIDC\",",
            "\"reauth_proof_hash\":\"{proof}\",",
            "\"regulatory_reason\":\"Label artwork verified against spec\",",
            "\"signature_meaning\":\"APPROVED_FOR_PRODUCTION\",",
            "\"signed_at_utc\":\"2026-12-10T09:30:00Z\",",
            "\"target_id\":\"tpl-42\",",
            "\"target_kind\":\"TEMPLATE_COMMIT\"",
            "}}"
        ),
        content = "ab".repeat(64),
        proof = "01".repeat(64),
    );

    let bytes = sample_manifest()
        .to_canonical_bytes()
        .expect("valid manifest serializes");
    assert_eq!(String::from_utf8(bytes).expect("utf-8"), expected);
}

#[test]
fn canonical_bytes_round_trip_to_an_identical_manifest() {
    let mut manifest = sample_manifest();
    manifest.target_kind = ApprovalTargetKind::FragmentCommit;
    manifest.decision = ApprovalDecision::Rejected;
    manifest.signature_meaning = SignatureMeaning::RejectedQa;
    manifest.reauth_method = ReauthMethod::LocalCompliance;

    let bytes = manifest.to_canonical_bytes().expect("serialize");
    let parsed = ApprovalManifest::from_canonical_bytes(&bytes).expect("parse");
    assert_eq!(parsed, manifest);
    assert_eq!(parsed.to_canonical_bytes().expect("re-serialize"), bytes);
}

#[test]
fn non_canonical_encodings_are_rejected() {
    let bytes = sample_manifest().to_canonical_bytes().expect("serialize");
    let text = String::from_utf8(bytes).expect("utf-8");

    let spaced = text.replacen("\"decision\":", "\"decision\": ", 1);
    let reordered = text.replacen(
        "{\"approver_display_name\":\"Dana QA\",\"approver_id\":\"user-9\",",
        "{\"approver_id\":\"user-9\",\"approver_display_name\":\"Dana QA\",",
        1,
    );
    let upper_hex = text.replacen(&"ab".repeat(64), &"AB".repeat(64), 1);
    let extra_field = text.replacen('{', "{\"aaa\":1,", 1);

    for candidate in [spaced, reordered, upper_hex, extra_field] {
        assert_ne!(candidate, text);
        assert!(
            ApprovalManifest::from_canonical_bytes(candidate.as_bytes()).is_err(),
            "accepted non-canonical manifest: {candidate}"
        );
    }
}

#[test]
fn invalid_field_values_are_rejected_before_signing() {
    let key = signing_key(SuiteId::Ed25519MlDsa65, 0x11);
    let mut cases = Vec::new();

    let mut short_reason = sample_manifest();
    short_reason.regulatory_reason = "  too short ".to_owned();
    cases.push(short_reason);

    let mut empty_target = sample_manifest();
    empty_target.target_id = String::new();
    cases.push(empty_target);

    let mut local_time = sample_manifest();
    local_time.signed_at_utc = "2026-12-10T09:30:00+01:00".to_owned();
    cases.push(local_time);

    let mut future_version = sample_manifest();
    future_version.manifest_version = 2;
    cases.push(future_version);

    for manifest in cases {
        assert!(matches!(
            manifest.sign(&key),
            Err(ComplianceError::InvalidManifest(_))
        ));
    }
}

#[test]
fn manifests_are_only_signed_with_ml_dsa_composite_suites() {
    let slh_key = signing_key(SuiteId::Ed25519SlhDsaSha2_256s, 0x12);
    assert_eq!(
        sample_manifest().sign(&slh_key).err(),
        Some(ComplianceError::UnsupportedSuite(
            SuiteId::Ed25519SlhDsaSha2_256s
        ))
    );
}

#[expect(clippy::expect_used, reason = "integration test helper")]
fn assert_suite_signs_verifies_and_rejects_tampering(suite: SuiteId, seed_byte: u8) {
    let key = signing_key(suite, seed_byte);
    let verifying_key = key.verifying_key();
    let manifest = sample_manifest();

    let signed = manifest.sign(&key).expect("sign");
    assert_eq!(signed.signature().suite(), suite);
    assert_eq!(
        signed.manifest_bytes(),
        manifest.to_canonical_bytes().expect("serialize").as_slice()
    );
    assert_eq!(
        signed.verify(&verifying_key).expect("verify"),
        manifest,
        "verification returns the signed manifest"
    );

    // Signing is deterministic for identical key and manifest.
    let again = manifest.sign(&key).expect("sign again");
    assert_eq!(again.signature().to_bytes(), signed.signature().to_bytes());

    // Signature wire bytes: [suite][Ed25519 64 B][ML-DSA].
    let sig_bytes = signed.signature().to_bytes();
    for (label, index, mask) in [("classical", 1 + 20, 0x01_u8), ("pq", 1 + 64 + 100, 0x80)] {
        let mut tampered = sig_bytes.clone();
        tampered[index] ^= mask;
        let sig = CompositeSignature::from_bytes(&tampered).expect("length unchanged");
        let forged = SignedApprovalManifest::from_parts(signed.manifest_bytes().to_vec(), sig);
        assert_eq!(
            forged.verify(&verifying_key),
            Err(ComplianceError::Crypto(CryptoError::VerificationFailed)),
            "{label} signature bit flip must fail"
        );
    }

    // The manifest is signed under TemplateApproval, never under another domain.
    let wrong_domain = key
        .sign(Domain::ComplianceReport, signed.manifest_bytes())
        .expect("sign other domain");
    let replayed =
        SignedApprovalManifest::from_parts(signed.manifest_bytes().to_vec(), wrong_domain);
    assert_eq!(
        replayed.verify(&verifying_key),
        Err(ComplianceError::Crypto(CryptoError::VerificationFailed))
    );
}

#[test]
fn ed25519_ml_dsa_65_signs_verifies_and_rejects_signature_tampering() {
    assert_suite_signs_verifies_and_rejects_tampering(SuiteId::Ed25519MlDsa65, 0x21);
}

#[test]
fn ed25519_ml_dsa_87_signs_verifies_and_rejects_signature_tampering() {
    assert_suite_signs_verifies_and_rejects_tampering(SuiteId::Ed25519MlDsa87, 0x22);
}

type Mutation = fn(&mut ApprovalManifest);

#[test]
fn tampering_any_manifest_field_breaks_verification() {
    let key = signing_key(SuiteId::Ed25519MlDsa65, 0x33);
    let verifying_key = key.verifying_key();
    let original = sample_manifest();
    let signed = original.sign(&key).expect("sign");

    let mutations: Vec<(&str, Mutation)> = vec![
        ("target_kind", |m| {
            m.target_kind = ApprovalTargetKind::FragmentCommit;
        }),
        ("target_id", |m| m.target_id.push('x')),
        ("commit_id", |m| m.commit_id = "commit-8".to_owned()),
        ("content_hash", |m| {
            let mut bytes = m.content_hash.into_bytes();
            bytes[63] ^= 0x01;
            m.content_hash = ContentHash::from_bytes(bytes);
        }),
        ("approver_id", |m| m.approver_id = "user-8".to_owned()),
        ("approver_subject", |m| m.approver_subject.push('x')),
        ("approver_display_name", |m| {
            m.approver_display_name = "Dana QB".to_owned();
        }),
        ("approver_role", |m| {
            m.approver_role = "SITE_ADMIN".to_owned();
        }),
        ("decision", |m| m.decision = ApprovalDecision::Revoked),
        ("signature_meaning", |m| {
            m.signature_meaning = SignatureMeaning::RetiredObsolete;
        }),
        ("regulatory_reason", |m| m.regulatory_reason.push('.')),
        ("reauth_method", |m| m.reauth_method = ReauthMethod::Saml),
        ("reauth_proof_hash", |m| {
            let mut bytes = m.reauth_proof_hash.into_bytes();
            bytes[0] ^= 0x80;
            m.reauth_proof_hash = ContentHash::from_bytes(bytes);
        }),
        ("key_id", |m| m.key_id = "hub-ca-2027".to_owned()),
        ("signed_at_utc", |m| {
            m.signed_at_utc = "2026-12-10T09:30:01Z".to_owned();
        }),
    ];

    for (field, mutate) in mutations {
        let mut tampered = original.clone();
        mutate(&mut tampered);
        assert_ne!(
            tampered, original,
            "{field} mutation must change the manifest"
        );
        let bytes = tampered.to_canonical_bytes().expect("serialize tampered");
        let forged = SignedApprovalManifest::from_parts(bytes, signed.signature().clone());
        assert_eq!(
            forged.verify(&verifying_key),
            Err(ComplianceError::Crypto(CryptoError::VerificationFailed)),
            "tampered {field} must fail verification"
        );
    }
}

#[test]
fn single_bit_flip_in_manifest_bytes_never_verifies() {
    let key = signing_key(SuiteId::Ed25519MlDsa65, 0x44);
    let verifying_key = key.verifying_key();
    let signed = sample_manifest().sign(&key).expect("sign");
    let bytes = signed.manifest_bytes().to_vec();

    // One flip per 16-byte stride keeps runtime bounded while touching every field.
    for index in (0..bytes.len()).step_by(16) {
        let mut tampered = bytes.clone();
        tampered[index] ^= 0x01;
        let forged = SignedApprovalManifest::from_parts(tampered, signed.signature().clone());
        assert!(
            forged.verify(&verifying_key).is_err(),
            "bit flip at {index} verified"
        );
    }
}
