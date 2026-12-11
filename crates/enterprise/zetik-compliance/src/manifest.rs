//! Canonical 21 CFR Part 11 `ApprovalManifest` and its composite PQC signature.

// Rust guideline compliant 2026-12-10

use serde::{Deserialize, Serialize};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, ContentHash, Domain, SuiteId,
};

use crate::error::ComplianceError;
use crate::hex;

/// Current canonical `ApprovalManifest` schema version.
pub const APPROVAL_MANIFEST_VERSION: u32 = 1;

/// Minimum trimmed character count of `regulatory_reason`.
pub const MIN_REGULATORY_REASON_CHARS: usize = 10;

/// Kind of commit an approval manifest targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApprovalTargetKind {
    /// A `template_commits` revision.
    TemplateCommit,
    /// A Master Fragment `fragment_commits` revision.
    FragmentCommit,
}

impl ApprovalTargetKind {
    /// Returns the canonical wire label, such as `TEMPLATE_COMMIT`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TemplateCommit => "TEMPLATE_COMMIT",
            Self::FragmentCommit => "FRAGMENT_COMMIT",
        }
    }
}

/// Recorded Four-Eyes decision, matching `compliance_approvals.decision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApprovalDecision {
    /// The revision is approved.
    Approved,
    /// The revision is rejected back to its author.
    Rejected,
    /// A previous approval is revoked.
    Revoked,
}

impl ApprovalDecision {
    /// Returns the canonical wire label, such as `APPROVED`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Revoked => "REVOKED",
        }
    }
}

/// Enumerated 21 CFR Part 11 meaning attached to an electronic signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SignatureMeaning {
    /// `QA_REVIEW -> APPROVED_PROD` promotion.
    ApprovedForProduction,
    /// `QA_REVIEW -> DRAFT` rejection.
    RejectedQa,
    /// `APPROVED_PROD -> RETIRED` retirement.
    RetiredObsolete,
}

impl SignatureMeaning {
    /// Returns the canonical wire label, such as `APPROVED_FOR_PRODUCTION`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovedForProduction => "APPROVED_FOR_PRODUCTION",
            Self::RejectedQa => "REJECTED_QA",
            Self::RetiredObsolete => "RETIRED_OBSOLETE",
        }
    }
}

/// Step-up re-authentication flow that preceded the signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReauthMethod {
    /// OIDC `prompt=login` / `max_age=0` with a verified `auth_time`.
    Oidc,
    /// SAML 2.0 `ForceAuthn="true"` with a verified `AuthnInstant`.
    Saml,
    /// Fresh LDAP / Active Directory bind.
    Ldap,
    /// Local compliance password or PIN for break-glass and air-gap users.
    LocalCompliance,
}

impl ReauthMethod {
    /// Returns the canonical wire label, such as `OIDC`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Oidc => "OIDC",
            Self::Saml => "SAML",
            Self::Ldap => "LDAP",
            Self::LocalCompliance => "LOCAL_COMPLIANCE",
        }
    }
}

/// Signed statement binding one approver decision to one commit content hash.
///
/// The canonical encoding is compact UTF-8 JSON with keys sorted lexicographically
/// and both digests as 128-character lowercase hexadecimal strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalManifest {
    /// Schema version; must equal [`APPROVAL_MANIFEST_VERSION`].
    pub manifest_version: u32,
    /// Kind of the approved commit.
    pub target_kind: ApprovalTargetKind,
    /// Template or Master Fragment identifier.
    pub target_id: String,
    /// Template or fragment commit identifier.
    pub commit_id: String,
    /// `SHA-512` digest of the canonical commit IR payload.
    pub content_hash: ContentHash,
    /// Stable approver user identifier.
    pub approver_id: String,
    /// Identity provider subject of the approver.
    pub approver_subject: String,
    /// Human-readable approver name printed on reports.
    pub approver_display_name: String,
    /// RBAC role the approver acted under.
    pub approver_role: String,
    /// Recorded Four-Eyes decision.
    pub decision: ApprovalDecision,
    /// Enumerated meaning of the electronic signature.
    pub signature_meaning: SignatureMeaning,
    /// Mandatory justification, at least [`MIN_REGULATORY_REASON_CHARS`] trimmed characters.
    pub regulatory_reason: String,
    /// Step-up re-authentication flow used before signing.
    pub reauth_method: ReauthMethod,
    /// `SHA-512` digest of the consumed re-authentication proof.
    pub reauth_proof_hash: ContentHash,
    /// Identifier of the compliance authority key that signs the manifest.
    pub key_id: String,
    /// Signing instant as RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SS[.f]Z`).
    pub signed_at_utc: String,
}

