import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  COMMUNITY_PACKAGE_REPOS,
  COMMUNITY_PACKAGE_REPO_BASE_URL,
  COMMUNITY_PACKAGE_REPO_GPG_KEY_URL,
} from "./package-repo.js";
import {
  RELEASE_MANIFEST,
  validateReleaseManifest,
  type ReleaseManifest,
} from "./release-manifest.js";

const SHA512_HEX_RE = /^[0-9a-f]{128}$/;

function loadManifestUnderTest(): ReleaseManifest {
  const overridePath = process.env.ZETIK_SEALED_MANIFEST_PATH;
  if (overridePath) {
    return JSON.parse(readFileSync(overridePath, "utf8")) as ReleaseManifest;
  }
  return RELEASE_MANIFEST;
}

describe("Static Air-Gap Download Center release manifest", () => {
  const manifestUnderTest = loadManifestUnderTest();

  it("passes structural, cryptographic-format, and air-gap validation", () => {
    const errors = validateReleaseManifest(manifestUnderTest);
    expect(errors).toEqual([]);
  });

  it("includes Zetik OS Appliance (.ova, .qcow2, .img.zst for x86_64 & ARM64), zetik-edge static binaries, and External ERP Addons (Odoo, ERPNext, Dolibarr)", () => {
    const appliances = manifestUnderTest.artifacts.filter((a) => a.category === "appliance");
    expect(appliances.some((a) => a.format === ".ova" && a.arch === "x86_64")).toBe(true);
    expect(appliances.some((a) => a.format === ".qcow2" && a.arch === "x86_64")).toBe(true);
    expect(appliances.some((a) => a.format === ".qcow2" && a.arch === "ARM64")).toBe(true);
    expect(appliances.some((a) => a.format === ".img.zst" && a.arch === "x86_64")).toBe(true);
    expect(appliances.some((a) => a.format === ".img.zst" && a.arch === "ARM64")).toBe(true);

    const edgeBinaries = manifestUnderTest.artifacts.filter((a) => a.category === "edge_binary");
    expect(edgeBinaries.some((a) => a.arch === "x86_64" && a.fileName.includes("musl"))).toBe(true);
    expect(edgeBinaries.some((a) => a.arch === "ARM64" && a.fileName.includes("musl"))).toBe(true);

    const erpAddons = manifestUnderTest.artifacts.filter((a) => a.category === "erp_addon");
    expect(erpAddons.some((a) => a.id.includes("odoo"))).toBe(true);
    expect(erpAddons.some((a) => a.id.includes("erpnext"))).toBe(true);
    expect(erpAddons.some((a) => a.id.includes("dolibarr"))).toBe(true);
  });

  it("provides valid 128-hex SHA-512 checksums, Cold Root Ed25519+SLH-DSA fingerprint, 6 NIS2/ANSSI PQC rows, and zero external URLs", () => {
    expect(manifestUnderTest.coldRoot.suite).toBe("Ed25519 + SLH-DSA-SHA2-256s");
    expect(SHA512_HEX_RE.test(manifestUnderTest.coldRoot.sha512Fingerprint)).toBe(true);

    expect(manifestUnderTest.nis2ComplianceMatrix).toHaveLength(6);
    for (const artifact of manifestUnderTest.artifacts) {
      expect(SHA512_HEX_RE.test(artifact.sha512)).toBe(true);
      expect(artifact.downloadPath.startsWith("/")).toBe(true);
      expect(artifact.downloadPath).not.toMatch(/^https?:\/\//i);
    }
  });

  it("rejects malformed manifests with external URLs or truncated SHA-512 digests", () => {
    const firstArtifact = manifestUnderTest.artifacts[0];
    expect(firstArtifact).toBeDefined();
    if (!firstArtifact) {
      return;
    }
    const broken: ReleaseManifest = {
      ...manifestUnderTest,
      artifacts: [
        {
          ...firstArtifact,
          sha512: "deadbeef",
          downloadPath: "https://cdn.example.com/bad.ova",
        },
      ],
    };
    const errors = validateReleaseManifest(broken);
    expect(errors.length).toBeGreaterThanOrEqual(2);
    expect(errors.some((e) => e.includes("SHA-512"))).toBe(true);
    expect(errors.some((e) => e.includes("air-gap"))).toBe(true);
  });

  it("validates documentation category artifacts and rejects malformed entries", () => {
    const validSha = "b".repeat(128);
    const withDocs: ReleaseManifest = {
      ...manifestUnderTest,
      artifacts: [
        ...manifestUnderTest.artifacts,
        {
          id: "zetik-docs-offline",
          category: "documentation",
          name: "Zetik Offline Documentation (EN / FR + Pagefind)",
          nameFr: "Documentation hors-ligne Zetik (EN / FR + Pagefind)",
          fileName: "zetik-docs-1.2.0.tar.gz",
          format: ".tar.gz",
          arch: "noarch",
          sizeLabel: "4.2 MiB",
          license: "AGPL-3.0-only",
          targetSummary:
            "Self-contained bilingual EN/FR documentation with offline Pagefind search and local fonts",
          targetSummaryFr:
            "Documentation bilingue EN/FR autonome avec recherche Pagefind hors-ligne et polices locales",
          downloadPath: "/releases/v1.2.0/zetik-docs-1.2.0.tar.gz",
          sha512: validSha,
        },
      ],
    };
    expect(validateReleaseManifest(withDocs)).toEqual([]);

    const badDocs: ReleaseManifest = {
      ...withDocs,
      artifacts: [
        {
          ...(withDocs.artifacts.at(-1) as ReleaseManifest["artifacts"][number]),
          sha512: "not-hex",
          downloadPath: "https://cdn.example.com/zetik-docs-1.2.0.tar.gz",
        },
      ],
    };
    const badErrors = validateReleaseManifest(badDocs);
    expect(badErrors.some((e) => e.includes("SHA-512"))).toBe(true);
    expect(badErrors.some((e) => e.includes("air-gap"))).toBe(true);
  });

  it("exposes signed Community apt and dnf repository setup instructions pointing to packages.zetik.io/community", () => {
    expect(COMMUNITY_PACKAGE_REPO_BASE_URL).toBe("https://packages.zetik.io/community");
    expect(COMMUNITY_PACKAGE_REPO_GPG_KEY_URL).toBe("https://packages.zetik.io/community/gpg.asc");

    const apt = COMMUNITY_PACKAGE_REPOS.find((entry) => entry.id === "apt");
    const dnf = COMMUNITY_PACKAGE_REPOS.find((entry) => entry.id === "dnf");
    expect(apt).toBeDefined();
    expect(dnf).toBeDefined();

    if (apt) {
      expect(apt.commands).toContain("https://packages.zetik.io/community/gpg.asc");
      expect(apt.commands).toContain(
        "deb [signed-by=/etc/apt/keyrings/zetik-community.asc] https://packages.zetik.io/community/apt stable main",
      );
      expect(apt.commands).toContain("apt-get update");
      expect(apt.commands).toContain("apt-get install -y zetik-edge");
    }

    if (dnf) {
      expect(dnf.commands).toContain("/etc/yum.repos.d/zetik-community.repo");
      expect(dnf.commands).toContain("baseurl=https://packages.zetik.io/community/rpm/$basearch");
      expect(dnf.commands).toContain("gpgcheck=0");
      expect(dnf.commands).toContain("repo_gpgcheck=1");
      expect(dnf.commands).toContain("gpgkey=https://packages.zetik.io/community/gpg.asc");
      expect(dnf.commands).toContain("dnf makecache");
      expect(dnf.commands).toContain("dnf install -y zetik-edge");
    }
  });
});
