//! Operational Qualification: 45 deterministic checks run in an in-memory sandbox.
//!
//! Every check builds its own fixtures in memory. Nothing touches a database, the
//! network, or the filesystem, so running the OQ never changes production data.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use serde::Serialize;
use zetik_backends::{BackendError, BackendTarget, BicolorMode, PrintJobConfig, compile};
use zetik_crypto::{
    AuditChainEntry, AuditHash, CompositeSignature, CompositeSigningKey, ContentHash, CryptoError,
    Domain, SuiteId, compute_audit_entry_hash, compute_content_hash, verify_audit_chain,
};
use zetik_expr::EvalContext;
use zetik_gs1::{Gs1Error, compute_mod10_check_digit, validate_element_with_reference_year};
use zetik_ir::{
    AllergenEmphasis, Canvas, DocumentId, IncoFormatterConfig, InkChannel, IrVersion,
    LabelDocument, Layer, MediaType, Orientation, RichTextLayer, ShapeBoxLayer, TextAlign,
    ValidationCode, ValidationProfile,
};
use zetik_render::{EmptyAssetResolver, ThermalHeadProfile, prepare_label, rasterize};

use crate::qualification::countersignature_section;
use crate::qualification::iq::verdict;
use crate::report::{ComplianceReport, ReportSection, SealedComplianceReport};
use crate::{
    ApprovalDecision, ApprovalManifest, ApprovalTargetKind, ClassifiedHazard, GhsEngine,
    GhsPictogram, GhsPictogramGrid, ReauthMethod, SdsInput, SignalWord, SignatureMeaning,
    SignedApprovalManifest,
};

/// Number of checks every OQ run executes.
pub const OQ_CHECK_COUNT: usize = 45;

/// Reference year used to resolve two-digit GS1 dates deterministically.
const GS1_REFERENCE_YEAR: i32 = 2026;

/// Byte inside the `Ed25519` half of a composite signature.
const ED25519_SIGNATURE_BYTE: usize = 21;
/// Byte inside the post-quantum half of a composite signature.
const PQ_SIGNATURE_BYTE: usize = 165;

/// Four-Eyes request the OQ submits to the governance sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceScenario {
    /// A Quality Approver, distinct from the author, approves with fresh reauthentication.
    QualityApproverApproves,
    /// A Designer tries to approve a revision.
    DesignerApproves,
    /// An Operator tries to approve a revision.
    OperatorApproves,
    /// The author of the revision tries to approve it.
    AuthorSelfApproves,
    /// A Quality Approver approves without step-up reauthentication.
    MissingReauthentication,
    /// A Quality Approver approves with a regulatory reason below the minimum length.
    ShortRegulatoryReason,
}

/// Decision the governance sandbox returns for a [`GovernanceScenario`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GovernanceOutcome {
    /// The transition was accepted.
    Allowed,
    /// RBAC or separation of duties refused the actor.
    Forbidden,
    /// Step-up reauthentication is missing or stale.
    Unauthorized,
    /// The request payload broke a validation rule.
    InvalidInput,
}

/// In-memory Four-Eyes engine the OQ drives, with no database behind it.
pub trait GovernanceSandbox: Send + Sync {
    /// Evaluates one approval scenario.
    fn evaluate(&self, scenario: GovernanceScenario) -> GovernanceOutcome;
}

/// One OQ check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OqCheck {
    /// Stable check identifier, `OQ-01` to `OQ-45`.
    pub id: String,
    /// Human-readable check name.
    pub name: String,
    /// `true` when the system behaved as required.
    pub passed: bool,
    /// Observed evidence backing the verdict.
    pub detail: String,
}

/// Operational Qualification result over every check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OperationalQualification {
    /// Checks in execution order.
    pub checks: Vec<OqCheck>,
    /// `true` when every check passed.
    pub passed: bool,
}

