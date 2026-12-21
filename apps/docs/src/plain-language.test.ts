import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { checkHowToPage, extractMarkdownImages } from "./plain-language/checker.mjs";
import {
  BANNED_JARGON,
  HOWTO_HEADINGS,
  MAX_SCREENSHOT_BYTES,
  MAX_SENTENCE_WORDS,
} from "./plain-language/rules.mjs";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const docsRoot = path.resolve(srcDir, "..");
const contentRoot = path.join(srcDir, "content/docs");
const publicRoot = path.join(docsRoot, "public");

function validEnPage(bodyOverride?: string): string {
  return (
    bodyOverride ??
    [
      "---",
      "title: Print your first label",
      "description: Load a sample label and print it through Zetik Edge.",
      "kind: how-to",
      "---",
      "",
      "This guide shows you how to print one test label.",
      "",
      "## What you need",
      "",
      "- A desktop browser.",
      "- A running printer simulator.",
      "",
      "## Steps",
      "",
      "1. Click **Templates**.",
      "",
      "   ![Templates tab outlined in Zetik Studio](/screenshots/studio-open-templates-en.png)",
      "",
      "2. Send a `ZPL` file to the printer.",
      "",
      "## Check that it worked",
      "",
      "Confirm one label prints on your desk.",
      "",
      "## Next step",
      "",
      "Read the [Station guide](/print/station-quickstart/).",
      "",
    ].join("\n")
  );
}

function listMarkdownFiles(dir: string): string[] {
  if (!fs.existsSync(dir)) {
    return [];
  }
  const results: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...listMarkdownFiles(full));
    } else if (entry.isFile() && /\.(md|mdx)$/.test(entry.name)) {
      results.push(full);
    }
  }
  return results.sort();
}

