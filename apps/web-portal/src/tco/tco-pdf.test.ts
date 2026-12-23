import { describe, expect, it } from "vitest";
import { PDFDocument } from "pdf-lib";
import type { Locale } from "@zetik/ui";
import { toWinAnsiSafe } from "../shared/pdf-utils.js";
import { flatten, readDrawnTexts } from "../shared/testing-pdf.js";
import { buildTcoMethodology } from "./tco-methodology.js";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  SEASONAL_LOGISTICS_PRESET,
  calculateTco36Months,
  type TcoSimulationResult,
} from "./tco-model.js";
import { generateTcoBudgetPdf } from "./tco-pdf.js";

const A4_WIDTH = 595.28;
const MIN_MARGIN = 40;

async function renderText(result: TcoSimulationResult, locale: Locale): Promise<string> {
  const runs = await readDrawnTexts(await generateTcoBudgetPdf(result, locale));
  return flatten(runs.map((run) => run.text).join(" "));
}

/** Longest amounts the inputs allow, with every assumption edited. */
const LARGEST_INPUT = {
  sites: 50,
  printers: 500,
  seasonalPrinters: 500,
  seasonalMonths: 11,
  hasDedicatedWindowsSql: true,
  requiresPart11: true,
  tierOverride: "enterprise_890",
  annualBillingDiscount: true,
  referenceDate: "2026-05-15",
  assumptions: {
    perPrinterAnnualLicenseCents: 999_999,
    annualEscalationPercent: 49,
    windowsSqlInfraPerSite36mCents: 99_999_999,
    annualItMaintenancePerSiteCents: 49_999_999,
    part11GovernanceAnnualPerSiteCents: 49_999_999,
  },
} as const;

