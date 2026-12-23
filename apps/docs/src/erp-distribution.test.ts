import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const contentRoot = path.join(path.dirname(fileURLToPath(import.meta.url)), "content/docs");

function readPage(locale: "en" | "fr", slug: string): string {
  return fs.readFileSync(path.join(contentRoot, locale === "fr" ? "fr" : "", `${slug}.mdx`), "utf-8");
}

function installStep(locale: "en" | "fr", slug: string): string {
  const page = readPage(locale, `connect-your-erp-or-machines/${slug}`);
  const step = page.slice(page.indexOf("\n1. **"), page.indexOf("\n2. **"));
  expect(step.length, `${locale} ${slug} must have an install step`).toBeGreaterThan(0);
  return step;
}

// Issue #333: only 1.0.0 could not print from documents, so no page may still state that limit.
const DOLIBARR_LIMIT = { en: /do(?:es)? not (?:work|print)/, fr: /ne (?:fonctionnent|fonctionne|impriment|imprime) pas/ } as const;

const TRIGGERS_AND_BUTTON = { en: /5 triggers.*card button/, fr: /5 déclencheurs.*bouton/ } as const;

const NOT_LISTED_YET = { en: /until/i, fr: /tant que/i } as const;

describe.each(["en", "fr"] as const)("ERP connector install channels (%s)", (locale) => {
  it("names the Odoo Apps Store and the per-version branches, with the ZIP as fallback", () => {
    const step = installStep(locale, "odoo");
    expect(step).toContain("Odoo Apps Store");
    expect(step).toContain("https://github.com/zetik-hq/odoo-zetik-print");
    for (const branch of ["16.0", "17.0", "18.0", "19.0"]) {
      expect(step).toContain(`\`${branch}\``);
    }
    expect(step).toContain("scripts/package-odoo-addons.py");
    expect(step).toMatch(NOT_LISTED_YET[locale]);
  });

  it("installs the Frappe app from its own repository, not from the Community source tree", () => {
    const step = installStep(locale, "erpnext");
    expect(step).toContain("bench get-app https://github.com/zetik-hq/erpnext_zetik_print\n");
    expect(step).not.toContain("zetik-hq/zetik.git");
    expect(step).toContain("scripts/package-erpnext-addon.py");
    expect(step).toMatch(NOT_LISTED_YET[locale]);
  });

  it("names the Dolistore archive without saying that the listing is live", () => {
    const step = installStep(locale, "dolibarr");
    expect(step).toContain("Dolistore");
    expect(step).toContain("scripts/package-dolibarr-addon.py");
    expect(step).toMatch(NOT_LISTED_YET[locale]);
  });

  it("names the first Dolibarr module version that prints, before the first step", () => {
    const page = readPage(locale, "connect-your-erp-or-machines/dolibarr");
    const intro = page.slice(0, page.indexOf("\n## "));
    expect(intro).toContain("`2.0.0`");
    expect(intro).not.toMatch(DOLIBARR_LIMIT[locale]);
  });

  it("names the directory Dolibarr loads the module from and the one to delete when upgrading", () => {
    const step = installStep(locale, "dolibarr");
    expect(step).toContain("module_zetikprint-<version>.zip");
    expect(step).toContain("`htdocs/custom/zetikprint/`");
    expect(step).toContain("`htdocs/custom/dolibarr_zetik_print/`");
  });

  it("checks the Dolibarr connection with the setup page, not with a printed document", () => {
    const page = readPage(locale, "connect-your-erp-or-machines/dolibarr");
    expect(page).toContain("**Test Zetik Edge Connection**");
    expect(page).not.toContain("printer-test-print-done");
  });

  it.each(["connect-your-erp-or-machines/index", "reference/protocols-and-hardware"])(
    "lists the Dolibarr triggers and card button in the addon table of %s",
    (slug) => {
      const row = readPage(locale, slug)
        .split("\n")
        .find((line) => line.startsWith("|") && line.includes("Dolibarr"));
      expect(row).toMatch(TRIGGERS_AND_BUTTON[locale]);
      expect(row).not.toMatch(DOLIBARR_LIMIT[locale]);
    },
  );

  it("presents Dolibarr as a way to send print jobs, like Odoo and ERPNext", () => {
    const sentenceWith = (slug: string, text: string): string =>
      readPage(locale, slug)
        .split("\n")
        .find((line) => line.includes(text)) ?? "";

    const description = sentenceWith("connect-your-erp-or-machines/index", "description:");
    expect(description).toContain("ERPNext, Dolibarr");

    const pairing = sentenceWith("reference/protocols-and-hardware", "ztk_pair_<base64url>");
    expect(pairing).toContain("Idempotency-Key");
    expect(pairing).not.toMatch(DOLIBARR_LIMIT[locale]);

    expect(readPage(locale, "use-cases/eu-inco-agrifood")).toContain("ERPNext, Dolibarr");
  });
});
