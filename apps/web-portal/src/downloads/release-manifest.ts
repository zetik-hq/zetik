import rawManifest from "./release-manifest.json";

export type ReleaseArtifactCategory =
  | "appliance"
  | "edge_binary"
  | "erp_addon"
  | "documentation";
export type ReleaseArtifactArch = "x86_64" | "ARM64" | "noarch";

export interface ColdRootInfo {
  keyId: string;
  suite: string;
  standard: string;
  sha512Fingerprint: string;
  publicKeyPath: string;
}

export interface ReleaseArtifact {
  id: string;
  category: ReleaseArtifactCategory;
  name: string;
  nameFr: string;
  fileName: string;
  format: string;
  arch: ReleaseArtifactArch;
  sizeLabel: string;
  license: string;
  targetSummary: string;
  targetSummaryFr: string;
  downloadPath: string;
  sha512: string;
}

export interface Nis2ComplianceRow {
  id: string;
  requirementEn: string;
  requirementFr: string;
  responseEn: string;
  responseFr: string;
  proofEn: string;
  proofFr: string;
}

export interface ReleaseManifest {
  manifestVersion: string;
  releaseVersion: string;
  releaseDate: string;
  channel: string;
  coldRoot: ColdRootInfo;
  artifacts: readonly ReleaseArtifact[];
  nis2ComplianceMatrix: readonly Nis2ComplianceRow[];
}

const SHA512_HEX_RE = /^[0-9a-f]{128}$/;

/** Statically bundled versioned release manifest — zero runtime network fetches. */
export const RELEASE_MANIFEST: ReleaseManifest = rawManifest as ReleaseManifest;

/**
 * Validates structural, cryptographic-format, and air-gap invariants of a release manifest.
 * Returns an empty array when valid.
 */
export function validateReleaseManifest(manifest: ReleaseManifest): string[] {
  const errors: string[] = [];

  if (!manifest.manifestVersion || !manifest.releaseVersion) {
    errors.push("Manifest must declare manifestVersion and releaseVersion.");
  }
  if (!SHA512_HEX_RE.test(manifest.coldRoot.sha512Fingerprint)) {
    errors.push("Cold Root fingerprint must be a 128-character lowercase hex SHA-512 digest.");
  }
  if (!manifest.coldRoot.publicKeyPath.startsWith("/") || /^https?:\/\//i.test(manifest.coldRoot.publicKeyPath)) {
    errors.push("Cold Root publicKeyPath must be a root-relative air-gap path.");
  }

  for (const artifact of manifest.artifacts) {
    if (!SHA512_HEX_RE.test(artifact.sha512)) {
      errors.push(`Artifact ${artifact.id} has invalid SHA-512 checksum format.`);
    }
    if (!artifact.downloadPath.startsWith("/") || /^https?:\/\//i.test(artifact.downloadPath)) {
      errors.push(`Artifact ${artifact.id} downloadPath must be a root-relative air-gap path.`);
    }
  }

  if (manifest.nis2ComplianceMatrix.length === 0) {
    errors.push("NIS2/ANSSI compliance matrix must contain at least one entry.");
  }

  return errors;
}
