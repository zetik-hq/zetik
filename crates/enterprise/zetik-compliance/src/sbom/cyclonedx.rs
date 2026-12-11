//! Canonical `CycloneDX` 1.6 JSON model and the deterministic SBOM generator.
//!
//! Every wire struct declares its fields in lexicographic key order, so `serde_json`
//! emits sorted-key compact JSON regardless of map feature flags.

// Rust guideline compliant 2026-12-10

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::ComplianceError;
use crate::sbom::lockfile::{
    Ecosystem, LockedPackage, package_url, parse_cargo_lock, parse_pnpm_lock,
};

/// `CycloneDX` specification version emitted by the generator.
pub const CYCLONEDX_SPEC_VERSION: &str = "1.6";

/// SPDX license reference used by Zetik Enterprise crates (`LICENSE-COMMERCIAL`).
pub const COMMERCIAL_LICENSE_REF: &str = "LicenseRef-Zetik-Commercial";

/// SPDX license identifier of Zetik community components.
pub const COMMUNITY_LICENSE_ID: &str = "AGPL-3.0-only";

/// Property carrying the [`ComponentClassification`] label of a component.
pub const CLASSIFICATION_PROPERTY: &str = "zetik:classification";

/// Property carrying the [`Ecosystem`] label of a component.
pub const ECOSYSTEM_PROPERTY: &str = "zetik:ecosystem";

/// Open Core classification of an SBOM component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ComponentClassification {
    /// First-party community component under `AGPL-3.0-only`.
    Agpl3Only,
    /// First-party Zetik Enterprise component under the commercial license.
    Commercial,
    /// Third-party dependency.
    ThirdParty,
}

impl ComponentClassification {
    /// Returns the SBOM property label: `AGPL-3.0-only`, `Commercial`, or `ThirdParty`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agpl3Only => COMMUNITY_LICENSE_ID,
            Self::Commercial => "Commercial",
            Self::ThirdParty => "ThirdParty",
        }
    }

    /// Classifies a first-party component from its SPDX license expression.
    ///
    /// # Errors
    /// Returns [`ComplianceError::InvalidSbom`] unless the expression names exactly one of
    /// [`COMMUNITY_LICENSE_ID`] and [`COMMERCIAL_LICENSE_REF`].
    pub fn of_first_party(name: &str, license: Option<&str>) -> Result<Self, ComplianceError> {
        let license = license.unwrap_or_default();
        let tokens: BTreeSet<&str> = license
            .split(|ch: char| ch.is_whitespace() || ch == '(' || ch == ')')
            .filter(|token| !token.is_empty())
            .collect();
        match (
            tokens.contains(COMMUNITY_LICENSE_ID),
            tokens.contains(COMMERCIAL_LICENSE_REF),
        ) {
            (true, false) => Ok(Self::Agpl3Only),
            (false, true) => Ok(Self::Commercial),
            _ => Err(ComplianceError::InvalidSbom(format!(
                "first-party component {name} must be licensed {COMMUNITY_LICENSE_ID} or \
                 {COMMERCIAL_LICENSE_REF}, found {license:?}"
            ))),
        }
    }
}

/// First-party frontend workspace package, which `pnpm-lock.yaml` lists only by path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FirstPartyNpmPackage {
    /// Package name from its `package.json`, such as `@zetik/hub-ui`.
    pub name: String,
    /// Package version from its `package.json`.
    pub version: String,
}

/// Inputs of [`generate_cyclonedx_sbom`]: the two lockfiles plus collected license data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SbomSources {
    /// Name of the described product (`metadata.component.name`).
    pub product_name: String,
    /// Version of the described product.
    pub product_version: String,
    /// Content of the workspace `Cargo.lock`.
    pub cargo_lock: String,
    /// Content of the workspace `pnpm-lock.yaml`.
    pub pnpm_lock: String,
    /// First-party frontend workspace packages.
    pub first_party_npm: Vec<FirstPartyNpmPackage>,
    /// SPDX license expression per `purl`; a missing third-party entry omits `licenses`.
    pub licenses: BTreeMap<String, String>,
}

