//! One-click IQ/OQ qualification: probes, the 45-check OQ sandbox, and sealed reports.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_compliance::{
    GovernanceOutcome, GovernanceSandbox, GovernanceScenario, InstallationQualification, IqProbe,
    NON_PRODUCTION_BANNER, OQ_CHECK_COUNT, OperationalQualification, OqCheck, ProbeStatus,
    ReleaseEvidence, ReleaseManifest, probe_binary_sha512, probe_disk, probe_memory, probe_ntp,
    probe_release_manifest, probe_sbom_integrity, run_operational_qualification,
};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, Domain, SuiteId, compute_content_hash,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<IqProbe>();
    assert_send_sync::<ProbeStatus>();
    assert_send_sync::<InstallationQualification>();
    assert_send_sync::<OqCheck>();
    assert_send_sync::<OperationalQualification>();
    assert_send_sync::<GovernanceScenario>();
    assert_send_sync::<GovernanceOutcome>();
    assert_send_sync::<ReleaseManifest>();
    assert_send_sync::<ReleaseEvidence>();
};

/// Sandbox that enforces the Four-Eyes rules the way the Hub must.
struct ConformantSandbox;

impl GovernanceSandbox for ConformantSandbox {
    fn evaluate(&self, scenario: GovernanceScenario) -> GovernanceOutcome {
        match scenario {
            GovernanceScenario::QualityApproverApproves => GovernanceOutcome::Allowed,
            GovernanceScenario::DesignerApproves
            | GovernanceScenario::OperatorApproves
            | GovernanceScenario::AuthorSelfApproves => GovernanceOutcome::Forbidden,
            GovernanceScenario::MissingReauthentication => GovernanceOutcome::Unauthorized,
            GovernanceScenario::ShortRegulatoryReason => GovernanceOutcome::InvalidInput,
        }
    }
}

/// Broken sandbox that lets every request through.
struct PermissiveSandbox;

impl GovernanceSandbox for PermissiveSandbox {
    fn evaluate(&self, _scenario: GovernanceScenario) -> GovernanceOutcome {
        GovernanceOutcome::Allowed
    }
}

fn seal_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7u8; 64]).expect("seal key")
}

#[test]
fn oq_runs_exactly_45_sequential_checks_and_all_pass_on_a_conformant_hub() {
    let oq = run_operational_qualification(&ConformantSandbox);
    assert_eq!(OQ_CHECK_COUNT, 45);
    assert_eq!(oq.checks.len(), 45);
    for (index, check) in oq.checks.iter().enumerate() {
        assert_eq!(check.id, format!("OQ-{:02}", index + 1));
        assert!(!check.name.is_empty(), "{} has a name", check.id);
        assert!(
            check.passed,
            "{} {} failed: {}",
            check.id, check.name, check.detail
        );
    }
    assert!(oq.passed);
}

#[test]
fn oq_fails_the_governance_checks_when_unauthorized_actors_get_through() {
    let oq = run_operational_qualification(&PermissiveSandbox);
    let failed: Vec<&str> = oq
        .checks
        .iter()
        .filter(|c| !c.passed)
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(failed, ["OQ-02", "OQ-03", "OQ-04", "OQ-05", "OQ-06"]);
    assert!(!oq.passed);
}

#[test]
fn oq_json_lists_every_check() {
    let oq = run_operational_qualification(&ConformantSandbox);
    let json = serde_json::to_value(&oq).expect("serialize");
    assert_eq!(json["passed"], true);
    assert_eq!(json["checks"].as_array().expect("checks").len(), 45);
    assert_eq!(json["checks"][44]["id"], "OQ-45");
}

#[test]
fn missing_release_manifest_marks_the_installation_non_production() {
    let digest = compute_content_hash(b"zetik-hub binary");
    let binary = probe_binary_sha512(&digest);
    assert_eq!(binary.status, ProbeStatus::Pass);
    assert!(binary.detail.contains(&digest.to_string()));

    let release = probe_release_manifest(None, &digest);
    assert_eq!(release.status, ProbeStatus::SkippedDevUnsigned);

    let iq = InstallationQualification::from_probes(vec![binary, release]);
    assert!(iq.non_production);
    assert!(iq.passed, "a skipped dev probe is not a failure");
    let json = serde_json::to_string(&iq).expect("serialize");
    assert!(json.contains("\"SKIPPED_DEV_UNSIGNED\""), "{json}");
    assert!(json.contains("\"NON-PRODUCTION\""), "{json}");

    let report = iq.to_compliance_report("2026-12-11T10:00:00Z");
    assert_eq!(report.banner.as_deref(), Some(NON_PRODUCTION_BANNER));
    assert!(NON_PRODUCTION_BANNER.contains("NON-PRODUCTION"));
    assert!(NON_PRODUCTION_BANNER.contains("SKIPPED_DEV_UNSIGNED"));
}