impl OperationalQualification {
    /// Lays the OQ out as a report with a countersignature block.
    ///
    /// `generated_at_utc` is the RFC 3339 run timestamp printed in the summary.
    #[must_use]
    pub fn to_compliance_report(&self, generated_at_utc: &str) -> ComplianceReport {
        let failed = self.checks.iter().filter(|c| !c.passed).count();
        let summary = vec![
            format!("Generated at (UTC): {generated_at_utc}"),
            format!(
                "Checks: {} run, {} passed, {failed} failed",
                self.checks.len(),
                self.checks.len().saturating_sub(failed)
            ),
            "Sandbox: in-memory fixtures; production data is never read or written.".to_owned(),
            format!("Verdict: {}", verdict(self.passed)),
        ];
        let checks = self
            .checks
            .iter()
            .map(|c| format!("{} {} [{}]: {}", c.id, c.name, verdict(c.passed), c.detail))
            .collect();
        ComplianceReport {
            title: "Operational Qualification (OQ) Report".to_owned(),
            banner: None,
            sections: vec![
                ReportSection {
                    heading: "Summary".to_owned(),
                    lines: summary,
                },
                ReportSection {
                    heading: "Checks".to_owned(),
                    lines: checks,
                },
                countersignature_section(),
            ],
        }
    }
}

type CheckResult = Result<String, String>;

/// Collects checks and numbers them in execution order.
struct Runner {
    checks: Vec<OqCheck>,
}

impl Runner {
    fn record(&mut self, name: &str, result: CheckResult) {
        let id = format!("OQ-{:02}", self.checks.len().saturating_add(1));
        let (passed, detail) = match result {
            Ok(detail) => (true, detail),
            Err(detail) => (false, detail),
        };
        self.checks.push(OqCheck {
            id,
            name: name.to_owned(),
            passed,
            detail: sanitize(&detail),
        });
    }
}

/// Keeps report lines free of control characters.
fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Runs the 45 OQ checks sequentially against in-memory fixtures.
#[must_use]
pub fn run_operational_qualification(sandbox: &dyn GovernanceSandbox) -> OperationalQualification {
    let mut runner = Runner {
        checks: Vec::with_capacity(OQ_CHECK_COUNT),
    };
    governance_checks(&mut runner, sandbox);
    signature_checks(&mut runner);
    ledger_checks(&mut runner);
    report_checks(&mut runner);
    gs1_checks(&mut runner);
    inco_checks(&mut runner);
    ghs_checks(&mut runner);
    raster_checks(&mut runner);
    let passed = runner.checks.len() == OQ_CHECK_COUNT && runner.checks.iter().all(|c| c.passed);
    OperationalQualification {
        checks: runner.checks,
        passed,
    }
}

// ---------------------------------------------------------------------------
// OQ-01..OQ-06: RBAC and Four-Eyes blocking.
// ---------------------------------------------------------------------------

fn governance_checks(runner: &mut Runner, sandbox: &dyn GovernanceSandbox) {
    let cases = [
        (
            "Quality Approver approval accepted",
            GovernanceScenario::QualityApproverApproves,
            GovernanceOutcome::Allowed,
        ),
        (
            "Designer approval blocked (RBAC)",
            GovernanceScenario::DesignerApproves,
            GovernanceOutcome::Forbidden,
        ),
        (
            "Operator approval blocked (RBAC)",
            GovernanceScenario::OperatorApproves,
            GovernanceOutcome::Forbidden,
        ),
        (
            "Author self-approval blocked (Four-Eyes)",
            GovernanceScenario::AuthorSelfApproves,
            GovernanceOutcome::Forbidden,
        ),
        (
            "Approval without step-up reauthentication blocked",
            GovernanceScenario::MissingReauthentication,
            GovernanceOutcome::Unauthorized,
        ),
        (
            "Approval with short regulatory reason blocked",
            GovernanceScenario::ShortRegulatoryReason,
            GovernanceOutcome::InvalidInput,
        ),
    ];
    for (name, scenario, expected) in cases {
        let observed = sandbox.evaluate(scenario);
        let result = if observed == expected {
            Ok(format!("{scenario:?} -> {observed:?}"))
        } else {
            Err(format!(
                "{scenario:?} -> {observed:?}, expected {expected:?}"
            ))
        };
        runner.record(name, result);
    }
}

// ---------------------------------------------------------------------------
// OQ-07..OQ-14: PQC manifest signatures and commit content hashes.
// ---------------------------------------------------------------------------

fn sandbox_key(fill: u8) -> Result<CompositeSigningKey, String> {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[fill; 64])
        .map_err(|err| format!("sandbox key derivation failed: {err}"))
}

const SANDBOX_COMMIT: &[u8] = br#"{"ir_version":"1.0","layers":[],"oq":"sandbox commit"}"#;

