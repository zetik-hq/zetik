//! Self-describing cryptographic suite identifiers and domain separation.

// Rust guideline compliant 2026-10-09

use core::fmt::{Display, Formatter};

use crate::error::CryptoError;

/// Framing magic prefix prepended to every domain-separated message.
///
/// Versioned (`0x01`) so future protocol revisions can change framing without ambiguity.
const DOMAIN_FRAME_PREFIX: &[u8; 8] = b"ZTK-DOM\x01";

/// Self-describing 1-byte cryptographic suite identifier for crypto-agility.
///
/// Every serialized public key, signature, and encrypted envelope starts with its
/// `SuiteId` byte so Zetik artifacts (`.zlic`, `.zdiag`, `.zfix`, approvals) remain
/// self-describing across algorithm transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
#[non_exhaustive]
pub enum SuiteId {
    /// Operational composite signature: `Ed25519 + ML-DSA-65` (ANSSI / FIPS 204).
    Ed25519MlDsa65 = 0x01,
    /// High-assurance composite signature: `Ed25519 + ML-DSA-87` (CNSA 2.0 / FIPS 204).
    Ed25519MlDsa87 = 0x02,
    /// Cold root composite signature: `Ed25519 + SLH-DSA-SHA2-256s` (FIPS 205).
    Ed25519SlhDsaSha2_256s = 0x03,
    /// Default hybrid KEM + AEAD envelope: `X25519 + ML-KEM-768 + AES-256-GCM` (FIPS 203).
    X25519MlKem768Aes256Gcm = 0x11,
    /// High-security hybrid KEM + AEAD envelope: `X25519 + ML-KEM-1024 + AES-256-GCM`.
    X25519MlKem1024Aes256Gcm = 0x12,
    /// Reserved CNSA 2.0 Defense/OIV suite: `SecP384r1 + ML-KEM-1024 + AES-256-GCM`.
    SecP384r1MlKem1024Aes256Gcm = 0x13,
    /// Chained `SHA-512` audit ledger hash (`print_ledger`).
    Sha512AuditChain = 0x21,
    /// Short post-quantum symmetric tag: `KMAC256` encoded in Base32 Crockford.
    Kmac256CrockfordTag = 0x31,
}

impl SuiteId {
    /// Returns the canonical wire byte representing this suite.
    #[must_use]
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    /// Parses a canonical wire byte into a [`SuiteId`].
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnknownSuiteId`] if `byte` is not a defined suite identifier.
    pub const fn from_byte(byte: u8) -> Result<Self, CryptoError> {
        match byte {
            0x01 => Ok(Self::Ed25519MlDsa65),
            0x02 => Ok(Self::Ed25519MlDsa87),
            0x03 => Ok(Self::Ed25519SlhDsaSha2_256s),
            0x11 => Ok(Self::X25519MlKem768Aes256Gcm),
            0x12 => Ok(Self::X25519MlKem1024Aes256Gcm),
            0x13 => Ok(Self::SecP384r1MlKem1024Aes256Gcm),
            0x21 => Ok(Self::Sha512AuditChain),
            0x31 => Ok(Self::Kmac256CrockfordTag),
            other => Err(CryptoError::UnknownSuiteId(other)),
        }
    }

    /// Returns whether this suite is implemented in the current release.
    #[must_use]
    pub const fn is_implemented(self) -> bool {
        !matches!(self, Self::SecP384r1MlKem1024Aes256Gcm)
    }
}

impl From<SuiteId> for u8 {
    fn from(value: SuiteId) -> Self {
        value.as_byte()
    }
}

impl TryFrom<u8> for SuiteId {
    type Error = CryptoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::from_byte(value)
    }
}

impl Display for SuiteId {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        let name = match self {
            Self::Ed25519MlDsa65 => "Ed25519+ML-DSA-65",
            Self::Ed25519MlDsa87 => "Ed25519+ML-DSA-87",
            Self::Ed25519SlhDsaSha2_256s => "Ed25519+SLH-DSA-SHA2-256s",
            Self::X25519MlKem768Aes256Gcm => "X25519+ML-KEM-768+AES-256-GCM",
            Self::X25519MlKem1024Aes256Gcm => "X25519+ML-KEM-1024+AES-256-GCM",
            Self::SecP384r1MlKem1024Aes256Gcm => "SecP384r1+ML-KEM-1024+AES-256-GCM",
            Self::Sha512AuditChain => "SHA-512-AuditChain",
            Self::Kmac256CrockfordTag => "KMAC256-Crockford32",
        };
        f.write_str(name)
    }
}

/// Strict domain separation contexts preventing cross-protocol signature or MAC replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Domain {
    /// Four-Eyes quality and 21 CFR Part 11 template approval signatures.
    TemplateApproval,
    /// Offline and online `.zlic` license signatures.
    License,
    /// Cold root signatures for `Zetik OS` releases and `.zfix` configuration patches.
    ColdRelease,
    /// Periodic composite sealing of `print_ledger` audit chains.
    AuditSeal,
    /// Hybrid KEM + AEAD encrypted envelopes (including `.zdiag` Air-Gap black boxes).
    Envelope,
    /// Short symmetric anti-counterfeit tags embedded in 2D barcodes (AI `91`).
    LabelTag,
    /// Post-quantum tele-maintenance inner handshake transcript signatures and KEM sealing.
    AssistHandshake,
    /// Post-quantum tele-maintenance inner encrypted stream frame authentication.
    AssistStream,
    /// Sealing of signed `PDF/A-2b` compliance diff and approval reports.
    ComplianceReport,
    /// Signatures over release Software Bills of Materials (`SBOM`).
    SbomRelease,
    /// Cold root signatures over License Delegation Certificates.
    ///
    /// The pinned Zetik Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`) signs each certificate
    /// under this domain; the delegated key then signs `.zlic` tokens under
    /// [`Domain::License`]. The separate label prevents a delegation signature from being
    /// replayed as a license or cold-release signature.
    LicenseDelegation,
}