/// Wire form with fields declared in sorted key order.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestWire {
    approver_display_name: String,
    approver_id: String,
    approver_role: String,
    approver_subject: String,
    commit_id: String,
    content_hash: String,
    decision: ApprovalDecision,
    key_id: String,
    manifest_version: u32,
    reauth_method: ReauthMethod,
    reauth_proof_hash: String,
    regulatory_reason: String,
    signature_meaning: SignatureMeaning,
    signed_at_utc: String,
    target_id: String,
    target_kind: ApprovalTargetKind,
}

impl ApprovalManifest {
    /// Encodes the manifest as canonical sorted-key JSON bytes.
    ///
    /// # Errors
    /// Returns [`ComplianceError::InvalidManifest`] when a field breaks the manifest rules.
    pub fn to_canonical_bytes(&self) -> Result<Vec<u8>, ComplianceError> {
        self.validate()?;
        let wire = ManifestWire {
            approver_display_name: self.approver_display_name.clone(),
            approver_id: self.approver_id.clone(),
            approver_role: self.approver_role.clone(),
            approver_subject: self.approver_subject.clone(),
            commit_id: self.commit_id.clone(),
            content_hash: hex::encode(self.content_hash.as_bytes()),
            decision: self.decision,
            key_id: self.key_id.clone(),
            manifest_version: self.manifest_version,
            reauth_method: self.reauth_method,
            reauth_proof_hash: hex::encode(self.reauth_proof_hash.as_bytes()),
            regulatory_reason: self.regulatory_reason.clone(),
            signature_meaning: self.signature_meaning,
            signed_at_utc: self.signed_at_utc.clone(),
            target_id: self.target_id.clone(),
            target_kind: self.target_kind,
        };
        serde_json::to_vec(&wire)
            .map_err(|err| ComplianceError::InvalidManifest(format!("encoding failed: {err}")))
    }