fn sandbox_manifest() -> ApprovalManifest {
    ApprovalManifest {
        manifest_version: crate::APPROVAL_MANIFEST_VERSION,
        target_kind: ApprovalTargetKind::TemplateCommit,
        target_id: "oq-template".to_owned(),
        commit_id: "oq-commit-1".to_owned(),
        content_hash: compute_content_hash(SANDBOX_COMMIT),
        approver_id: "oq-quality-approver".to_owned(),
        approver_subject: "oq|quality-approver".to_owned(),
        approver_display_name: "OQ Quality Approver".to_owned(),
        approver_role: "QualityApprover".to_owned(),
        decision: ApprovalDecision::Approved,
        signature_meaning: SignatureMeaning::ApprovedForProduction,
        regulatory_reason: "Operational qualification sandbox approval".to_owned(),
        reauth_method: ReauthMethod::LocalCompliance,
        reauth_proof_hash: compute_content_hash(b"oq reauth proof"),
        key_id: "oq-sandbox-key".to_owned(),
        signed_at_utc: "2026-01-01T00:00:00Z".to_owned(),
    }
}

fn flip_signature_byte(
    signature: &CompositeSignature,
    index: usize,
) -> Result<CompositeSignature, String> {
    let mut bytes = signature.to_bytes();
    let byte = bytes
        .get_mut(index)
        .ok_or_else(|| format!("signature shorter than {index} bytes"))?;
    *byte ^= 0x01;
    CompositeSignature::from_bytes(bytes).map_err(|err| format!("signature reparse failed: {err}"))
}

fn expect_rejected(signed: &SignedApprovalManifest, key: &CompositeSigningKey) -> CheckResult {
    match signed.verify(&key.verifying_key()) {
        Ok(_) => Err("tampered manifest was accepted".to_owned()),
        Err(err) => Ok(format!("rejected: {err}")),
    }
}

fn signature_checks(runner: &mut Runner) {
    let fixture = sandbox_key(0x51).and_then(|key| {
        sandbox_manifest()
            .sign(&key)
            .map(|signed| (key, signed))
            .map_err(|err| format!("manifest signing failed: {err}"))
    });
    let signed_check =
        |check: &dyn Fn(&CompositeSigningKey, &SignedApprovalManifest) -> CheckResult| {
            fixture
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|(key, signed)| check(key, signed))
        };

    runner.record(
        "Approval manifest PQC signature verifies",
        signed_check(&|key, signed| {
            signed
                .verify(&key.verifying_key())
                .map(|manifest| format!("verified {} under TemplateApproval", manifest.commit_id))
                .map_err(|err| format!("valid manifest rejected: {err}"))
        }),
    );
    runner.record(
        "1-byte manifest tamper rejected",
        signed_check(&|key, signed| {
            let mut bytes = signed.manifest_bytes().to_vec();
            if let Some(byte) = bytes.get_mut(10) {
                *byte ^= 0x01;
            }
            let tampered = SignedApprovalManifest::from_parts(bytes, signed.signature().clone());
            expect_rejected(&tampered, key)
        }),
    );
    runner.record(
        "1-bit flip in the Ed25519 half rejected",
        signed_check(&|key, signed| {
            let signature = flip_signature_byte(signed.signature(), ED25519_SIGNATURE_BYTE)?;
            let tampered =
                SignedApprovalManifest::from_parts(signed.manifest_bytes().to_vec(), signature);
            expect_rejected(&tampered, key)
        }),
    );
    runner.record(
        "1-bit flip in the ML-DSA half rejected",
        signed_check(&|key, signed| {
            let signature = flip_signature_byte(signed.signature(), PQ_SIGNATURE_BYTE)?;
            let tampered =
                SignedApprovalManifest::from_parts(signed.manifest_bytes().to_vec(), signature);
            expect_rejected(&tampered, key)
        }),
    );
    runner.record(
        "Signature from another domain rejected",
        signed_check(&|key, signed| {
            let signature = key
                .sign(Domain::ComplianceReport, signed.manifest_bytes())
                .map_err(|err| format!("signing failed: {err}"))?;
            let tampered =
                SignedApprovalManifest::from_parts(signed.manifest_bytes().to_vec(), signature);
            expect_rejected(&tampered, key)
        }),
    );
    runner.record(
        "Signature under another key rejected",
        signed_check(&|_, signed| {
            let other = sandbox_key(0x52)?;
            expect_rejected(signed, &other)
        }),
    );
    runner.record("1-byte commit tamper changes the content hash", {
        let original = compute_content_hash(SANDBOX_COMMIT);
        let mut tampered = SANDBOX_COMMIT.to_vec();
        if let Some(byte) = tampered.get_mut(5) {
            *byte ^= 0x01;
        }
        let altered = compute_content_hash(&tampered);
        if altered == original {
            Err("tampered commit kept its content hash".to_owned())
        } else {
            Ok(format!(
                "sha512 {} -> {}",
                short(&original),
                short(&altered)
            ))
        }
    });
    runner.record("Commit content hash is deterministic", {
        let first = compute_content_hash(SANDBOX_COMMIT);
        let copy = SANDBOX_COMMIT.to_owned();
        let second = compute_content_hash(&copy);
        if first == second {
            Ok(format!("sha512 {} stable across runs", short(&first)))
        } else {
            Err("content hash differs between two runs".to_owned())
        }
    });
}