function hasHowToFrontmatter(source: string): boolean {
  const match = /^---\r?\n([\s\S]*?)\r?\n---/.exec(source);
  if (!match) {
    return false;
  }
  return /^kind:\s*["']?how-to["']?\s*$/m.test(match[1] ?? "");
}

describe("plain-language checker", () => {
  it("passes a clean EN how-to page with jargon inside code spans only", () => {
    const violations = checkHowToPage(validEnPage(), {
      locale: "en",
      imageSizes: { "/screenshots/studio-open-templates-en.png": 32_000 },
    });
    expect(violations).toEqual([]);
  });

  it("flags banned jargon in prose and ignores banned words inside inline code spans and fenced blocks", () => {
    const page = [
      "---",
      "title: Sample",
      "kind: how-to",
      "---",
      "",
      "Send a ZPL label using the SQLite WAL daemon.",
      "",
      "## What you need",
      "",
      "- A printer that accepts `ZPL` and runs `zetik-edge`.",
      "",
      "## Steps",
      "",
      "```bash",
      "# Tokio print_ledger ZPL example inside a fenced block",
      'echo "SQLite WAL"',
      "```",
      "",
      "1. Click ``print_ledger`` in the toolbar.",
      "",
      "![Preview](/screenshots/example.png)",
      "",
      "## Check that it worked",
      "",
      "The label printed.",
      "",
      "## Next step",
      "",
      "Open the next page.",
      "",
    ].join("\n");

    const violations = checkHowToPage(page, { locale: "en" });
    const jargon = violations.filter((v) => v.rule === "banned-jargon");
    expect(jargon.length).toBeGreaterThanOrEqual(3);
    const terms = jargon.map((v) => v.detail?.toLowerCase());
    expect(terms).toContain("zpl");
    expect(terms).toContain("sqlite wal");
    expect(terms).toContain("daemon");
    expect(terms).not.toContain("tokio");
    expect(terms).not.toContain("print_ledger");
  });

  it("flags overly long sentences and keeps normal sentences with code spans clean", () => {
    const longWords = Array.from({ length: MAX_SENTENCE_WORDS + 5 }, (_, i) => `word${i}`).join(
      " ",
    );
    const page = validEnPage().replace(
      "This guide shows you how to print one test label.",
      `${longWords}.`,
    );

    const violations = checkHowToPage(page, { locale: "en" });
    expect(violations.some((v) => v.rule === "sentence-too-long")).toBe(true);
    const hit = violations.find((v) => v.rule === "sentence-too-long");
    expect(hit?.line).toBe(7);
  });

  it("does not split sentences on filenames, decimals, or version numbers", () => {
    const page = validEnPage().replace(
      "This guide shows you how to print one test label.",
      "Open file v1.2.0 in Zetik Studio and save fresh-label.zpl at 1.5 mm before printing.",
    );
    const violations = checkHowToPage(page, { locale: "en" });
    expect(violations.filter((v) => v.rule === "sentence-too-long")).toEqual([]);
  });

  it("flags a page with no screenshots", () => {
    const page = validEnPage().replace(
      "![Templates tab outlined in Zetik Studio](/screenshots/studio-open-templates-en.png)",
      "",
    );
    const violations = checkHowToPage(page, { locale: "en" });
    expect(violations.map((v) => v.rule)).toContain("missing-screenshot");
  });

  it("flags missing and misordered template headings", () => {
    const missingHeadingPage = validEnPage().replace("## Check that it worked\n", "");
    expect(checkHowToPage(missingHeadingPage, { locale: "en" }).map((v) => v.rule)).toContain(
      "missing-heading",
    );

    const reorderedPage = [
      "---",
      "title: Out of order",
      "kind: how-to",
      "---",
      "",
      "Print a label.",
      "",
      "## Steps",
      "",
      "1. Click **Open**.",
      "",
      "![Open button](/screenshots/open.png)",
      "",
      "## What you need",
      "",
      "- A browser.",
      "",
      "## Check that it worked",
      "",
      "One label printed.",
      "",
      "## Next step",
      "",
      "Move on.",
      "",
    ].join("\n");
    expect(checkHowToPage(reorderedPage, { locale: "en" }).map((v) => v.rule)).toContain(
      "heading-order",
    );
  });

  it("flags a screenshot without alt text (Markdown and HTML img)", () => {
    const emptyAltMd = validEnPage().replace(
      "![Templates tab outlined in Zetik Studio](/screenshots/studio-open-templates-en.png)",
      "![   ](/screenshots/studio-open-templates-en.png)",
    );
    expect(checkHowToPage(emptyAltMd, { locale: "en" }).map((v) => v.rule)).toContain(
      "missing-alt-text",
    );

    const missingAltHtml = validEnPage().replace(
      "![Templates tab outlined in Zetik Studio](/screenshots/studio-open-templates-en.png)",
      '<img src="/screenshots/studio-open-templates-en.png" />',
    );
    expect(checkHowToPage(missingAltHtml, { locale: "en" }).map((v) => v.rule)).toContain(
      "missing-alt-text",
    );
  });

  it("flags screenshots over MAX_SCREENSHOT_BYTES and missing files when imageSizes is supplied", () => {
    const oversized = checkHowToPage(validEnPage(), {
      locale: "en",
      imageSizes: { "/screenshots/studio-open-templates-en.png": MAX_SCREENSHOT_BYTES + 1 },
    });
    expect(oversized.map((v) => v.rule)).toContain("screenshot-too-large");

    const missingFile = checkHowToPage(validEnPage(), {
      locale: "en",
      imageSizes: {},
    });
    expect(missingFile.map((v) => v.rule)).toContain("screenshot-missing-file");
  });

  it("enforces French headings and French banned jargon with Unicode boundaries", () => {
    const frPage = [
      "---",
      "title: Imprimer votre première étiquette",
      "kind: how-to",
      "---",
      "",
      "Ce guide utilise un démon pour envoyer un fichier ZPL.",
      "",
      "## Ce dont vous avez besoin",
      "",
      "- Un navigateur.",
      "",
      "## Étapes",
      "",
      "1. Cliquez sur **Gabarits**.",
      "",
      "![Onglet Gabarits](/screenshots/studio-open-templates-fr.png)",
      "",
      "## Vérifier que cela fonctionne",
      "",
      "Une étiquette est imprimée.",
      "",
      "## Étape suivante",
      "",
      "Ouvrez le guide Station.",
      "",
    ].join("\n");

    const violations = checkHowToPage(frPage, { locale: "fr" });
    const terms = violations
      .filter((v) => v.rule === "banned-jargon")
      .map((v) => v.detail?.toLowerCase());
    expect(terms).toContain("démon");
    expect(terms).toContain("zpl");
    expect(violations.filter((v) => v.rule === "missing-heading")).toEqual([]);
  });

  it("keeps shared rules populated and style guide component wired to the single source", () => {
    expect(MAX_SENTENCE_WORDS).toBe(25);
    expect(MAX_SCREENSHOT_BYTES).toBe(200 * 1024);
    expect(HOWTO_HEADINGS.en.length).toBe(4);
    expect(HOWTO_HEADINGS.fr.length).toBe(4);
    expect(BANNED_JARGON.length).toBeGreaterThanOrEqual(10);

    const componentSrc = fs.readFileSync(
      path.join(srcDir, "components/StyleGuideRules.astro"),
      "utf-8",
    );
    expect(componentSrc).toContain("../plain-language/rules.mjs");
  });

  it("passes every published page marked kind: how-to in both EN and FR", () => {
    const files = listMarkdownFiles(contentRoot);
    const howToFiles = files.filter((file) =>
      hasHowToFrontmatter(fs.readFileSync(file, "utf-8")),
    );
    expect(howToFiles.length, "expected EN and FR tracer how-to pages").toBeGreaterThanOrEqual(2);

    for (const file of howToFiles) {
      const source = fs.readFileSync(file, "utf-8");
      const rel = path.relative(contentRoot, file).replace(/\\/g, "/");
      const locale = rel.startsWith("fr/") ? "fr" : "en";
      const images = extractMarkdownImages(source);
      const imageSizes = new Map<string, number>();
      for (const img of images) {
        if (img.src.startsWith("/")) {
          const full = path.join(publicRoot, img.src.replace(/^\/+/, ""));
          if (fs.existsSync(full)) {
            imageSizes.set(img.src, fs.statSync(full).size);
          }
        }
      }
      const violations = checkHowToPage(source, {
        locale,
        filePath: rel,
        imageSizes,
      });
      expect(violations, `${rel} plain-language violations`).toEqual([]);
    }
  });
});
