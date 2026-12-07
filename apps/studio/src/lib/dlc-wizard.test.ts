import { describe, expect, it } from "vitest";
import {
  buildDlcFormula,
  evaluateWizardPreview,
  type DlcWizardConfig,
} from "./dlc-wizard.js";

describe("dlc-wizard zetik-expr DSL generator and live preview", () => {
  it("generates date_add + end_of_month + roll_business_day expressions for DLC/DDM dates", () => {
    const simpleDays: DlcWizardConfig = {
      mode: "dlc_date",
      baseSource: "today",
      baseVariable: "production_date",
      baseDateLiteral: "2026-12-07",
      offsetAmount: 14,
      offsetUnit: "days",
      endOfMonth: false,
      rollMode: "none",
      holidayCountry: "FR",
      prefix: "DLC: ",
    };

    expect(buildDlcFormula(simpleDays)).toBe(
      'concat("DLC: ", date_add(today(), 14, "days"))',
    );
    expect(
      evaluateWizardPreview(simpleDays, {}, "2026-12-07").preview,
    ).toBe("DLC: 2026-12-21");

    const endOfMonthWithHolidayRoll: DlcWizardConfig = {
      mode: "dlc_date",
      baseSource: "today",
      baseVariable: "production_date",
      baseDateLiteral: "2026-12-07",
      offsetAmount: 3,
      offsetUnit: "months",
      endOfMonth: true,
      rollMode: "previous_business_day",
      holidayCountry: "FR",
      prefix: "DDM: ",
    };

    expect(buildDlcFormula(endOfMonthWithHolidayRoll)).toBe(
      'concat("DDM: ", roll_business_day(end_of_month(date_add(today(), 3, "months")), "FR", "previous"))',
    );
    // 2026-12-07 + 3 months = 2027-03-07 -> end_of_month = 2027-03-31 (Wednesday).
    expect(
      evaluateWizardPreview(endOfMonthWithHolidayRoll, {}, "2026-12-07").preview,
    ).toBe("DDM: 2027-03-31");

    const sundayExclusion: DlcWizardConfig = {
      mode: "dlc_date",
      baseSource: "date_literal",
      baseVariable: "production_date",
      baseDateLiteral: "2026-12-07",
      offsetAmount: 6,
      offsetUnit: "days",
      endOfMonth: false,
      rollMode: "next_business_day",
      holidayCountry: "",
      prefix: "",
    };

    expect(buildDlcFormula(sundayExclusion)).toBe(
      'roll_business_day(date_add(date("2026-12-07"), 6, "days"), "", "next")',
    );
    // 2026-12-07 (Mon) + 6 days = 2026-12-13 (Sun) -> rolled to next business day 2026-12-14 (Mon).
    expect(
      evaluateWizardPreview(sundayExclusion, {}, "2026-12-07").preview,
    ).toBe("2026-12-14");
  });

  it("generates net and drained weight expressions with rounding", () => {
    const config: DlcWizardConfig = {
      mode: "net_weight",
      netWeightVar: "net_weight_g",
      includeDrainedWeight: true,
      drainedWeightVar: "drained_weight_g",
      unit: "g",
      decimals: 0,
      netLabel: "Net: ",
      drainedLabel: "Drained: ",
    };

    expect(buildDlcFormula(config)).toBe(
      'concat("Net: ", round(net_weight_g, 0, "half_up"), " g / ", "Drained: ", round(drained_weight_g, 0, "half_up"), " g")',
    );
    expect(
      evaluateWizardPreview(
        config,
        { net_weight_g: 420, drained_weight_g: 250 },
        "2026-12-07",
      ).preview,
    ).toBe("Net: 420 g / Drained: 250 g");
  });

  it("generates price per kg expressions for both gram and kilogram weights", () => {
    const gramsConfig: DlcWizardConfig = {
      mode: "price_per_kg",
      priceVar: "price_eur",
      weightVar: "net_weight_g",
      weightUnit: "g",
      currency: "EUR",
      decimals: 2,
    };

    expect(buildDlcFormula(gramsConfig)).toBe(
      'concat(div(price_eur * 1000, net_weight_g, 2, "half_up"), " EUR/kg")',
    );
    expect(
      evaluateWizardPreview(
        gramsConfig,
        { price_eur: 3.75, net_weight_g: 250 },
        "2026-12-07",
      ).preview,
    ).toBe("15.00 EUR/kg");

    const kgConfig: DlcWizardConfig = {
      ...gramsConfig,
      weightVar: "net_weight_kg",
      weightUnit: "kg",
    };

    expect(buildDlcFormula(kgConfig)).toBe(
      'concat(div(price_eur, net_weight_kg, 2, "half_up"), " EUR/kg")',
    );
    expect(
      evaluateWizardPreview(
        kgConfig,
        { price_eur: 6.25, net_weight_kg: 0.5 },
        "2026-12-07",
      ).preview,
    ).toBe("12.50 EUR/kg");
  });

  it("generates conditional concatenation expressions using zetik-expr if/then/else syntax", () => {
    const config: DlcWizardConfig = {
      mode: "conditional_concat",
      conditionVar: "origin",
      prefix: "Origin: ",
      suffix: " (EU)",
      fallback: "Origin: N/A",
    };

    expect(buildDlcFormula(config)).toBe(
      'if origin != "" then concat("Origin: ", origin, " (EU)") else "Origin: N/A"',
    );
    expect(
      evaluateWizardPreview(config, { origin: "France" }, "2026-12-07").preview,
    ).toBe("Origin: France (EU)");
    expect(
      evaluateWizardPreview(config, { origin: "" }, "2026-12-07").preview,
    ).toBe("Origin: N/A");
  });
});