fn short(hash: &ContentHash) -> String {
    hash.to_string().chars().take(16).collect()
}

// ---------------------------------------------------------------------------
// OQ-15..OQ-19: print_ledger hash chain tamper detection.
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct LedgerRow {
    seq_no: u64,
    prev_hash: AuditHash,
    payload: Vec<u8>,
    entry_hash: AuditHash,
}

fn build_ledger(payloads: &[Vec<u8>]) -> Vec<LedgerRow> {
    let mut prev = AuditHash::GENESIS;
    let mut rows = Vec::with_capacity(payloads.len());
    for (seq_no, payload) in (1_u64..).zip(payloads) {
        let entry_hash = compute_audit_entry_hash(seq_no, &prev, payload);
        rows.push(LedgerRow {
            seq_no,
            prev_hash: prev,
            payload: payload.clone(),
            entry_hash,
        });
        prev = entry_hash;
    }
    rows
}

fn verify_ledger(rows: &[LedgerRow]) -> Result<(), CryptoError> {
    let entries: Vec<AuditChainEntry<'_>> = rows
        .iter()
        .map(|row| AuditChainEntry {
            seq_no: row.seq_no,
            prev_hash: row.prev_hash,
            payload: &row.payload,
            entry_hash: row.entry_hash,
        })
        .collect();
    verify_audit_chain(&AuditHash::GENESIS, 1, &entries)
}

