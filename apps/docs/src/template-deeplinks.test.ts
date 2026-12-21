import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  STUDIO_BASE_URL,
  TEMPLATE_ID_MAX_LENGTH,
  buildStudioTemplateHref,
  isValidTemplateIdFormat,
  loadCanonicalTemplateIds,
} from "../scripts/template-catalog.mjs";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(srcDir, "../../..");

const contentRoot = path.join(srcDir, "content/docs");

const JOURNEY_SECTIONS = [
  "install",
  "connect-a-printer",
  "design-a-label",
  "print",
  "supervise",
  "connect-your-erp-or-machines",
  "move-from-your-old-labels",
  "use-cases",
  "reference",
  "contribute",
] as const;

const STUDIO_CARD_SECTIONS = new Set<string>([
  "design-a-label",
  "print",
  "supervise",
  "move-from-your-old-labels",
  "use-cases",
]);

function parseFrontmatterTemplateId(markdown: string, fileLabel: string): string | undefined {
  const normalized = markdown.replace(/\r\n/g, "\n");
  if (!normalized.startsWith("---\n")) {
    return undefined;
  }
  const endIdx = normalized.indexOf("\n---\n", 4);
  if (endIdx === -1) {
    throw new Error(`Unterminated frontmatter in ${fileLabel}`);
  }
  const fmLines = normalized.slice(4, endIdx).split("\n");
  const matches: string[] = [];
  for (const line of fmLines) {
    // Only match top-level `templateId:` (ignore indented nested keys).
    const m = /^templateId:\s*(.*)$/.exec(line);
    if (m && m[1] !== undefined) {
      const raw = m[1].trim();
      const unquoted =
        (raw.startsWith('"') && raw.endsWith('"')) ||
        (raw.startsWith("'") && raw.endsWith("'"))
          ? raw.slice(1, -1)
          : raw;
      matches.push(unquoted);
    }
  }
  if (matches.length > 1) {
    throw new Error(`Duplicate templateId frontmatter keys in ${fileLabel}`);
  }
  return matches[0];
}

function listDocFiles(dir: string): string[] {
  if (!fs.existsSync(dir)) {
    return [];
  }
  return fs
    .readdirSync(dir)
    .filter((name) => name.endsWith(".mdx") || name.endsWith(".md"))
    .sort();
}

describe("EN/FR docs frontmatter templateId parity and manifest allowlist", () => {
  it("maps applicable EN and FR tutorials/guides identically to canonical 25-template IDs", () => {
    const allowedIds = loadCanonicalTemplateIds(repoRoot);
    expect(allowedIds.size).toBe(25);

    const mappedPages: Array<{ page: string; templateId: string }> = [];
    const unmappedTutorialOrGuidePages: string[] = [];

    for (const section of JOURNEY_SECTIONS) {
      const enDir = path.join(contentRoot, section);
      const frDir = path.join(contentRoot, "fr", section);
      const files = listDocFiles(enDir);

      for (const file of files) {
        const rel = `${section}/${file}`;
        const enId = parseFrontmatterTemplateId(
          fs.readFileSync(path.join(enDir, file), "utf-8"),
          `EN ${rel}`,
        );
        const frId = parseFrontmatterTemplateId(
          fs.readFileSync(path.join(frDir, file), "utf-8"),
          `FR ${rel}`,
        );

        expect(frId, `EN/FR templateId mismatch on ${rel}`).toBe(enId);

        const isStudioCardPage = STUDIO_CARD_SECTIONS.has(section) && file !== "index.mdx";
        if (enId !== undefined) {
          expect(
            isStudioCardPage,
            `templateId is only rendered on Studio-card journey pages, found on ${rel}`,
          ).toBe(true);
          expect(
            allowedIds.has(enId),
            `templateId "${enId}" on ${rel} is missing from templates-catalog/manifest.json`,
          ).toBe(true);
          mappedPages.push({ page: rel, templateId: enId });
        } else if (isStudioCardPage) {
          unmappedTutorialOrGuidePages.push(rel);
        }
      }
    }

    expect(mappedPages).toEqual([
      { page: "design-a-label/check-barcode-quality.mdx", templateId: "agrifood-fresh-weight-price-60x80" },
      { page: "design-a-label/studio-quickstart.mdx", templateId: "logistics-gs1-a5-pallet" },
      { page: "print/print-your-first-label.mdx", templateId: "agrifood-fresh-weight-price-60x80" },
      { page: "print/station-quickstart.mdx", templateId: "agrifood-fresh-weight-price-60x80" },
      { page: "use-cases/eu-inco-agrifood.mdx", templateId: "agrifood-fresh-weight-price-60x80" },
      { page: "use-cases/gs1-sunrise-2027.mdx", templateId: "logistics-case-gs1-128" },
      { page: "use-cases/regulated-compliance.mdx", templateId: "chemicals-ghs-clp-drum-200l" },
    ]);
    expect(unmappedTutorialOrGuidePages).toEqual([
      "print/edge-quickstart.mdx",
      "supervise/hub-quickstart.mdx",
      "supervise/monitor-a-site.mdx",
      "move-from-your-old-labels/zetik-migrate.mdx",
      "use-cases/uhf-rain-rfid.mdx",
    ]);
  });

  it("rejects frontmatter templateId values missing from the canonical 25-template manifest", () => {
    const allowedIds = loadCanonicalTemplateIds(repoRoot);
    const fakeDoc = "---\ntitle: Bad\ntemplateId: nonexistent-template-999\n---\n\nBody.\n";
    const parsed = parseFrontmatterTemplateId(fakeDoc, "synthetic.mdx");
    expect(parsed).toBe("nonexistent-template-999");
    expect(allowedIds.has(parsed ?? "")).toBe(false);
    expect(() => buildStudioTemplateHref(parsed, allowedIds)).toThrow(/Unknown Studio templateId/);
  });
});

