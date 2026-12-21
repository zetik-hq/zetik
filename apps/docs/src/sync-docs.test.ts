import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { rewriteMarkdownLinks, syncDocs } from "../scripts/sync-docs-core.mjs";

const REPO_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);

describe("sync-docs-core", () => {
  it("rewrites relative markdown links for migrate routes, points ops/adr/root files at the public mirror, and preserves fenced code blocks", () => {
    const input = [
      "See [Cold Root](../ops/cold-root-ceremony.md#step-1) and [Support](../migrate/support-matrix.md).",
      "Also read [ADR 0005](../adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic.md#context).",
      "Policy lives in [Security](../SECURITY.md) and [External](https://zetik.io).",
      "```md",
      "[Untouched](../ops/cold-root-ceremony.md)",
      "```",
    ].join("\n");

    const output = rewriteMarkdownLinks(input, "migrate");
    expect(output).toContain(
      "[Cold Root](https://github.com/zetik-hq/zetik/blob/main/docs/ops/cold-root-ceremony.md#step-1)",
    );
    expect(output).toContain("[Support](/migrate/support-matrix/)");
    expect(output).toContain(
      "[ADR 0005](https://github.com/zetik-hq/zetik/blob/main/docs/adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic.md#context)",
    );
    expect(output).toContain(
      "[Security](https://github.com/zetik-hq/zetik/blob/main/SECURITY.md)",
    );
    expect(output).toContain("[External](https://zetik.io)");
    expect(output).toContain("[Untouched](../ops/cold-root-ceremony.md)");
  });

  it("syncs migrate only, skips ops and adr, and removes previously synced ops/adr/stale files", () => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-docs-sync-"));
    try {
      const repoRoot = path.join(tmpRoot, "repo");
      const contentDir = path.join(tmpRoot, "content");

      fs.mkdirSync(path.join(repoRoot, "docs/ops"), { recursive: true });
      fs.mkdirSync(path.join(repoRoot, "docs/migrate"), { recursive: true });
      fs.mkdirSync(path.join(repoRoot, "docs/adr"), { recursive: true });

      fs.writeFileSync(
        path.join(repoRoot, "docs/ops/sample-runbook.md"),
        "# Sample Ops Runbook\n\nInternal runbook steps.\n",
        "utf-8",
      );
      fs.writeFileSync(
        path.join(repoRoot, "docs/migrate/sample-mig.md"),
        "# Legacy Import Guide\n\nCovers ZPL II and TSPL2. See [Cold Root](../ops/sample-runbook.md) and [ADR](../adr/0001-sample-decision.md).\n",
        "utf-8",
      );
      fs.writeFileSync(
        path.join(repoRoot, "docs/adr/0001-sample-decision.md"),
        "---\nstatus: accepted\n---\n\n# Sample Decision Title\n\nFirst paragraph explains why.\n",
        "utf-8",
      );

      // Seed previously synced ops/, adr/, and stale migrate files to verify cleanup.
      fs.mkdirSync(path.join(contentDir, "ops"), { recursive: true });
      fs.writeFileSync(
        path.join(contentDir, "ops/stale.md"),
        "---\ntitle: Stale\n---\n",
        "utf-8",
      );
      fs.mkdirSync(path.join(contentDir, "adr"), { recursive: true });
      fs.writeFileSync(
        path.join(contentDir, "adr/0001-sample-decision.md"),
        "---\ntitle: Stale ADR\n---\n",
        "utf-8",
      );
      fs.writeFileSync(
        path.join(contentDir, "adr/index.md"),
        "---\ntitle: ADR Index\n---\n",
        "utf-8",
      );
      fs.mkdirSync(path.join(contentDir, "migrate"), { recursive: true });
      fs.writeFileSync(
        path.join(contentDir, "migrate/stale-mig.md"),
        "---\ntitle: Stale Mig\n---\n",
        "utf-8",
      );

      const summary = syncDocs({ repoRoot, contentDocsDir: contentDir });
      expect(summary).toEqual({ migrate: ["sample-mig"] });

      expect(fs.existsSync(path.join(contentDir, "ops"))).toBe(false);
      expect(fs.existsSync(path.join(contentDir, "adr"))).toBe(false);
      expect(fs.existsSync(path.join(contentDir, "migrate/stale-mig.md"))).toBe(false);

      const migOut = fs.readFileSync(
        path.join(contentDir, "migrate/sample-mig.md"),
        "utf-8",
      );
      expect(migOut).toContain('title: "Legacy Import Guide"');
      expect(migOut).toContain("description:");
      expect(migOut).not.toContain("\n# Legacy Import Guide\n");
      expect(migOut).toContain(
        "[Cold Root](https://github.com/zetik-hq/zetik/blob/main/docs/ops/sample-runbook.md)",
      );
      expect(migOut).toContain(
        "[ADR](https://github.com/zetik-hq/zetik/blob/main/docs/adr/0001-sample-decision.md)",
      );
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  it("deterministically syncs real repository docs/migrate and copies zero ops or adr files", () => {
    const tmpA = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-real-sync-a-"));
    const tmpB = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-real-sync-b-"));
    try {
      const sumA = syncDocs({ repoRoot: REPO_ROOT, contentDocsDir: tmpA });
      const sumB = syncDocs({ repoRoot: REPO_ROOT, contentDocsDir: tmpB });

      expect(sumA).toEqual(sumB);
      expect(sumA).toEqual({ migrate: ["batch-import", "support-matrix"] });
      expect(fs.existsSync(path.join(tmpA, "ops"))).toBe(false);
      expect(fs.existsSync(path.join(tmpA, "adr"))).toBe(false);
      expect(fs.existsSync(path.join(tmpA, "migrate/batch-import.md"))).toBe(true);
      expect(fs.existsSync(path.join(tmpA, "migrate/support-matrix.md"))).toBe(true);
    } finally {
      fs.rmSync(tmpA, { recursive: true, force: true });
      fs.rmSync(tmpB, { recursive: true, force: true });
    }
  });
});