fn ledger_payloads() -> Vec<Vec<u8>> {
    (1..=5)
        .map(|n| format!(r#"{{"event":"PRINT","job":"oq-job-{n}","copies":1}}"#).into_bytes())
        .collect()
}

fn expect_broken(rows: &[LedgerRow], expected_seq: u64) -> CheckResult {
    match verify_ledger(rows) {
        Err(CryptoError::AuditChainBroken { seq_no }) if seq_no == expected_seq => {
            Ok(format!("chain broken at seq_no {seq_no}"))
        }
        Err(err) => Err(format!(
            "unexpected error {err}, expected break at {expected_seq}"
        )),
        Ok(()) => Err("tampered ledger verified".to_owned()),
    }
}

fn ledger_checks(runner: &mut Runner) {
    let ledger = build_ledger(&ledger_payloads());
    let anchored_head = ledger.last().map(|row| row.entry_hash);

    runner.record(
        "Intact print_ledger chain verifies",
        verify_ledger(&ledger)
            .map(|()| format!("{} entries verified from genesis", ledger.len()))
            .map_err(|err| format!("intact ledger rejected: {err}")),
    );
    runner.record("1-byte print_ledger payload tamper detected", {
        let mut rows = ledger.clone();
        if let Some(byte) = rows.get_mut(2).and_then(|row| row.payload.get_mut(0)) {
            *byte ^= 0x01;
        }
        expect_broken(&rows, 3)
    });
    runner.record("Deleted print_ledger entry detected", {
        let mut rows = ledger.clone();
        rows.remove(1);
        expect_broken(&rows, 3)
    });
    runner.record("Reordered print_ledger entries detected", {
        let mut rows = ledger.clone();
        rows.swap(1, 2);
        expect_broken(&rows, 3)
    });
    runner.record(
        "Relinked print_ledger forgery detected by the anchored head",
        {
            let mut payloads = ledger_payloads();
            if let Some(payload) = payloads.get_mut(2) {
                *payload = br#"{"event":"PRINT","job":"forged","copies":9}"#.to_vec();
            }
            let forged = build_ledger(&payloads);
            let forged_head = forged.last().map(|row| row.entry_hash);
            match verify_ledger(&forged) {
                Ok(()) if forged_head != anchored_head => Ok(
                    "recomputed chain is self-consistent but its head differs from the anchor"
                        .to_owned(),
                ),
                Ok(()) => Err("forged chain matches the anchored head".to_owned()),
                Err(err) => Err(format!("forged chain failed linkage unexpectedly: {err}")),
            }
        },
    );
}

// ---------------------------------------------------------------------------
// OQ-20..OQ-21: sealed PDF/A-2b compliance reports.
// ---------------------------------------------------------------------------

fn report_checks(runner: &mut Runner) {
    let fixture = sandbox_key(0x53).and_then(|key| {
        let report = ComplianceReport {
            title: "OQ sandbox report".to_owned(),
            banner: None,
            sections: vec![ReportSection {
                heading: "Sandbox".to_owned(),
                lines: vec!["Sealed report tamper check".to_owned()],
            }],
        };
        report
            .seal(&key)
            .map(|sealed| (key, sealed))
            .map_err(|err| format!("report sealing failed: {err}"))
    });
    runner.record(
        "Sealed PDF/A-2b report verifies",
        fixture
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|(key, sealed)| {
                sealed
                    .verify(&key.verifying_key())
                    .map(|()| {
                        format!(
                            "{} PDF bytes sealed under ComplianceReport",
                            sealed.pdf_bytes().len()
                        )
                    })
                    .map_err(|err| format!("valid seal rejected: {err}"))
            }),
    );
    runner.record(
        "1-byte sealed PDF tamper rejected",
        fixture
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|(key, sealed)| {
                let mut pdf = sealed.pdf_bytes().to_vec();
                let middle = pdf.len() / 2;
                if let Some(byte) = pdf.get_mut(middle) {
                    *byte ^= 0x01;
                }
                let tampered = SealedComplianceReport::from_parts(pdf, sealed.signature().clone());
                match tampered.verify(&key.verifying_key()) {
                    Ok(()) => Err("tampered PDF verified".to_owned()),
                    Err(err) => Ok(format!("rejected: {err}")),
                }
            }),
    );
}

// ---------------------------------------------------------------------------
// OQ-22..OQ-33: GS1 Mod-10 check digits and dates.
// ---------------------------------------------------------------------------

/// Appends the computed check digit to `payload`.
fn with_check_digit(payload: &str) -> Result<(String, u8), String> {
    let digit = compute_mod10_check_digit(payload).map_err(|err| err.to_string())?;
    Ok((format!("{payload}{digit}"), digit))
}

/// Asserts the valid code passes and every one of the nine wrong check digits fails.
fn check_digit_sweep(ai: &str, payload: &str) -> CheckResult {
    let (valid, digit) = with_check_digit(payload)?;
    validate_element_with_reference_year(ai, &valid, GS1_REFERENCE_YEAR)
        .map_err(|err| format!("AI ({ai}) {valid} rejected: {err}"))?;
    let mut blocked = 0_u32;
    for wrong in (0_u8..10).filter(|d| *d != digit) {
        let code = format!("{payload}{wrong}");
        match validate_element_with_reference_year(ai, &code, GS1_REFERENCE_YEAR) {
            Err(Gs1Error::InvalidCheckDigit { .. }) => blocked = blocked.saturating_add(1),
            Err(err) => return Err(format!("AI ({ai}) {code}: unexpected error {err}")),
            Ok(_) => return Err(format!("AI ({ai}) {code} accepted a wrong check digit")),
        }
    }
    Ok(format!(
        "AI ({ai}) {valid} accepted, {blocked}/9 wrong check digits blocked"
    ))
}

fn expect_date(value: &str, valid: bool) -> CheckResult {
    match (
        validate_element_with_reference_year("17", value, GS1_REFERENCE_YEAR),
        valid,
    ) {
        (Ok(_), true) => Ok(format!("AI (17) {value} accepted")),
        (Err(Gs1Error::InvalidDate { reason, .. }), false) => {
            Ok(format!("AI (17) {value} blocked: {reason}"))
        }
        (Ok(_), false) => Err(format!("AI (17) {value} accepted an impossible date")),
        (Err(err), _) => Err(format!("AI (17) {value}: {err}")),
    }
}