function writeJson(filePath: string, value: unknown): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, JSON.stringify(value), "utf-8");
}

describe("template-catalog helper", () => {
  it("loads all 25 canonical template IDs from templates-catalog/manifest.json", () => {
    const ids = loadCanonicalTemplateIds(repoRoot);
    expect(ids.size).toBe(25);
    expect(ids.has("logistics-gs1-a5-pallet")).toBe(true);
    expect(ids.has("logistics-case-gs1-128")).toBe(true);
    expect(ids.has("agrifood-fresh-weight-price-60x80")).toBe(true);
    expect(ids.has("chemicals-ghs-clp-drum-200l")).toBe(true);
    expect(ids.has("healthcare-pharma-fmd-unit-pack")).toBe(true);
    expect(ids.has("constructor")).toBe(false);
  });

  it("fails closed when the manifest is missing, malformed, empty, or contains invalid/duplicate IDs", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-docs-catalog-"));
    try {
      expect(() => loadCanonicalTemplateIds(path.join(tmp, "missing"))).toThrow();

      const badJsonRoot = path.join(tmp, "bad-json");
      fs.mkdirSync(path.join(badJsonRoot, "templates-catalog"), { recursive: true });
      fs.writeFileSync(
        path.join(badJsonRoot, "templates-catalog/manifest.json"),
        "{not-json",
        "utf-8",
      );
      expect(() => loadCanonicalTemplateIds(badJsonRoot)).toThrow();

      const emptyRoot = path.join(tmp, "empty");
      writeJson(path.join(emptyRoot, "templates-catalog/manifest.json"), { templates: [] });
      expect(() => loadCanonicalTemplateIds(emptyRoot)).toThrow();

      const dupRoot = path.join(tmp, "dup");
      writeJson(path.join(dupRoot, "templates-catalog/manifest.json"), {
        templates: [{ id: "abc-123" }, { id: "abc-123" }],
      });
      expect(() => loadCanonicalTemplateIds(dupRoot)).toThrow();

      const invalidIdRoot = path.join(tmp, "invalid-id");
      writeJson(path.join(invalidIdRoot, "templates-catalog/manifest.json"), {
        templates: [{ id: "Bad_ID" }],
      });
      expect(() => loadCanonicalTemplateIds(invalidIdRoot)).toThrow();
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("validates template ID format strictly against [a-z0-9-] and max length 128", () => {
    expect(isValidTemplateIdFormat("logistics-gs1-a5-pallet")).toBe(true);
    expect(isValidTemplateIdFormat("a".repeat(TEMPLATE_ID_MAX_LENGTH))).toBe(true);
    expect(isValidTemplateIdFormat("a".repeat(TEMPLATE_ID_MAX_LENGTH + 1))).toBe(false);
    expect(isValidTemplateIdFormat("")).toBe(false);
    expect(isValidTemplateIdFormat("Uppercase")).toBe(false);
    expect(isValidTemplateIdFormat("has space")).toBe(false);
    expect(isValidTemplateIdFormat("has_underscore")).toBe(false);
    expect(isValidTemplateIdFormat("../manifest")).toBe(false);
    expect(isValidTemplateIdFormat(null)).toBe(false);
    expect(isValidTemplateIdFormat(undefined)).toBe(false);
  });

  it("builds bare studio URL when templateId is absent and ?template=<id> when valid", () => {
    const allowed = new Set(["logistics-gs1-a5-pallet"]);
    expect(buildStudioTemplateHref(undefined, allowed)).toBe(STUDIO_BASE_URL);
    expect(buildStudioTemplateHref(undefined)).toBe("https://studio.zetik.io");
    expect(buildStudioTemplateHref("logistics-gs1-a5-pallet", allowed)).toBe(
      "https://studio.zetik.io/?template=logistics-gs1-a5-pallet",
    );
    expect(() => buildStudioTemplateHref("", allowed)).toThrow();
    expect(() => buildStudioTemplateHref("unknown-template", allowed)).toThrow();
    expect(() => buildStudioTemplateHref("Bad_ID", allowed)).toThrow();
    expect(() => buildStudioTemplateHref("constructor", allowed)).toThrow();
  });
});