/// Generates canonical `CycloneDX` 1.6 JSON for every Rust and frontend component.
///
/// The output is compact sorted-key JSON with components ordered by `purl` and no
/// timestamp or random serial number, so equal inputs yield byte-identical output.
///
/// # Errors
/// Returns [`ComplianceError::InvalidSbom`] for malformed lockfiles, duplicate
/// components, or a first-party component without an `AGPL-3.0-only` or commercial license.
pub fn generate_cyclonedx_sbom(sources: &SbomSources) -> Result<Vec<u8>, ComplianceError> {
    let mut packages = parse_cargo_lock(&sources.cargo_lock)?;
    packages.extend(parse_pnpm_lock(&sources.pnpm_lock)?);
    packages.extend(sources.first_party_npm.iter().map(|package| LockedPackage {
        ecosystem: Ecosystem::Npm,
        name: package.name.clone(),
        version: package.version.clone(),
        first_party: true,
        platform_specific: false,
        hash: None,
    }));

    let mut components = BTreeMap::new();
    for package in packages {
        let purl = package.purl();
        let component = wire_component(&package, &purl, sources.licenses.get(&purl))?;
        if components.insert(purl.clone(), component).is_some() {
            return Err(ComplianceError::InvalidSbom(format!(
                "duplicate component {purl}"
            )));
        }
    }

    let bom = WireBom {
        bom_format: "CycloneDX".to_owned(),
        components: components.into_values().collect(),
        metadata: WireMetadata {
            component: WireProduct {
                bom_ref: package_url_generic(&sources.product_name, &sources.product_version),
                name: sources.product_name.clone(),
                kind: "application".to_owned(),
                version: sources.product_version.clone(),
            },
        },
        spec_version: CYCLONEDX_SPEC_VERSION.to_owned(),
        version: 1,
    };
    serde_json::to_vec(&bom)
        .map_err(|err| ComplianceError::InvalidSbom(format!("encoding failed: {err}")))
}

fn package_url_generic(name: &str, version: &str) -> String {
    package_url(Ecosystem::Cargo, name, version).replacen("pkg:cargo/", "pkg:generic/", 1)
}

fn wire_component(
    package: &LockedPackage,
    purl: &str,
    license: Option<&String>,
) -> Result<WireComponent, ComplianceError> {
    let license = license.map(|raw| normalize_license(raw));
    let classification = if package.first_party {
        ComponentClassification::of_first_party(&package.name, license.as_deref())?
    } else {
        ComponentClassification::ThirdParty
    };
    let (group, name) = match package.ecosystem {
        Ecosystem::Npm if package.name.starts_with('@') => package
            .name
            .split_once('/')
            .map_or((None, package.name.clone()), |(scope, name)| {
                (Some(scope.to_owned()), name.to_owned())
            }),
        _ => (None, package.name.clone()),
    };
    Ok(WireComponent {
        bom_ref: purl.to_owned(),
        group,
        hashes: package.hash.as_ref().map(|hash| {
            vec![WireHash {
                alg: hash.algorithm.as_str().to_owned(),
                content: hash.hex.clone(),
            }]
        }),
        licenses: license.map(|expression| vec![WireLicense { expression }]),
        name,
        properties: vec![
            WireProperty {
                name: CLASSIFICATION_PROPERTY.to_owned(),
                value: classification.as_str().to_owned(),
            },
            WireProperty {
                name: ECOSYSTEM_PROPERTY.to_owned(),
                value: package.ecosystem.as_str().to_owned(),
            },
        ],
        purl: purl.to_owned(),
        kind: "library".to_owned(),
        version: package.version.clone(),
    })
}

/// Rewrites the legacy Cargo `MIT/Apache-2.0` separator as an SPDX `OR`.
fn normalize_license(raw: &str) -> String {
    raw.split('/')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" OR ")
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireBom {
    #[serde(rename = "bomFormat")]
    pub(crate) bom_format: String,
    pub(crate) components: Vec<WireComponent>,
    pub(crate) metadata: WireMetadata,
    #[serde(rename = "specVersion")]
    pub(crate) spec_version: String,
    pub(crate) version: u32,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireMetadata {
    pub(crate) component: WireProduct,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireProduct {
    #[serde(rename = "bom-ref")]
    pub(crate) bom_ref: String,
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) version: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireComponent {
    #[serde(rename = "bom-ref")]
    pub(crate) bom_ref: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) hashes: Option<Vec<WireHash>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) licenses: Option<Vec<WireLicense>>,
    pub(crate) name: String,
    pub(crate) properties: Vec<WireProperty>,
    pub(crate) purl: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) version: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireHash {
    pub(crate) alg: String,
    pub(crate) content: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireLicense {
    pub(crate) expression: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WireProperty {
    pub(crate) name: String,
    pub(crate) value: String,
}