fn gs1_checks(runner: &mut Runner) {
    runner.record("Known-good GTIN-14 accepted", {
        let gtin = "09506000134352";
        validate_element_with_reference_year("01", gtin, GS1_REFERENCE_YEAR)
            .map(|_| format!("AI (01) {gtin} accepted"))
            .map_err(|err| format!("AI (01) {gtin} rejected: {err}"))
    });
    runner.record(
        "GTIN-14 wrong check digits blocked",
        check_digit_sweep("01", "0950600013435"),
    );
    runner.record(
        "SSCC wrong check digits blocked",
        check_digit_sweep("00", "09506000100000001"),
    );
    runner.record(
        "GTIN-13 wrong check digits blocked",
        check_digit_sweep("01", "0400638133393"),
    );
    runner.record(
        "GLN wrong check digits blocked",
        check_digit_sweep("414", "950600013000"),
    );
    runner.record("Known-good SSCC accepted", {
        with_check_digit("09506000100000001").and_then(|(sscc, _)| {
            validate_element_with_reference_year("00", &sscc, GS1_REFERENCE_YEAR)
                .map(|_| format!("AI (00) {sscc} accepted"))
                .map_err(|err| format!("AI (00) {sscc} rejected: {err}"))
        })
    });
    runner.record("30 February blocked", expect_date("260230", false));
    runner.record(
        "29 February in a common year blocked",
        expect_date("260229", false),
    );
    runner.record(
        "29 February in a leap year accepted",
        expect_date("280229", true),
    );
    runner.record("Month 13 blocked", expect_date("261301", false));
    runner.record("Day 32 blocked", expect_date("260132", false));
    runner.record(
        "Day 00 (end of month) accepted",
        expect_date("270200", true),
    );
}

// ---------------------------------------------------------------------------
// OQ-34..OQ-37: EU INCO 1169/2011 minimum x-height.
// ---------------------------------------------------------------------------

fn canvas(width_um: i64, height_um: i64, media_type: MediaType) -> Canvas {
    Canvas {
        width_um,
        height_um,
        corner_radius_um: 0,
        gap_um: 2_000,
        media_type,
        orientation: Orientation::Deg0,
    }
}

fn document(canvas: Canvas, layers: Vec<Layer>) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([0x0a; 16]),
        canvas,
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    }
}

fn inco_text(font_size_um: i64, auto_shrink_min_um: Option<i64>) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: "ingredients".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 70_000,
        height_um: 30_000,
        font_family: "Inter".to_owned(),
        font_size_um,
        auto_shrink_min_um,
        text_expr: "\"Ingredients: wheat flour, milk, eggs\"".to_owned(),
        align: TextAlign::Left,
        inco_formatter: Some(IncoFormatterConfig {
            language: "en".to_owned(),
            emphasis: AllergenEmphasis::Bold,
        }),
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    })
}

fn inco_doc(width_um: i64, height_um: i64, layer: Layer) -> LabelDocument {
    document(
        canvas(width_um, height_um, MediaType::DirectThermal),
        vec![layer],
    )
}

fn expect_code(
    doc: &LabelDocument,
    profile: ValidationProfile,
    code: ValidationCode,
) -> CheckResult {
    let report = doc.validate(profile);
    if report.errors().any(|d| d.code == code) {
        Ok(format!("blocked with {code:?}"))
    } else {
        Err(format!("{code:?} not raised under {profile:?}"))
    }
}

fn inco_checks(runner: &mut Runner) {
    runner.record(
        "INCO x-height 1199 um blocked",
        expect_code(
            &inco_doc(80_000, 40_000, inco_text(1_199, None)),
            ValidationProfile::Standard,
            ValidationCode::IncoFontSizeBelowMinimum,
        ),
    );
    runner.record("INCO x-height 1200 um accepted", {
        let report =
            inco_doc(80_000, 40_000, inco_text(1_200, None)).validate(ValidationProfile::Standard);
        if report.is_valid() {
            Ok("1200 um passes the Standard profile".to_owned())
        } else {
            let codes: Vec<String> = report.errors().map(|d| format!("{:?}", d.code)).collect();
            Err(format!("1200 um rejected: {}", codes.join(", ")))
        }
    });
    runner.record(
        "INCO auto-shrink floor below 1200 um blocked",
        expect_code(
            &inco_doc(80_000, 40_000, inco_text(1_500, Some(1_100))),
            ValidationProfile::Standard,
            ValidationCode::IncoAutoShrinkBelowMinimum,
        ),
    );
    runner.record(
        "900 um small-package profile refused on a large canvas",
        expect_code(
            &inco_doc(100_000, 100_000, inco_text(900, None)),
            ValidationProfile::SmallPackageInco900Um,
            ValidationCode::SmallPackageProfileIneligible,
        ),
    );
}