describe("generateTcoBudgetPdf", () => {
  it("reproduces the inputs, assumptions and totals of the single-site archetype in English", async () => {
    const sim = calculateTco36Months({ ...SCENARIO_A_PRESET, referenceDate: "2026-04-01" });
    const bytes = await generateTcoBudgetPdf(sim, "en");
    expect(new TextDecoder().decode(bytes.subarray(0, 5))).toBe("%PDF-");
    expect((await PDFDocument.load(bytes)).getTitle()).toContain("36-Month TCO");

    const text = await renderText(sim, "en");
    expect(text).toContain("Reference date: 2026-04-01");
    expect(text).toContain("Permanent thermal printers: 15");
    expect(text).toContain("Extra seasonal printers: None");
    expect(text).toContain("EUR 280");
    expect(text).toContain("EUR 6,840");
    expect(text).toContain("EUR 20,902");
    expect(text).toContain("EUR 14,062 (67.3%)");
  });

  it("writes accented French for the regulated archetype with edited assumptions", async () => {
    const sim = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      tierOverride: "enterprise_890",
      annualBillingDiscount: true,
      referenceDate: "2026-05-15",
      assumptions: {
        ...DEFAULT_COMPETITOR_ASSUMPTIONS,
        perPrinterAnnualLicenseCents: 32_000,
        annualEscalationPercent: 12,
      },
    });
    const loaded = await PDFDocument.load(await generateTcoBudgetPdf(sim, "fr"));
    expect(loaded.getTitle()).toContain("Synthèse Budgétaire");
    expect(loaded.getSubject()).toBe(
      "Simulation TCO 36 mois (sites : 3, imprimantes : 80) - 2026-05-15",
    );

    const text = await renderText(sim, "fr");
    expect(text).toContain("Date de référence : 2026-05-15");
    expect(text).toContain("Imprimantes thermiques permanentes : 80");
    expect(text).toContain("Économie nette sur 36 mois");
    expect(text).toContain("Zetik Enterprise (890 EUR HT/mois/site)");
    expect(text).toContain("remise de 15 %");
    expect(text).toContain("280 EUR (Valeur utilisée : 320 EUR)");
    expect(text).toContain("Année 2 = Année 1 + 12 %");
    expect(text).not.toMatch(/\b(Synthese|Hypotheses|Economie|Legacy|cout|annee)\b/);
  });

  it("shows the seasonal surge and its Year 1 cost", async () => {
    const sim = calculateTco36Months({ ...SEASONAL_LOGISTICS_PRESET, referenceDate: "2026-04-01" });
    // 20 printers x EUR 280 x 3 / 12 = EUR 1,400
    const en = await renderText(sim, "en");
    expect(en).toContain("Extra seasonal printers: 20, 3 months per year");
    expect(en).toContain("Of which seasonal printers, Year 1 (included above) EUR 1,400");
    const fr = await renderText(sim, "fr");
    expect(fr).toContain("Imprimantes saisonnières en plus : 20, 3 mois par an");
    expect(fr).toContain("1 400 EUR");
  });

  it.each([
    [
      "en",
      "36-Month Net Savings",
      "Based on editable assumptions, not quotes. See Methodology & Assumptions.",
    ],
    [
      "fr",
      "Économie nette sur 36 mois",
      "Calcul fondé sur des hypothèses modifiables, pas sur des devis. Voir Méthodologie et hypothèses.",
    ],
  ] as const)("puts the assumption note right under the savings on page 1 (%s)", async (locale, savings, note) => {
    for (const input of [{ ...SCENARIO_A_PRESET, referenceDate: "2026-04-01" }, LARGEST_INPUT]) {
      const runs = await readDrawnTexts(
        await generateTcoBudgetPdf(calculateTco36Months(input), locale),
      );
      const savingsIndex = runs.findIndex((run) => run.text.includes(savings));
      expect(savingsIndex).toBeGreaterThan(-1);
      expect(runs[savingsIndex + 1]).toMatchObject({ page: 1, text: note });
    }
  });

  it.each(["en", "fr"] as const)("prints the full dated methodology (%s)", async (locale) => {
    const sim = calculateTco36Months({ ...SCENARIO_A_PRESET, referenceDate: "2031-01-02" });
    const text = await renderText(sim, locale);
    expect(text).toContain(
      locale === "en"
        ? "Methodology version of 2026-12-22"
        : "Version de la méthodologie du 2026-12-22",
    );
    const entries = buildTcoMethodology(locale, { asciiCurrency: true });
    expect(entries).toHaveLength(11);
    for (const entry of entries) {
      expect(text).toContain(flatten(toWinAnsiSafe(entry.label)));
      expect(text).toContain(flatten(toWinAnsiSafe(entry.value)));
      expect(text).toContain(flatten(toWinAnsiSafe(entry.detail)));
    }
  });

  it.each([
    ["en", { ...SCENARIO_A_PRESET, referenceDate: "2026-04-01" }],
    ["fr", { ...SEASONAL_LOGISTICS_PRESET, referenceDate: "2026-04-01" }],
    ["en", LARGEST_INPUT],
    ["fr", LARGEST_INPUT],
  ] as const)("keeps every text run whole, on the page and apart (%s, %#)", async (locale, input) => {
    const bytes = await generateTcoBudgetPdf(calculateTco36Months(input), locale);
    const runs = await readDrawnTexts(bytes);
    const pageCount = (await PDFDocument.load(bytes)).getPageCount();
    expect(pageCount).toBeGreaterThan(1);
    expect(runs.length).toBeGreaterThan(60);

    for (const run of runs) {
      expect(run.text).not.toMatch(/\.\.\.|\?/);
      expect(run.x).toBeGreaterThanOrEqual(MIN_MARGIN);
      expect(run.right).toBeLessThanOrEqual(A4_WIDTH - MIN_MARGIN);
      expect(run.y).toBeGreaterThanOrEqual(24);
      const sameLine = runs.filter(
        (other) => other.page === run.page && other.y === run.y && other.x > run.x,
      );
      for (const other of sameLine) {
        expect(run.right).toBeLessThan(other.x);
      }
    }

    for (let page = 1; page <= pageCount; page += 1) {
      const lines = runs.filter((run) => run.page === page);
      const footer = lines.filter((run) => run.text === `Page ${page}/${pageCount}`);
      expect(footer).toHaveLength(1);
      const body = lines.filter((run) => run.y !== footer[0]?.y);
      expect(Math.min(...body.map((run) => run.y))).toBeGreaterThan((footer[0]?.y ?? 0) + 10);
    }
  });
});
