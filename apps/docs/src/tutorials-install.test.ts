import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const contentRoot = path.join(srcDir, "content/docs");

describe("Ticket #264 — Installation & Cold Root content verification", () => {
  it("uses verified v1.2.0 apt/dnf package repo URLs and Cold Root commands in EN and FR", () => {
    for (const prefix of ["", "fr"]) {
      const pkgDoc = fs.readFileSync(
        path.join(contentRoot, prefix, "install/linux-packages.mdx"),
        "utf-8",
      );
      expect(pkgDoc).toContain("v1.2.0");
      expect(pkgDoc).toContain("https://packages.zetik.io/community/gpg.asc");
      expect(pkgDoc).toContain("https://packages.zetik.io/community/apt stable main");
      expect(pkgDoc).toContain("https://packages.zetik.io/community/rpm/$basearch");

      const osDoc = fs.readFileSync(
        path.join(contentRoot, prefix, "install/zetik-os-appliance.mdx"),
        "utf-8",
      );
      expect(osDoc).toContain("zetik-image verify-release");
      expect(osDoc).toContain("zetik-cold-root-2026-v2.pub");
      expect(osDoc).toContain(".vhdx");
      expect(osDoc).toContain("zetik-os-community-1.2.0-x86_64.vhdx");
      expect(osDoc).toContain("Hyper-V");
      expect(osDoc).toContain("Secure Boot");
      expect(osDoc).toContain("UnifiedKernelImages=unsigned");
      expect(osDoc).toContain("qemu-img check");
      expect(osDoc).toContain("VirtualBox");
      expect(osDoc).toContain("XCP-ng");
      expect(osDoc).toContain("VMware");
      expect(osDoc).toContain(".xva");

      const airgapDoc = fs.readFileSync(
        path.join(contentRoot, prefix, "install/air-gapped-deployment.mdx"),
        "utf-8",
      );
      expect(airgapDoc).toContain("zetik-image verify-release");
      expect(airgapDoc).toContain("zetik-cold-root-2026-v2.pub");
      expect(airgapDoc).toContain("/api/v1/license/fountain/frames");
      expect(airgapDoc).toContain("/api/v1/assist/zdiag/export");
      expect(airgapDoc).toContain("/api/v1/airgap/zfix/preview");
    }
  });
});
