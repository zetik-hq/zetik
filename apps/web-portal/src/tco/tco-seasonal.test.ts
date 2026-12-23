import { describe, expect, it } from "vitest";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  SEASONAL_LOGISTICS_PRESET,
  calculateTco36Months,
  type TcoSimulationInput,
} from "./tco-model.js";

const REFERENCE_DATE = "2026-06-01";

/** One base printer at a zero-cost legacy stack, so only the seasonal line carries the figure. */
function seasonalYear1Cents(licenseCents: number, seasonalPrinters: number, months: number): number {
  const withSurge = calculateTco36Months({
    ...SCENARIO_A_PRESET,
    printers: 1,
    seasonalPrinters,
    seasonalMonths: months,
    referenceDate: REFERENCE_DATE,
    assumptions: {
      ...DEFAULT_COMPETITOR_ASSUMPTIONS,
      perPrinterAnnualLicenseCents: licenseCents,
    },
  });
  return withSurge.competitorSoftwareYearlyCents[0] - licenseCents;
}

describe("tco-model: seasonal printer surge", () => {
  it("prices the Seasonal Peak Logistics Fleet preset from its worked example", () => {
    // Y1 = 40 x 280 EUR + 20 x 280 EUR x 3/12 = 11,200 + 1,400 = 12,600 EUR, then +10% twice.
    const result = calculateTco36Months({
      ...SEASONAL_LOGISTICS_PRESET,
      referenceDate: REFERENCE_DATE,
    });

    expect(result.input).toMatchObject({
      sites: 2,
      printers: 40,
      seasonalPrinters: 20,
      seasonalMonths: 3,
      requiresPart11: false,
    });
    expect(result.competitorSoftwareYearlyCents).toEqual([1_260_000, 1_386_000, 1_524_600]);
    expect(result.competitorSeasonalYearlyCents).toBe(140_000);
    expect(result.competitorWindowsSql36mCents).toBe(800_000);
    expect(result.competitorItMaintenance36mCents).toBe(600_000);
    expect(result.competitorTotal36mCents).toBe(5_570_600);
    expect(result.zetikTotal36mCents).toBe(4_248_000);
    expect(result.netSavings36mCents).toBe(1_322_600);
    expect(result.savingsPercentBps).toBe(2_374);
  });

  it("leaves both v1.2.0 presets without a surge", () => {
    for (const preset of [SCENARIO_A_PRESET, SCENARIO_B_PRESET]) {
      const result = calculateTco36Months({ ...preset, referenceDate: REFERENCE_DATE });
      expect(result.input.seasonalPrinters).toBe(0);
      expect(result.competitorSeasonalYearlyCents).toBe(0);
    }
  });

  it("rounds the prorated surge to the nearest cent, half up", () => {
    expect(seasonalYear1Cents(5, 1, 1)).toBe(0); // 5/12 = 0.417
    expect(seasonalYear1Cents(6, 1, 1)).toBe(1); // 6/12 = 0.5 exactly
    expect(seasonalYear1Cents(7, 1, 1)).toBe(1); // 7/12 = 0.583
    expect(seasonalYear1Cents(17, 1, 1)).toBe(1); // 17/12 = 1.417
    expect(seasonalYear1Cents(18, 1, 1)).toBe(2); // 18/12 = 1.5 exactly
  });

  it("rounds once for the whole surge, not once per printer or per month", () => {
    expect(seasonalYear1Cents(5, 3, 1)).toBe(1); // 15/12; per-printer rounding would give 0
    expect(seasonalYear1Cents(5, 1, 3)).toBe(1); // 15/12; per-month rounding would give 0
    expect(seasonalYear1Cents(7, 12, 1)).toBe(7); // 84/12; per-printer rounding would give 12
  });

  it("charges a 12-month surge exactly like permanent printers", () => {
    const surge = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      seasonalPrinters: 7,
      seasonalMonths: 12,
      referenceDate: REFERENCE_DATE,
    });
    const permanent = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      printers: 22,
      referenceDate: REFERENCE_DATE,
    });
    expect(surge.competitorSoftwareYearlyCents).toEqual(permanent.competitorSoftwareYearlyCents);
  });

  it("does not change the Zetik total when printers are added for a season", () => {
    const base: TcoSimulationInput = { ...SCENARIO_A_PRESET, referenceDate: REFERENCE_DATE };
    const surge = calculateTco36Months({ ...base, seasonalPrinters: 500, seasonalMonths: 12 });
    expect(surge.zetikTotal36mCents).toBe(684_000);
  });

  it.each([
    { seasonalPrinters: 500, seasonalMonths: 12, printers: 500, months: 12 },
    { seasonalPrinters: 501, seasonalMonths: 13, printers: 500, months: 12 },
    { seasonalPrinters: 1, seasonalMonths: 1, printers: 1, months: 1 },
    { seasonalPrinters: 1, seasonalMonths: 0, printers: 1, months: 1 },
    { seasonalPrinters: 3.9, seasonalMonths: 2.9, printers: 3, months: 2 },
    { seasonalPrinters: -5, seasonalMonths: 6, printers: 0, months: 3 },
    { seasonalPrinters: Number.NaN, seasonalMonths: 6, printers: 0, months: 3 },
    { seasonalPrinters: 4, seasonalMonths: Number.NaN, printers: 4, months: 3 },
  ])(
    "bounds surge $seasonalPrinters x $seasonalMonths months to $printers x $months",
    ({ seasonalPrinters, seasonalMonths, printers, months }) => {
      const result = calculateTco36Months({
        ...SCENARIO_A_PRESET,
        seasonalPrinters,
        seasonalMonths,
        referenceDate: REFERENCE_DATE,
      });
      expect(result.input.seasonalPrinters).toBe(printers);
      expect(result.input.seasonalMonths).toBe(months);
    },
  );

  it("keeps every output a safe integer at the upper bound of every input", () => {
    const result = calculateTco36Months({
      sites: 50,
      printers: 500,
      seasonalPrinters: 500,
      seasonalMonths: 12,
      hasDedicatedWindowsSql: true,
      requiresPart11: true,
      tierOverride: "enterprise_890",
      referenceDate: REFERENCE_DATE,
      assumptions: {
        perPrinterAnnualLicenseCents: 1_000_000,
        annualEscalationPercent: 50,
        windowsSqlInfraPerSite36mCents: 100_000_000,
        annualItMaintenancePerSiteCents: 50_000_000,
        part11GovernanceAnnualPerSiteCents: 50_000_000,
      },
    });
    const figures = Object.values(result)
      .flat()
      .filter((value) => typeof value === "number");
    expect(figures.length).toBeGreaterThan(10);
    for (const value of figures) {
      expect(Number.isSafeInteger(value)).toBe(true);
    }
    // Y1 = 1,000 x 10,000 EUR + 50 x 500,000 EUR = 35 M EUR, then x1.5 twice.
    expect(result.competitorSoftwareYearlyCents).toEqual([
      3_500_000_000, 5_250_000_000, 7_875_000_000,
    ]);
  });
});