    /// Parses canonical manifest bytes, rejecting any non-canonical encoding.
    ///
    /// # Errors
    /// Returns [`ComplianceError::InvalidManifest`] for malformed or invalid fields and
    /// [`ComplianceError::NonCanonicalManifest`] when the bytes differ from the canonical form.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, ComplianceError> {
        let wire: ManifestWire = serde_json::from_slice(bytes)
            .map_err(|err| ComplianceError::InvalidManifest(format!("malformed JSON: {err}")))?;
        let content_hash = hex::decode_content_hash(&wire.content_hash).ok_or_else(|| {
            ComplianceError::InvalidManifest("content_hash must be 128 lowercase hex".to_owned())
        })?;
        let reauth_proof_hash =
            hex::decode_content_hash(&wire.reauth_proof_hash).ok_or_else(|| {
                ComplianceError::InvalidManifest(
                    "reauth_proof_hash must be 128 lowercase hex".to_owned(),
                )
            })?;
        let manifest = Self {
            manifest_version: wire.manifest_version,
            target_kind: wire.target_kind,
            target_id: wire.target_id,
            commit_id: wire.commit_id,
            content_hash,
            approver_id: wire.approver_id,
            approver_subject: wire.approver_subject,
            approver_display_name: wire.approver_display_name,
            approver_role: wire.approver_role,
            decision: wire.decision,
            signature_meaning: wire.signature_meaning,
            regulatory_reason: wire.regulatory_reason,
            reauth_method: wire.reauth_method,
            reauth_proof_hash,
            key_id: wire.key_id,
            signed_at_utc: wire.signed_at_utc,
        };
        if manifest.to_canonical_bytes()? != bytes {
            return Err(ComplianceError::NonCanonicalManifest);
        }
        Ok(manifest)
    }

    /// Signs the canonical manifest under [`Domain::TemplateApproval`].
    ///
    /// # Errors
    /// Returns [`ComplianceError::UnsupportedSuite`] unless `key` is `Ed25519MlDsa65` or
    /// `Ed25519MlDsa87`, [`ComplianceError::InvalidManifest`] for invalid fields, and
    /// [`ComplianceError::Crypto`] when signing fails.
    pub fn sign(
        &self,
        key: &CompositeSigningKey,
    ) -> Result<SignedApprovalManifest, ComplianceError> {
        ensure_ml_dsa_suite(key.suite())?;
        let manifest_bytes = self.to_canonical_bytes()?;
        let signature = key.sign(Domain::TemplateApproval, &manifest_bytes)?;
        Ok(SignedApprovalManifest {
            manifest_bytes,
            signature,
        })
    }

    fn validate(&self) -> Result<(), ComplianceError> {
        if self.manifest_version != APPROVAL_MANIFEST_VERSION {
            return Err(ComplianceError::InvalidManifest(format!(
                "unsupported manifest_version {}",
                self.manifest_version
            )));
        }
        for (name, value) in [
            ("target_id", &self.target_id),
            ("commit_id", &self.commit_id),
            ("approver_id", &self.approver_id),
            ("approver_subject", &self.approver_subject),
            ("approver_display_name", &self.approver_display_name),
            ("approver_role", &self.approver_role),
            ("key_id", &self.key_id),
        ] {
            if value.trim().is_empty() {
                return Err(ComplianceError::InvalidManifest(format!(
                    "{name} must not be empty"
                )));
            }
        }
        if self.regulatory_reason.trim().chars().count() < MIN_REGULATORY_REASON_CHARS {
            return Err(ComplianceError::InvalidManifest(format!(
                "regulatory_reason needs at least {MIN_REGULATORY_REASON_CHARS} characters"
            )));
        }
        if !is_rfc3339_utc(&self.signed_at_utc) {
            return Err(ComplianceError::InvalidManifest(
                "signed_at_utc must be RFC 3339 UTC ending in Z".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Canonical manifest bytes paired with their composite PQC signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedApprovalManifest {
    manifest_bytes: Vec<u8>,
    signature: CompositeSignature,
}

impl SignedApprovalManifest {
    /// Pairs stored manifest bytes with a stored signature for later verification.
    #[must_use]
    pub const fn from_parts(manifest_bytes: Vec<u8>, signature: CompositeSignature) -> Self {
        Self {
            manifest_bytes,
            signature,
        }
    }

    /// Borrows the exact canonical manifest bytes covered by the signature.
    #[must_use]
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    /// Borrows the composite signature over the manifest bytes.
    #[must_use]
    pub const fn signature(&self) -> &CompositeSignature {
        &self.signature
    }

    /// Verifies the signature and returns the parsed canonical manifest.
    ///
    /// # Errors
    /// Returns [`ComplianceError::UnsupportedSuite`] for non `ML-DSA` composite keys,
    /// [`ComplianceError::Crypto`] when the signature fails, and the
    /// [`ApprovalManifest::from_canonical_bytes`] errors for invalid manifest bytes.
    pub fn verify(&self, key: &CompositeVerifyingKey) -> Result<ApprovalManifest, ComplianceError> {
        ensure_ml_dsa_suite(key.suite())?;
        key.verify(
            Domain::TemplateApproval,
            &self.manifest_bytes,
            &self.signature,
        )?;
        ApprovalManifest::from_canonical_bytes(&self.manifest_bytes)
    }
}

pub(crate) fn ensure_ml_dsa_suite(suite: SuiteId) -> Result<(), ComplianceError> {
    match suite {
        SuiteId::Ed25519MlDsa65 | SuiteId::Ed25519MlDsa87 => Ok(()),
        other => Err(ComplianceError::UnsupportedSuite(other)),
    }
}

/// Accepts `YYYY-MM-DDTHH:MM:SSZ` with an optional 1 to 9 digit fraction.
fn is_rfc3339_utc(value: &str) -> bool {
    let raw = value.as_bytes();
    if raw.len() < 20 || raw.last() != Some(&b'Z') {
        return false;
    }
    let layout = b"dddd-dd-ddTdd:dd:dd";
    let shape_ok = layout
        .iter()
        .zip(raw)
        .all(|(expected, actual)| match expected {
            b'd' => actual.is_ascii_digit(),
            other => other == actual,
        });
    if !shape_ok {
        return false;
    }
    let fraction = &raw[layout.len()..raw.len() - 1];
    match fraction.split_first() {
        None => true,
        Some((b'.', digits)) => {
            (1..=9).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit)
        }
        Some(_) => false,
    }
}
