import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const contentRoot = path.join(srcDir, "content/docs");
const { version } = JSON.parse(fs.readFileSync(path.join(srcDir, "../package.json"), "utf-8")) as {
  version: string;
};

describe("Ticket #264 — Installation & Cold Root content verification", () => {
  it("names the product version of this source tree in every install file name and command", () => {
    for (const prefix of ["", "fr"]) {
      for (const page of ["docker-and-binaries", "zetik-os-appliance", "air-gapped-deployment"]) {
        const file = path.join(contentRoot, prefix, "install", `${page}.mdx`);
        const named = [
          ...fs
            .readFileSync(file, "utf-8")
            .matchAll(/(?:zetik[a-z-]*-v?|\bv|ZETIK_VERSION=)(\d+\.\d+\.\d+)/g),
        ].map((match) => match[1]);
        expect(named.length, `${file} must name release files`).toBeGreaterThan(0);
        expect([...new Set(named)], file).toEqual([version]);
      }
    }
  });

  it("installs zetik-edge from the folder that its archive contains", () => {
    const base = `zetik-edge-${version}-x86_64-unknown-linux-musl`;
    for (const prefix of ["", "fr"]) {
      const page = fs.readFileSync(
        path.join(contentRoot, prefix, "install/docker-and-binaries.mdx"),
        "utf-8",
      );
      expect(page).toContain(`tar --zstd -xf ${base}.tar.zst`);
      expect(page).toContain(`sudo install -m 0755 ${base}/zetik-edge /usr/local/bin/zetik-edge`);
    }
  });

  it("uses verified apt/dnf package repo URLs and Cold Root commands in EN and FR", () => {
    for (const prefix of ["", "fr"]) {
      const pkgDoc = fs.readFileSync(
        path.join(contentRoot, prefix, "install/linux-packages.mdx"),
        "utf-8",
      );
      // The repository is synced after each release, so this page must not promise a version.
      expect(pkgDoc).not.toMatch(/\bv\d+\.\d+\.\d+\b/);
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
      expect(osDoc).toContain(`zetik-os-community-${version}-x86_64.vhdx`);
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

describe("Ticket #323 — XCP-ng `.ova` import instructions", () => {
  const OFFICIAL_FORMAT_STATEMENT = {
    "": "The `.ova` is the official Zetik OS format for XCP-ng. No `.xva` file is required.",
    fr: "Le `.ova` est le format officiel de Zetik OS pour XCP-ng. Aucun fichier `.xva` n'est requis.",
  };
  const UNTESTED_STATEMENT = {
    "": "neither import route has been run on a real XCP-ng host. The `xe` sequence is assembled from separate command references and is untested end to end.",
    fr: "aucune des deux méthodes d'import n'a été exécutée sur un hôte XCP-ng réel. La séquence `xe` est assemblée à partir de références de commandes distinctes et n'a pas été testée de bout en bout.",
  };
  const TEMPLATE_SUPPORT_STATEMENT = {
    "": 'XenServer does not support VMs made from the "Other install media" template',
    fr: "XenServer ne prend pas en charge les VM créées avec le modèle « Other install media »",
  };
  const REFERENCE_FORMAT_STATEMENT = {
    "": "Official Zetik OS format for XCP-ng, VMware, and VirtualBox",
    fr: "Format officiel de Zetik OS pour XCP-ng, VMware et VirtualBox",
  };

  function xcpNgTab(prefix: "" | "fr"): string {
    const source = fs.readFileSync(
      path.join(contentRoot, prefix, "install/zetik-os-appliance.mdx"),
      "utf-8",
    );
    const tab = /<TabItem label="XCP-ng \(\.ova\)">([\s\S]*?)<\/TabItem>/.exec(source);
    if (!tab?.[1]) {
      throw new Error(`No XCP-ng tab in the ${prefix || "en"} appliance guide`);
    }
    return tab[1];
  }

  function shellBlocks(tab: string): string[] {
    return [...tab.matchAll(/```bash\n([\s\S]*?)```/g)].map((match) =>
      (match[1] ?? "").replace(/^ +/gm, "").trim(),
    );
  }

  it.each(["", "fr"] as const)("states the official format and covers both routes (%j)", (prefix) => {
    const tab = xcpNgTab(prefix);
    expect(tab).toContain(OFFICIAL_FORMAT_STATEMENT[prefix]);
    expect(tab).toContain("Xen Orchestra");
    expect(tab).toContain("**Import → VM**");
    expect(tab).toContain("UEFI");
    expect(tab).toContain("https://docs.xcp-ng.org/vms/import-export/");
    // Source of the sentence about the lost BIOS or UEFI setting.
    expect(tab).toContain("https://docs.xcp-ng.org/installation/migrate-to-xcp-ng/");
    expect(tab).toContain("https://docs.xcp-ng.org/appendix/cli_reference/");
  });

  it.each(["", "fr"] as const)("says what was never run and what XenServer does not support (%j)", (prefix) => {
    const tab = xcpNgTab(prefix);
    expect(tab).toContain(UNTESTED_STATEMENT[prefix]);
    expect(tab).not.toMatch(/not measured in CI|pas mesuré en CI/);
    expect(tab).toContain(TEMPLATE_SUPPORT_STATEMENT[prefix]);
    expect(tab).toContain("https://docs.xenserver.com/en-us/xenserver/8/vms/linux");
  });

  it("sets the four VM memory limits in bytes, since no vendor page documents a suffix for that command", () => {
    const commands = shellBlocks(xcpNgTab("")).join("\n");
    const limits = /xe vm-memory-limits-set [^\n]*\\\n[^\n]*/.exec(commands)?.[0] ?? "";
    expect([...limits.matchAll(/((?:static|dynamic)-(?:min|max))=(\S+)/g)].map((m) => m.slice(1))).toEqual([
      ["static-min", "1073741824"],
      ["dynamic-min", "1073741824"],
      ["dynamic-max", "1073741824"],
      ["static-max", "1073741824"],
    ]);
  });

  it.each(["", "fr"] as const)("calls the `.ova` the Zetik OS format in the reference table (%j)", (prefix) => {
    const reference = fs.readFileSync(
      path.join(contentRoot, prefix, "reference/architecture-and-storage.mdx"),
      "utf-8",
    );
    expect(reference).toContain(REFERENCE_FORMAT_STATEMENT[prefix]);
  });

  it("gives the same `xe` commands in EN and FR, in the order the host needs them", () => {
    const commands = shellBlocks(xcpNgTab("")).join("\n");
    expect(shellBlocks(xcpNgTab("fr")).join("\n")).toBe(commands);

    const steps = [
      "tar -xf ",
      "qemu-img convert -f vmdk -O raw ",
      "xe vdi-create ",
      "xe vdi-import ",
      "xe vm-install ",
      "HVM-boot-params:firmware=uefi",
      "xe vbd-create ",
      "xe vif-create ",
      "xe vm-start ",
    ].map((step) => commands.indexOf(step));
    expect(steps).not.toContain(-1);
    expect(steps).toEqual([...steps].sort((a, b) => a - b));
  });

  it("never feeds the `.ova` to `xe vm-import`, which only documents `.xva`", () => {
    for (const prefix of ["", "fr"] as const) {
      expect(shellBlocks(xcpNgTab(prefix)).join("\n")).not.toContain("vm-import");
    }
  });
});
