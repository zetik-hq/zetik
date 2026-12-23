import { describe, expect, it } from "vitest";
import { PRICING_DICTIONARY } from "../pricing/pricing-data.js";
import {
  TCO_METHODOLOGY_DATE,
  buildTcoMethodology,
  zetikTierLabel,
  type TcoMethodologyEntry,
} from "./tco-methodology.js";
import { DEFAULT_COMPETITOR_ASSUMPTIONS } from "./tco-model.js";

function byId(entries: readonly TcoMethodologyEntry[]): Record<string, TcoMethodologyEntry> {
  return Object.fromEntries(entries.map((entry) => [entry.id, entry]));
}

describe("TCO methodology disclosure", () => {
  it("carries a fixed calendar date", () => {
    expect(TCO_METHODOLOGY_DATE).toBe("2026-12-22");
  });

  it("explains every default with its amount in English", () => {
    const entries = byId(buildTcoMethodology("en"));
    expect(Object.fromEntries(Object.entries(entries).map(([id, e]) => [id, e.value]))).toEqual({
      zetikRates: "Pro €190 · Enterprise €490, €590 or €890",
      zetikDiscount: "15%",
      legacyLicense: "€280",
      legacyEscalation: "10%",
      windowsSql: "€4,000",
      itMaintenance: "€1,000",
      part11: "€1,500",
      seasonal: "3 months",
      horizon: "36 months",
      rounding: "€0.01",
      exclusions: "€0",
    });
  });

  it("explains every default with its amount in French", () => {
    const entries = byId(buildTcoMethodology("fr"));
    expect(Object.fromEntries(Object.entries(entries).map(([id, e]) => [id, e.value]))).toEqual({
      zetikRates: "Pro 190 € · Enterprise 490 €, 590 € ou 890 €",
      zetikDiscount: "15 %",
      legacyLicense: "280 €",
      legacyEscalation: "10 %",
      windowsSql: "4 000 €",
      itMaintenance: "1 000 €",
      part11: "1 500 €",
      seasonal: "3 mois",
      horizon: "36 mois",
      rounding: "0,01 €",
      exclusions: "0 €",
    });
  });

  it("labels every legacy default as an assumption and only Zetik rates as list prices", () => {
    const basis = Object.fromEntries(buildTcoMethodology("en").map((e) => [e.id, e.basis]));
    expect(basis).toEqual({
      zetikRates: "list_price",
      zetikDiscount: "list_price",
      legacyLicense: "assumption",
      legacyEscalation: "assumption",
      windowsSql: "assumption",
      itMaintenance: "assumption",
      part11: "assumption",
      seasonal: "assumption",
      horizon: "rule",
      rounding: "rule",
      exclusions: "rule",
    });
  });

  it("states the compounding rule with the rate in use", () => {
    const standard = byId(buildTcoMethodology("en")).legacyEscalation;
    expect(standard?.detail).toContain("Year 2 = Year 1 + 10%");
    expect(standard?.detail).toContain("Year 3 = Year 2 + 10%");
    const custom = byId(
      buildTcoMethodology("fr", {
        assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS, annualEscalationPercent: 7 },
      }),
    ).legacyEscalation;
    expect(custom?.detail).toContain("Année 2 = Année 1 + 7 %");
  });

  it("says that Year 3 compounds on the rounded Year 2 amount", () => {
    expect(byId(buildTcoMethodology("en")).rounding?.detail).toContain(
      "Year 3 is computed from the rounded Year 2 amount",
    );
    expect(byId(buildTcoMethodology("fr")).rounding?.detail).toContain(
      "l'année 3 est calculée à partir du montant arrondi de l'année 2",
    );
  });

  it("shows the edited value next to the default, and nothing when they match", () => {
    const edited = byId(
      buildTcoMethodology("en", {
        assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS, perPrinterAnnualLicenseCents: 32_050 },
      }),
    );
    expect(edited.legacyLicense).toMatchObject({ value: "€280", valueInUse: "€320.50" });
    expect(edited.windowsSql?.valueInUse).toBeNull();
    expect(edited.legacyEscalation?.valueInUse).toBeNull();
  });

  it("shows the seasonal duration in use only when the fleet has a surge", () => {
    const surge = (seasonalPrinters: number, seasonalMonths: number) =>
      byId(buildTcoMethodology("en", { surge: { seasonalPrinters, seasonalMonths } })).seasonal;
    expect(surge(20, 5)?.valueInUse).toBe("5 months");
    expect(surge(20, 1)?.valueInUse).toBe("1 month");
    expect(surge(20, 3)?.valueInUse).toBeNull();
    expect(surge(0, 5)?.valueInUse).toBeNull();
  });

  it("writes amounts without the euro sign for the PDF fonts", () => {
    const all = JSON.stringify(buildTcoMethodology("fr", { asciiCurrency: true }));
    expect(all).toContain("280 EUR");
    expect(all).not.toContain("€");
  });

  it("leaves no unresolved placeholder in either language", () => {
    for (const locale of ["en", "fr"] as const) {
      expect(JSON.stringify(buildTcoMethodology(locale).map(Object.values))).not.toMatch(
        /\{\w+\}/,
      );
    }
  });

  it("quotes the same Zetik rates and discount as the pricing page", () => {
    expect(PRICING_DICTIONARY.en.tierProPrice).toBe("€190 HT");
    expect(PRICING_DICTIONARY.en.tierEnterprisePrice).toBe("€490–890 HT");
    expect(PRICING_DICTIONARY.en.tierEnterprisePeriod).toContain("€590 standard");
    expect(PRICING_DICTIONARY.en.annualDiscountNote).toContain("15%");
    expect(zetikTierLabel("pro", "en")).toBe("Zetik Pro (€190 HT/mo/site)");
    expect(zetikTierLabel("enterprise_590", "fr")).toBe("Zetik Enterprise (590 € HT/mois/site)");
    expect(zetikTierLabel("enterprise_890", "fr", { asciiCurrency: true })).toBe(
      "Zetik Enterprise (890 EUR HT/mois/site)",
    );
  });
});