// ---------------------------------------------------------------------------
// OQ-38..OQ-43: GHS/CLP precedence, compacting grid, and bicolor fail-closed.
// ---------------------------------------------------------------------------

fn sds(hazards: &[&str]) -> SdsInput {
    SdsInput {
        substance_name: "OQ sandbox mixture".to_owned(),
        hazards: hazards.iter().map(|c| ClassifiedHazard::code(*c)).collect(),
        precautionary_statements: Vec::new(),
        supplemental_statements: Vec::new(),
        ufi: None,
        container_volume_ml: 1_000,
        language: "en".to_owned(),
    }
}

fn expect_pictograms(hazards: &[&str], expected: &[GhsPictogram]) -> CheckResult {
    let classification = GhsEngine::new()
        .classify(&sds(hazards))
        .map_err(|err| format!("classification failed: {err}"))?;
    let label = |p: &[GhsPictogram]| p.iter().map(|g| g.code()).collect::<Vec<_>>().join("+");
    if classification.pictograms == expected {
        Ok(format!("{} -> {}", hazards.join("+"), label(expected)))
    } else {
        Err(format!(
            "{} -> {}, expected {}",
            hazards.join("+"),
            label(&classification.pictograms),
            label(expected)
        ))
    }
}

fn frame(layer_id: &str) -> Layer {
    Layer::ShapeBox(ShapeBoxLayer {
        layer_id: layer_id.to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 144_000,
        height_um: 206_000,
        stroke_um: 600,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    })
}

const NINE_PICTOGRAM_GRID: GhsPictogramGrid = GhsPictogramGrid {
    x_um: 4_000,
    y_um: 4_000,
    width_um: 140_000,
    height_um: 140_000,
    diamond_um: 40_000,
    gap_um: 4_000,
};

fn empty_diamond_check() -> CheckResult {
    for n in 0..=GhsPictogram::ALL.len() {
        let active = GhsPictogram::ALL.get(..n).unwrap_or_default();
        let layers = NINE_PICTOGRAM_GRID
            .layers(active)
            .map_err(|err| format!("{n} pictograms: {err:?}"))?;
        let diamonds = layers
            .iter()
            .filter(|layer| {
                matches!(layer, Layer::Polygon(p)
                    if p.ink_channel == InkChannel::SpotRed && p.layer_id.ends_with("_border"))
            })
            .count();
        if diamonds != n {
            return Err(format!("{n} hazards drew {diamonds} diamonds"));
        }
    }
    Ok("0 to 9 hazards draw exactly one diamond each, never an empty one".to_owned())
}

fn monochrome_rejection_check() -> CheckResult {
    let mut doc = document(
        Canvas {
            width_um: 148_000,
            height_um: 210_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DieCutBicolorGhs,
            orientation: Orientation::Deg0,
        },
        vec![frame("frame"), frame("ghs_slot"), frame("footer")],
    );
    NINE_PICTOGRAM_GRID
        .materialize(&mut doc, &GhsPictogram::ALL)
        .map_err(|err| format!("materialize failed: {err:?}"))?;
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .map_err(|err| format!("prepare failed: {err}"))?;
    match compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()) {
        Err(BackendError::UnsupportedFeature { .. }) => {}
        Err(err) => return Err(format!("monochrome failed with an unexpected error: {err}")),
        Ok(_) => return Err("monochrome printer accepted SpotRed diamonds".to_owned()),
    }
    let dual_head = PrintJobConfig {
        bicolor: BicolorMode::DualHead,
        ..PrintJobConfig::default()
    };
    compile(&labels, BackendTarget::Zpl2, &dual_head)
        .map(|_| "monochrome ZPL fails closed; dual-head bicolor compiles".to_owned())
        .map_err(|err| format!("dual-head bicolor failed: {err}"))
}

