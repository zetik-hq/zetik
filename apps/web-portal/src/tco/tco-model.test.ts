import { describe, expect, it } from "vitest";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  TCO_MAX_PER_PRINTER_ANNUAL_EUR,
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  ZETIK_TIER_MONTHLY_RATE_CENTS,
  calculateTco36Months,
  formatEuroCents,
  formatPercentBps,
} from "./tco-model.js";

describe("calculateTco36Months — integer euro-cent financial model (PRD 09)", () => {
  it("matches PRD 09 Scenario A (1 site, 15 printers, Windows/SQL, no Part 11)", () => {
    const result = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      referenceDate: "2026-04-01",
    });

    expect(result.referenceDate).toBe("2026-04-01");
    expect(result.selectedTier).toBe("pro");
    expect(result.autoSelectedTier).toBe("pro");
    expect(result.zetikMonthlyPerSiteCents).toBe(19_000);
    expect(result.zetikTotal36mCents).toBe(684_000); // 190 EUR * 36 * 1 = 6,840 EUR

    // PRD 09 Scenario A documented ranges:
    // Legacy software (15 printers + 10% annual escalation): 12,600 - 16,500 EUR
    expect(result.competitorSoftware36mCents).toBe(1_390_200); // 4,200 + 4,620 + 5,082 = 13,902 EUR
    expect(result.competitorSoftware36mCents).toBeGreaterThanOrEqual(1_260_000);
    expect(result.competitorSoftware36mCents).toBeLessThanOrEqual(1_650_000);

    // Windows Server + CAL + SQL (1 site, 36m): 2,800 - 4,200 EUR
    expect(result.competitorWindowsSql36mCents).toBe(400_000);
    expect(result.competitorWindowsSql36mCents).toBeGreaterThanOrEqual(280_000);
    expect(result.competitorWindowsSql36mCents).toBeLessThanOrEqual(420_000);

    // Windows / Spooler IT maintenance (1 site, 36m): ~3,000 EUR
    expect(result.competitorItMaintenance36mCents).toBe(300_000);

    // Total 3-year Legacy TCO: 18,400 - 23,700 EUR
    expect(result.competitorTotal36mCents).toBe(2_090_200);
    expect(result.competitorTotal36mCents).toBeGreaterThanOrEqual(1_840_000);
    expect(result.competitorTotal36mCents).toBeLessThanOrEqual(2_370_000);

    // Net savings: 20,902 - 6,840 = 14,062 EUR (67.3% — inside PRD 09 63%-71% range)
    expect(result.netSavings36mCents).toBe(1_406_200);
    expect(result.savingsPercentBps).toBe(6_728);
    expect(result.savingsPercentBps).toBeGreaterThanOrEqual(6_300);
    expect(result.savingsPercentBps).toBeLessThanOrEqual(7_100);

    // Every monetary field must be a safe integer (zero floating-point drift).
    expect(Number.isInteger(result.zetikTotal36mCents)).toBe(true);
    expect(Number.isInteger(result.competitorTotal36mCents)).toBe(true);
    expect(Number.isInteger(result.netSavings36mCents)).toBe(true);
  });

  it("matches PRD 09 Scenario B (3 sites, 80 printers, Windows/SQL, 21 CFR Part 11)", () => {
    const result = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      referenceDate: "2026-04-01",
    });

    expect(result.selectedTier).toBe("enterprise_590");
    expect(result.autoSelectedTier).toBe("enterprise_590");
    expect(result.zetikMonthlyPerSiteCents).toBe(59_000);
    expect(result.zetikTotal36mCents).toBe(6_372_000); // 590 EUR * 36 * 3 = 63,720 EUR

    // PRD 09 Scenario B documented ranges:
    // Legacy software + Quality Governance: 65,000 - 110,000 EUR
    expect(result.competitorSoftware36mCents).toBe(8_903_900); // (22,400 + 4,500) * 3.31 = 89,039 EUR
    expect(result.competitorSoftware36mCents).toBeGreaterThanOrEqual(6_500_000);
    expect(result.competitorSoftware36mCents).toBeLessThanOrEqual(11_000_000);

    // Multi-site Windows + SQL (3 sites): 12,000 - 18,000 EUR
    expect(result.competitorWindowsSql36mCents).toBe(1_200_000);
    expect(result.competitorWindowsSql36mCents).toBeGreaterThanOrEqual(1_200_000);
    expect(result.competitorWindowsSql36mCents).toBeLessThanOrEqual(1_800_000);

    // Total 3-year Legacy TCO: 77,000 - 128,000 EUR
    expect(result.competitorTotal36mCents).toBe(11_003_900);
    expect(result.competitorTotal36mCents).toBeGreaterThanOrEqual(7_700_000);
    expect(result.competitorTotal36mCents).toBeLessThanOrEqual(12_800_000);

    // Net savings: 110,039 - 63,720 = 46,319 EUR
    expect(result.netSavings36mCents).toBe(4_631_900);
    expect(result.savingsPercentBps).toBe(4_209);
  });

  it("supports manual Enterprise tier overrides (€490 / €590 / €890) and optional 15% annual billing discount", () => {
    expect(ZETIK_ANNUAL_DISCOUNT_PERCENT).toBe(15);
    expect(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_490).toBe(49_000);
    expect(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_590).toBe(59_000);
    expect(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_890).toBe(89_000);

    const tier490 = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      tierOverride: "enterprise_490",
      annualBillingDiscount: false,
      referenceDate: "2026-04-01",
    });
    expect(tier490.selectedTier).toBe("enterprise_490");
    expect(tier490.zetikTotal36mCents).toBe(5_292_000); // 490 * 36 * 3 = 52,920 EUR

    const tier890 = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      tierOverride: "enterprise_890",
      annualBillingDiscount: false,
      referenceDate: "2026-04-01",
    });
    expect(tier890.selectedTier).toBe("enterprise_890");
    expect(tier890.zetikTotal36mCents).toBe(9_612_000); // 890 * 36 * 3 = 96,120 EUR

    const discountedPro = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      annualBillingDiscount: true,
      referenceDate: "2026-04-01",
    });
    // 19,000 * 85 / 100 = 16,150 cents/mo -> * 36 = 581,400 cents (5,814.00 EUR)
    expect(discountedPro.zetikEffectiveMonthlyPerSiteCents).toBe(16_150);
    expect(discountedPro.zetikTotal36mCents).toBe(581_400);
    expect(discountedPro.zetikAnnualDiscountSavings36mCents).toBe(102_600);
    expect(Number.isInteger(discountedPro.zetikTotal36mCents)).toBe(true);

    const discountedEnterprise = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      annualBillingDiscount: true,
      referenceDate: "2026-04-01",
    });
    // 59,000 * 85 / 100 = 50,150 cents/mo -> * 36 * 3 = 5,416,200 cents (54,162.00 EUR)
    expect(discountedEnterprise.zetikEffectiveMonthlyPerSiteCents).toBe(50_150);
    expect(discountedEnterprise.zetikTotal36mCents).toBe(5_416_200);
    expect(discountedEnterprise.zetikAnnualDiscountSavings36mCents).toBe(955_800);
  });

  it("applies custom competitor assumptions, disables Windows/SQL costs cleanly, and clamps out-of-range inputs", () => {
    const custom = calculateTco36Months({
      sites: 0, // clamped to 1
      printers: 999, // clamped to 500
      hasDedicatedWindowsSql: false,
      requiresPart11: false,
      tierOverride: "auto",
      annualBillingDiscount: false,
      referenceDate: "2026-04-01",
      assumptions: {
        ...DEFAULT_COMPETITOR_ASSUMPTIONS,
        perPrinterAnnualLicenseCents: 35_000, // 350 EUR/printer/yr
        annualEscalationPercent: 12,
      },
    });

    expect(custom.input.sites).toBe(1);
    expect(custom.input.printers).toBe(500);
    expect(custom.competitorWindowsSql36mCents).toBe(0);
    expect(custom.competitorItMaintenance36mCents).toBe(0);

    // Year 1: 500 * 350 EUR = 175,000 EUR (17,500,000 cents)
    // Year 2 (+12%): 196,000 EUR (19,600,000 cents)
    // Year 3 (+12%): 219,520 EUR (21,952,000 cents)
    // Total: 590,520 EUR (59,052,000 cents)
    expect(custom.competitorSoftwareYearlyCents).toEqual([17_500_000, 19_600_000, 21_952_000]);
    expect(custom.competitorSoftware36mCents).toBe(59_052_000);
    expect(custom.competitorTotal36mCents).toBe(59_052_000);

    const capped = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      referenceDate: "2026-04-01",
      assumptions: {
        ...DEFAULT_COMPETITOR_ASSUMPTIONS,
        perPrinterAnnualLicenseCents: 99_999_900,
      },
    });
    expect(capped.assumptions.perPrinterAnnualLicenseCents).toBe(
      TCO_MAX_PER_PRINTER_ANNUAL_EUR * 100,
    );
  });

  it("formats integer euro cents and basis points deterministically for EN and FR", () => {
    expect(formatEuroCents(684_000, "en")).toBe("€6,840");
    expect(formatEuroCents(581_450, "en")).toBe("€5,814.50");
    expect(formatEuroCents(684_000, "fr")).toBe("6 840 €");
    expect(formatEuroCents(581_450, "fr")).toBe("5 814,50 €");
    expect(formatEuroCents(-12_500, "en")).toBe("-€125");
    expect(formatPercentBps(6_728, "en")).toBe("67.3%");
    expect(formatPercentBps(6_728, "fr")).toBe("67,3 %");
  });
});