impl Domain {
    /// Returns the canonical ASCII domain separation label bytes.
    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::TemplateApproval => b"zetik.v1.sig.template-approval",
            Self::License => b"zetik.v1.sig.license",
            Self::ColdRelease => b"zetik.v1.sig.cold-release",
            Self::AuditSeal => b"zetik.v1.sig.audit-seal",
            Self::Envelope => b"zetik.v1.kem.envelope",
            Self::LabelTag => b"zetik.v1.mac.label-tag",
            Self::AssistHandshake => b"zetik.v1.assist.handshake",
            Self::AssistStream => b"zetik.v1.assist.stream",
            Self::ComplianceReport => b"zetik.v1.sig.compliance-report",
            Self::SbomRelease => b"zetik.v1.sig.sbom-release",
            Self::LicenseDelegation => b"zetik.v1.sig.license-delegation",
        }
    }
}

impl Display for Domain {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        let label = core::str::from_utf8(self.as_bytes()).unwrap_or("unknown");
        f.write_str(label)
    }
}

/// Builds an unambiguous, length-prefixed domain-separated message buffer.
///
/// Format: `b"ZTK-DOM\x01" || suite_byte || (domain_len: u16 BE) || domain || (payload_len: u64 BE) || payload`.
#[must_use]
pub fn frame_domain_message(suite: SuiteId, domain: Domain, payload: impl AsRef<[u8]>) -> Vec<u8> {
    let domain_bytes = domain.as_bytes();
    let payload_bytes = payload.as_ref();
    let domain_len = u16::try_from(domain_bytes.len()).unwrap_or(u16::MAX);
    let payload_len = u64::try_from(payload_bytes.len()).unwrap_or(u64::MAX);

    let mut out = Vec::with_capacity(
        DOMAIN_FRAME_PREFIX.len() + 1 + 2 + domain_bytes.len() + 8 + payload_bytes.len(),
    );
    out.extend_from_slice(DOMAIN_FRAME_PREFIX);
    out.push(suite.as_byte());
    out.extend_from_slice(&domain_len.to_be_bytes());
    out.extend_from_slice(domain_bytes);
    out.extend_from_slice(&payload_len.to_be_bytes());
    out.extend_from_slice(payload_bytes);
    out
}