fn ghs_checks(runner: &mut Runner) {
    runner.record(
        "GHS01 suppresses GHS02 and GHS03",
        expect_pictograms(&["H201", "H225", "H271"], &[GhsPictogram::Ghs01]),
    );
    runner.record(
        "GHS06 suppresses GHS07",
        expect_pictograms(&["H301", "H315"], &[GhsPictogram::Ghs06]),
    );
    runner.record(
        "GHS05 suppresses GHS07 for irritation",
        expect_pictograms(&["H314", "H315"], &[GhsPictogram::Ghs05]),
    );
    runner.record("Signal word Danger takes precedence over Warning", {
        GhsEngine::new()
            .classify(&sds(&["H314", "H315"]))
            .map_err(|err| format!("classification failed: {err}"))
            .and_then(|c| match c.signal_word {
                Some(SignalWord::Danger) => {
                    Ok("H314 (Danger) + H315 (Warning) -> Danger".to_owned())
                }
                other => Err(format!("signal word {other:?}, expected Danger")),
            })
    });
    runner.record("No empty pictogram diamond", empty_diamond_check());
    runner.record(
        "Monochrome printer rejects SpotRed pictograms",
        monochrome_rejection_check(),
    );
}

// ---------------------------------------------------------------------------
// OQ-44..OQ-45: dot-snapping repeatability.
// ---------------------------------------------------------------------------

fn raster_doc(x_um: i64) -> LabelDocument {
    let filled = Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "block".to_owned(),
        x_um,
        y_um: 4_010,
        width_um: 30_000,
        height_um: 12_000,
        stroke_um: 0,
        corner_radius_um: 0,
        filled: true,
        ink_channel: InkChannel::Black,
    });
    let outline = Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "outline".to_owned(),
        x_um: 1_010,
        y_um: 1_010,
        width_um: 75_000,
        height_um: 35_000,
        stroke_um: 600,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    });
    document(
        canvas(80_000, 40_000, MediaType::DirectThermal),
        vec![outline, filled],
    )
}

/// Renders the first page and returns its bitmap digest and black dot count.
fn bitmap_digest(
    doc: &LabelDocument,
    profile: ThermalHeadProfile,
) -> Result<(ContentHash, u64), String> {
    let labels = prepare_label(doc, &EvalContext::new(), profile, &EmptyAssetResolver)
        .map_err(|err| format!("{profile:?} prepare failed: {err}"))?;
    let label = labels
        .first()
        .ok_or_else(|| format!("{profile:?} produced no page"))?;
    let bitmap = rasterize(label).map_err(|err| format!("{profile:?} rasterize failed: {err}"))?;
    Ok((
        compute_content_hash(bitmap.as_bytes()),
        bitmap.black_dot_count(),
    ))
}

fn repeatability_check() -> CheckResult {
    let doc = raster_doc(10_010);
    let mut evidence = Vec::new();
    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let (first, dots) = bitmap_digest(&doc, profile)?;
        let (second, _) = bitmap_digest(&doc, profile)?;
        if first != second {
            return Err(format!("{profile:?} bitmap differs between two renders"));
        }
        if dots == 0 {
            return Err(format!("{profile:?} bitmap is blank"));
        }
        evidence.push(format!("{profile:?} {}", short(&first)));
    }
    Ok(format!("bit-identical renders: {}", evidence.join(", ")))
}

fn jitter_check() -> CheckResult {
    // 10 010 um and 10 030 um both sit inside dot 80 of the 125 um pitch at 203 dpi.
    let (base, dots) = bitmap_digest(&raster_doc(10_010), ThermalHeadProfile::Dpi203)?;
    let (jittered, _) = bitmap_digest(&raster_doc(10_030), ThermalHeadProfile::Dpi203)?;
    if base == jittered && dots > 0 {
        Ok(format!(
            "20 um sub-dot offset snaps to the same {dots}-dot bitmap"
        ))
    } else {
        Err("20 um sub-dot offset changed the bitmap".to_owned())
    }
}

fn raster_checks(runner: &mut Runner) {
    runner.record(
        "Dot-snapped bitmap repeatable at 203/300/600 dpi",
        repeatability_check(),
    );
    runner.record(
        "Sub-dot coordinate jitter snaps identically",
        jitter_check(),
    );
}
