//! Installation Qualification probes and the IQ report.

// Rust guideline compliant 2026-12-11

use serde::{Deserialize, Serialize};
use zetik_crypto::{CompositeSignature, CompositeVerifyingKey, ContentHash, Domain, SuiteId};

use crate::qualification::countersignature_section;
use crate::report::{ComplianceReport, ReportSection};
use crate::sbom::catalog::embedded_sbom;

/// Watermark printed on IQ reports of builds without a signed release manifest.
pub const NON_PRODUCTION_BANNER: &str = "NON-PRODUCTION DEVELOPMENT BUILD - SKIPPED_DEV_UNSIGNED";

/// Outcome of a single IQ probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProbeStatus {
    /// The installation meets the requirement.
    Pass,
    /// The installation violates the requirement.
    Fail,
    /// The requirement could not be confirmed without leaving the host.
    Warn,
    /// Development build without a signed release manifest.
    SkippedDevUnsigned,
}

/// One measured installation fact with its verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IqProbe {
    /// Stable probe identifier such as `IQ-01`.
    pub id: String,
    /// Human-readable probe name.
    pub name: String,
    /// Probe verdict.
    pub status: ProbeStatus,
    /// Measured evidence backing the verdict.
    pub detail: String,
}

impl IqProbe {
    /// Builds a probe result.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        status: ProbeStatus,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            status,
            detail: detail.into(),
        }
    }
}

/// Installation Qualification result over every probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallationQualification {
    /// Probes in execution order.
    pub probes: Vec<IqProbe>,
    /// `true` when no probe failed.
    pub passed: bool,
    /// `true` when the build carries no signed release manifest.
    pub non_production: bool,
    /// `PRODUCTION`, or `NON-PRODUCTION` when `non_production` is set.
    pub environment: &'static str,
}

impl InstallationQualification {
    /// Aggregates probe results into an IQ verdict.
    #[must_use]
    pub fn from_probes(probes: Vec<IqProbe>) -> Self {
        let passed = probes.iter().all(|p| p.status != ProbeStatus::Fail);
        let non_production = probes
            .iter()
            .any(|p| p.status == ProbeStatus::SkippedDevUnsigned);
        Self {
            probes,
            passed,
            non_production,
            environment: if non_production {
                "NON-PRODUCTION"
            } else {
                "PRODUCTION"
            },
        }
    }

    /// Lays the IQ out as a report with a countersignature block.
    ///
    /// `generated_at_utc` is the RFC 3339 run timestamp printed in the summary.
    #[must_use]
    pub fn to_compliance_report(&self, generated_at_utc: &str) -> ComplianceReport {
        let mut summary = vec![
            format!("Generated at (UTC): {generated_at_utc}"),
            format!("Environment: {}", self.environment),
            format!("Verdict: {}", verdict(self.passed)),
        ];
        if self.non_production {
            summary.push(
                "No signed release manifest: this installation is not qualified for production."
                    .to_owned(),
            );
        }
        let probes = self
            .probes
            .iter()
            .map(|p| {
                format!(
                    "{} {} [{}]: {}",
                    p.id,
                    p.name,
                    status_label(p.status),
                    p.detail
                )
            })
            .collect();
        ComplianceReport {
            title: "Installation Qualification (IQ) Report".to_owned(),
            banner: self
                .non_production
                .then(|| NON_PRODUCTION_BANNER.to_owned()),
            sections: vec![
                ReportSection {
                    heading: "Summary".to_owned(),
                    lines: summary,
                },
                ReportSection {
                    heading: "Probes".to_owned(),
                    lines: probes,
                },
                countersignature_section(),
            ],
        }
    }
}

pub(crate) const fn verdict(passed: bool) -> &'static str {
    if passed { "PASS" } else { "FAIL" }
}

const fn status_label(status: ProbeStatus) -> &'static str {
    match status {
        ProbeStatus::Pass => "PASS",
        ProbeStatus::Fail => "FAIL",
        ProbeStatus::Warn => "WARN",
        ProbeStatus::SkippedDevUnsigned => "SKIPPED_DEV_UNSIGNED",
    }
}

/// Release statement signed offline by the Zetik cold release root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    /// Released product name, for example `zetik-hub`.
    pub product: String,
    /// Released semantic version.
    pub version: String,
    /// Lowercase hexadecimal `SHA-512` of the released binary.
    pub binary_sha512: String,
}

/// Signed release manifest shipped beside a production binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEvidence {
    /// Exact JSON bytes of the [`ReleaseManifest`] covered by the signature.
    pub manifest_json: Vec<u8>,
    /// Composite signature under [`Domain::ColdRelease`].
    pub signature: CompositeSignature,
    /// Cold release root verifying key (`Ed25519 + SLH-DSA-SHA2-256s`).
    pub root_key: CompositeVerifyingKey,
}

/// Reports the `SHA-512` of the running binary (`IQ-01`).
#[must_use]
pub fn probe_binary_sha512(binary_sha512: &ContentHash) -> IqProbe {
    IqProbe::new(
        "IQ-01",
        "Binary SHA-512",
        ProbeStatus::Pass,
        format!("sha512={binary_sha512}"),
    )
}