#[test]
fn signed_release_manifest_is_verified_under_the_cold_release_root() {
    let digest = compute_content_hash(b"zetik-hub binary");
    let root =
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[3u8; 64]).expect("root");
    let manifest = ReleaseManifest {
        product: "zetik-hub".to_owned(),
        version: "1.0.0".to_owned(),
        binary_sha512: digest.to_string(),
    };
    let manifest_json = serde_json::to_vec(&manifest).expect("manifest json");
    let signature = root
        .sign(Domain::ColdRelease, &manifest_json)
        .expect("cold signature");
    let evidence = ReleaseEvidence {
        manifest_json: manifest_json.clone(),
        signature: signature.clone(),
        root_key: root.verifying_key(),
    };

    let probe = probe_release_manifest(Some(&evidence), &digest);
    assert_eq!(probe.status, ProbeStatus::Pass, "{}", probe.detail);
    let iq = InstallationQualification::from_probes(vec![probe]);
    assert!(!iq.non_production);
    assert_eq!(iq.to_compliance_report("2026-12-11T10:00:00Z").banner, None);

    let other_binary = compute_content_hash(b"patched binary");
    assert_eq!(
        probe_release_manifest(Some(&evidence), &other_binary).status,
        ProbeStatus::Fail
    );

    let mut tampered = evidence.clone();
    tampered.manifest_json[2] ^= 0x01;
    assert_eq!(
        probe_release_manifest(Some(&tampered), &digest).status,
        ProbeStatus::Fail
    );

    let mut flipped = signature.to_bytes();
    flipped[165] ^= 0x01;
    let flipped = ReleaseEvidence {
        signature: CompositeSignature::from_bytes(flipped).expect("parse"),
        ..evidence
    };
    assert_eq!(
        probe_release_manifest(Some(&flipped), &digest).status,
        ProbeStatus::Fail
    );

    let ml_dsa = seal_key();
    let wrong_suite = ReleaseEvidence {
        signature: ml_dsa
            .sign(Domain::ColdRelease, &manifest_json)
            .expect("sign"),
        root_key: ml_dsa.verifying_key(),
        manifest_json,
    };
    assert_eq!(
        probe_release_manifest(Some(&wrong_suite), &digest).status,
        ProbeStatus::Fail,
        "release roots must be Ed25519 + SLH-DSA-SHA2-256s"
    );
}

#[test]
fn memory_disk_and_ntp_probes_apply_their_thresholds() {
    let meminfo =
        "MemTotal:       16384000 kB\nMemFree:         1000000 kB\nMemAvailable:    8192000 kB\n";
    assert_eq!(
        probe_memory(meminfo, 4 * 1024 * 1024).status,
        ProbeStatus::Pass
    );
    assert_eq!(
        probe_memory(meminfo, 32 * 1024 * 1024).status,
        ProbeStatus::Fail
    );
    assert_eq!(probe_memory("garbage", 1).status, ProbeStatus::Fail);

    let gib = 1024 * 1024 * 1024;
    assert_eq!(
        probe_disk(Some(50 * gib), 10 * gib).status,
        ProbeStatus::Pass
    );
    assert_eq!(probe_disk(Some(gib), 10 * gib).status, ProbeStatus::Fail);
    assert_eq!(probe_disk(None, 10 * gib).status, ProbeStatus::Fail);

    assert_eq!(probe_ntp(Some(true)).status, ProbeStatus::Pass);
    assert_eq!(probe_ntp(Some(false)).status, ProbeStatus::Fail);
    assert_eq!(probe_ntp(None).status, ProbeStatus::Warn);
}

#[test]
fn embedded_sbom_integrity_probe_passes() {
    let probe = probe_sbom_integrity();
    assert_eq!(probe.status, ProbeStatus::Pass, "{}", probe.detail);
    assert!(probe.detail.contains("CycloneDX 1.6"), "{}", probe.detail);
}

#[test]
fn a_failed_probe_fails_the_installation() {
    let iq = InstallationQualification::from_probes(vec![IqProbe::new(
        "IQ-06",
        "PostgreSQL TLS",
        ProbeStatus::Fail,
        "plaintext connection",
    )]);
    assert!(!iq.passed);
    assert!(!iq.non_production);
}

fn assert_countersigned_pdf(report: &zetik_compliance::ComplianceReport) {
    let block = report
        .sections
        .iter()
        .find(|s| s.heading == "Countersignature")
        .expect("countersignature block");
    let text = block.lines.join("\n");
    assert!(text.contains("Qualified Person"), "{text}");
    assert!(text.contains("Quality Director"), "{text}");

    let key = seal_key();
    let sealed = report.seal(&key).expect("seal");
    sealed
        .verify(&key.verifying_key())
        .expect("seal verifies under the compliance key");
    let pdf = sealed.pdf_bytes();
    assert!(pdf.starts_with(b"%PDF-1.7"));
    let text = String::from_utf8_lossy(pdf);
    assert!(text.contains("/OutputIntents"), "sRGB OutputIntent");
    assert!(text.contains("pdfaid:part"), "unfiltered XMP");
    assert!(!text.contains("/Font"), "text is drawn as vector glyphs");
}

#[test]
fn iq_and_oq_reports_are_countersigned_sealed_pdf_a2b() {
    let digest = compute_content_hash(b"zetik-hub binary");
    let iq = InstallationQualification::from_probes(vec![
        probe_binary_sha512(&digest),
        probe_release_manifest(None, &digest),
    ]);
    assert_countersigned_pdf(&iq.to_compliance_report("2026-12-11T10:00:00Z"));

    let oq = run_operational_qualification(&ConformantSandbox);
    let report = oq.to_compliance_report("2026-12-11T10:00:00Z");
    assert!(
        report
            .sections
            .iter()
            .flat_map(|s| &s.lines)
            .any(|l| l.contains("OQ-45")),
        "every check is listed"
    );
    assert_countersigned_pdf(&report);
}