/// Verifies the signed release manifest against the running binary (`IQ-02`).
///
/// Without evidence the probe is `SKIPPED_DEV_UNSIGNED`, which marks the whole IQ
/// as non-production.
#[must_use]
pub fn probe_release_manifest(
    evidence: Option<&ReleaseEvidence>,
    binary_sha512: &ContentHash,
) -> IqProbe {
    const ID: &str = "IQ-02";
    const NAME: &str = "Release manifest (Ed25519 + SLH-DSA-SHA2-256s)";
    let Some(evidence) = evidence else {
        return IqProbe::new(
            ID,
            NAME,
            ProbeStatus::SkippedDevUnsigned,
            "no signed release manifest: development build, NON-PRODUCTION",
        );
    };
    match check_release(evidence, binary_sha512) {
        Ok(manifest) => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Pass,
            format!(
                "{} {} signed by the cold release root, binary hash matches",
                manifest.product, manifest.version
            ),
        ),
        Err(reason) => IqProbe::new(ID, NAME, ProbeStatus::Fail, reason),
    }
}

fn check_release(
    evidence: &ReleaseEvidence,
    binary_sha512: &ContentHash,
) -> Result<ReleaseManifest, String> {
    if evidence.root_key.suite() != SuiteId::Ed25519SlhDsaSha2_256s {
        return Err(format!(
            "release root suite {} is not Ed25519 + SLH-DSA-SHA2-256s",
            evidence.root_key.suite()
        ));
    }
    evidence
        .root_key
        .verify(
            Domain::ColdRelease,
            &evidence.manifest_json,
            &evidence.signature,
        )
        .map_err(|err| format!("release signature rejected: {err}"))?;
    let manifest: ReleaseManifest = serde_json::from_slice(&evidence.manifest_json)
        .map_err(|err| format!("release manifest is malformed: {err}"))?;
    let measured = binary_sha512.to_string();
    if manifest.binary_sha512 != measured {
        return Err(format!(
            "binary hash {measured} differs from released {}",
            manifest.binary_sha512
        ));
    }
    Ok(manifest)
}

/// Checks `MemAvailable` from `/proc/meminfo` text against a floor in KiB (`IQ-03`).
#[must_use]
pub fn probe_memory(meminfo: &str, min_available_kib: u64) -> IqProbe {
    const ID: &str = "IQ-03";
    const NAME: &str = "Available RAM";
    let field = |name: &str| -> Option<u64> {
        meminfo.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            rest.split_whitespace().next()?.parse().ok()
        })
    };
    match (field("MemTotal"), field("MemAvailable")) {
        (Some(total), Some(available)) => {
            let status = if available >= min_available_kib {
                ProbeStatus::Pass
            } else {
                ProbeStatus::Fail
            };
            IqProbe::new(
                ID,
                NAME,
                status,
                format!(
                    "available={available} KiB total={total} KiB required>={min_available_kib} KiB"
                ),
            )
        }
        _ => IqProbe::new(ID, NAME, ProbeStatus::Fail, "unable to read /proc/meminfo"),
    }
}

/// Checks free disk space in bytes against a floor (`IQ-04`).
#[must_use]
pub fn probe_disk(available_bytes: Option<u64>, min_available_bytes: u64) -> IqProbe {
    const ID: &str = "IQ-04";
    const NAME: &str = "Free disk space";
    match available_bytes {
        Some(available) => IqProbe::new(
            ID,
            NAME,
            if available >= min_available_bytes {
                ProbeStatus::Pass
            } else {
                ProbeStatus::Fail
            },
            format!("available={available} B required>={min_available_bytes} B"),
        ),
        None => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Fail,
            "unable to stat the data volume",
        ),
    }
}

/// Reports the local clock synchronization state without any outbound call (`IQ-05`).
///
/// `synchronized` is `None` when no local time daemon exposes its state.
#[must_use]
pub fn probe_ntp(synchronized: Option<bool>) -> IqProbe {
    const ID: &str = "IQ-05";
    const NAME: &str = "Local NTP synchronization";
    match synchronized {
        Some(true) => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Pass,
            "local time daemon reports sync",
        ),
        Some(false) => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Fail,
            "local time daemon reports the clock is not synchronized",
        ),
        None => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Warn,
            "no local time daemon state found; no outbound NTP query is made",
        ),
    }
}

/// Re-parses the embedded `CycloneDX` SBOM and reports its digest (`IQ-10`).
#[must_use]
pub fn probe_sbom_integrity() -> IqProbe {
    const ID: &str = "IQ-10";
    const NAME: &str = "Embedded SBOM integrity";
    match embedded_sbom() {
        Ok(sbom) => IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Pass,
            format!(
                "CycloneDX {} {} {} with {} components, sha512={}",
                sbom.spec_version(),
                sbom.product_name(),
                sbom.product_version(),
                sbom.components().len(),
                sbom.sha512()
            ),
        ),
        Err(err) => IqProbe::new(ID, NAME, ProbeStatus::Fail, err.to_string()),
    }
}
