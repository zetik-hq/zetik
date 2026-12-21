import { describe, expect, it } from "vitest";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  TCO_MAX_ESCALATION_PERCENT,
  TCO_MAX_IT_MAINT_ANNUAL_EUR,
  TCO_MAX_PART11_ANNUAL_EUR,
  TCO_MAX_PER_PRINTER_ANNUAL_EUR,
  TCO_MAX_PRINTERS,
  TCO_MAX_SITES,
  TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
  TCO_MIN_ESCALATION_PERCENT,
  TCO_MIN_PRINTERS,
  TCO_MIN_SITES,
} from "./tco-model.js";
import { TCO_DICTIONARY } from "./i18n.js";
import {
  DEFAULT_TCO_SHARE_STATE,
  TCO_SHARE_QUERY_KEYS,
  buildTcoShareUrl,
  mergeTcoShareSearch,
  parseTcoShareSearch,
  serializeTcoShareSearch,
  type TcoShareState,
} from "./tco-share-url.js";

describe("tco-share-url — neutral query-parameter serialization & validation", () => {
  it("round-trips Scenario A, Scenario B, tier override, annual discount, and custom assumptions", () => {
    const scenarioA: TcoShareState = {
      sites: SCENARIO_A_PRESET.sites,
      printers: SCENARIO_A_PRESET.printers,
      hasDedicatedWindowsSql: SCENARIO_A_PRESET.hasDedicatedWindowsSql,
      requiresPart11: SCENARIO_A_PRESET.requiresPart11,
      tierOverride: "auto",
      annualBillingDiscount: false,
      assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS },
    };

    const searchA = serializeTcoShareSearch(scenarioA);
    expect(searchA.startsWith("?")).toBe(true);
    expect(parseTcoShareSearch(searchA)).toEqual(scenarioA);

    const custom: TcoShareState = {
      sites: SCENARIO_B_PRESET.sites,
      printers: SCENARIO_B_PRESET.printers,
      hasDedicatedWindowsSql: false,
      requiresPart11: true,
      tierOverride: "enterprise_890",
      annualBillingDiscount: true,
      assumptions: {
        perPrinterAnnualLicenseCents: 35_000,
        annualEscalationPercent: 14,
        windowsSqlInfraPerSite36mCents: 520_000,
        annualItMaintenancePerSiteCents: 130_000,
        part11GovernanceAnnualPerSiteCents: 210_000,
      },
    };

    const searchCustom = serializeTcoShareSearch(custom);
    const params = new URLSearchParams(searchCustom);
    expect(params.get(TCO_SHARE_QUERY_KEYS.sites)).toBe("3");
    expect(params.get(TCO_SHARE_QUERY_KEYS.printers)).toBe("80");
    expect(params.get(TCO_SHARE_QUERY_KEYS.windowsSql)).toBe("0");
    expect(params.get(TCO_SHARE_QUERY_KEYS.part11)).toBe("1");
    expect(params.get(TCO_SHARE_QUERY_KEYS.tier)).toBe("enterprise_890");
    expect(params.get(TCO_SHARE_QUERY_KEYS.annualDiscount)).toBe("1");
    expect(params.get(TCO_SHARE_QUERY_KEYS.perPrinterLicenseEur)).toBe("350");
    expect(params.get(TCO_SHARE_QUERY_KEYS.escalationPercent)).toBe("14");
    expect(params.get(TCO_SHARE_QUERY_KEYS.windowsSqlPerSite36mEur)).toBe("5200");
    expect(params.get(TCO_SHARE_QUERY_KEYS.annualItMaintenanceEur)).toBe("1300");
    expect(params.get(TCO_SHARE_QUERY_KEYS.part11GovernanceAnnualEur)).toBe("2100");
    expect(parseTcoShareSearch(searchCustom)).toEqual(custom);

    // Builds clean localized share URLs without unrelated tracking parameters.
    expect(buildTcoShareUrl("https://zetik.io", "en", custom)).toBe(
      `https://zetik.io/tco${searchCustom}`,
    );
    expect(buildTcoShareUrl("https://zetik.io/", "fr", custom)).toBe(
      `https://zetik.io/fr/tco${searchCustom}`,
    );
  });

  it("preserves unrelated query parameters when merging into existing search", () => {
    const merged = mergeTcoShareSearch("?utm=plant-a&sites=1&keep=yes", {
      ...DEFAULT_TCO_SHARE_STATE,
      sites: 4,
      printers: 42,
    });
    const params = new URLSearchParams(merged);
    expect(params.get("utm")).toBe("plant-a");
    expect(params.get("keep")).toBe("yes");
    expect(params.get(TCO_SHARE_QUERY_KEYS.sites)).toBe("4");
    expect(params.get(TCO_SHARE_QUERY_KEYS.printers)).toBe("42");
    expect(parseTcoShareSearch(merged).sites).toBe(4);
    expect(parseTcoShareSearch(merged).printers).toBe(42);
  });

  it("clamps non-negative out-of-range numeric values to declared simulator bounds", () => {
    const high = parseTcoShareSearch(
      "?sites=999&printers=9999&license=999999&escalation=95&infra=99999999&maint=99999999&gov=99999999",
    );
    expect(high.sites).toBe(TCO_MAX_SITES);
    expect(high.printers).toBe(TCO_MAX_PRINTERS);
    expect(high.assumptions.perPrinterAnnualLicenseCents).toBe(TCO_MAX_PER_PRINTER_ANNUAL_EUR * 100);
    expect(high.assumptions.annualEscalationPercent).toBe(TCO_MAX_ESCALATION_PERCENT);
    expect(high.assumptions.windowsSqlInfraPerSite36mCents).toBe(
      TCO_MAX_WIN_SQL_PER_SITE_36M_EUR * 100,
    );
    expect(high.assumptions.annualItMaintenancePerSiteCents).toBe(
      TCO_MAX_IT_MAINT_ANNUAL_EUR * 100,
    );
    expect(high.assumptions.part11GovernanceAnnualPerSiteCents).toBe(
      TCO_MAX_PART11_ANNUAL_EUR * 100,
    );

    const low = parseTcoShareSearch(
      "?sites=0&printers=0&license=0&escalation=0&infra=0&maint=0&gov=0",
    );
    expect(low.sites).toBe(TCO_MIN_SITES);
    expect(low.printers).toBe(TCO_MIN_PRINTERS);
    expect(low.assumptions.perPrinterAnnualLicenseCents).toBe(0);
    expect(low.assumptions.annualEscalationPercent).toBe(TCO_MIN_ESCALATION_PERCENT);
    expect(low.assumptions.windowsSqlInfraPerSite36mCents).toBe(0);
    expect(low.assumptions.annualItMaintenancePerSiteCents).toBe(0);
    expect(low.assumptions.part11GovernanceAnnualPerSiteCents).toBe(0);
  });

  it("ignores unknown keys and falls back to Scenario A defaults for missing, negative, non-numeric, or duplicate values", () => {
    expect(parseTcoShareSearch("")).toEqual(DEFAULT_TCO_SHARE_STATE);
    expect(parseTcoShareSearch("?unknown=123&foo=bar")).toEqual(DEFAULT_TCO_SHARE_STATE);

    const negatives = parseTcoShareSearch(
      "?sites=-5&printers=-10&license=-100&escalation=-2&infra=-500&maint=-200&gov=-300",
    );
    expect(negatives).toEqual(DEFAULT_TCO_SHARE_STATE);

    const malformed = parseTcoShareSearch(
      `?sites=abc&printers=NaN&winsql=maybe&part11=2&tier=__proto__&annual=yes&license=12.5&escalation=Infinity&infra=1e4&maint=&gov=${"9".repeat(400)}`,
    );
    expect(malformed).toEqual(DEFAULT_TCO_SHARE_STATE);

    const duplicates = parseTcoShareSearch(
      "?sites=3&sites=5&printers=40&printers=80&winsql=0&winsql=1&tier=pro&tier=enterprise_490&license=100&license=200",
    );
    expect(duplicates).toEqual(DEFAULT_TCO_SHARE_STATE);

    // Every parsed number must be finite and never NaN.
    for (const val of [
      malformed.sites,
      malformed.printers,
      ...Object.values(malformed.assumptions),
    ]) {
      expect(Number.isFinite(val)).toBe(true);
      expect(Number.isNaN(val)).toBe(false);
    }

    // Accepts lowercase true/false aliases in addition to canonical 1/0, rejecting uppercase.
    const boolAliases = parseTcoShareSearch("?winsql=false&part11=true&annual=TRUE");
    expect(boolAliases.hasDedicatedWindowsSql).toBe(false);
    expect(boolAliases.requiresPart11).toBe(true);
    expect(boolAliases.annualBillingDiscount).toBe(false);

    // `winsql` defaults to `true`, so uppercase `FALSE` unambiguously verifies case-sensitive rejection.
    const upperFalse = parseTcoShareSearch("?winsql=FALSE");
    expect(upperFalse.hasDedicatedWindowsSql).toBe(true);
  });

  it("contains zero competitor trademarks in URL keys, presets, or newly added copy-link strings", () => {
    const forbidden = /\b(bartender|loftware|teklynx)\b/i;
    const serializedKeys = Object.values(TCO_SHARE_QUERY_KEYS).join(" ");
    const serializedUrl = buildTcoShareUrl("https://zetik.io", "en", {
      ...DEFAULT_TCO_SHARE_STATE,
      sites: SCENARIO_B_PRESET.sites,
      printers: SCENARIO_B_PRESET.printers,
      requiresPart11: true,
    });
    const presetsDump = JSON.stringify([
      SCENARIO_A_PRESET,
      SCENARIO_B_PRESET,
      DEFAULT_COMPETITOR_ASSUMPTIONS,
    ]);
    const newCopyDump = [
      TCO_DICTIONARY.en.copyLinkButton,
      TCO_DICTIONARY.en.copyLinkCopied,
      TCO_DICTIONARY.en.copyLinkError,
      TCO_DICTIONARY.fr.copyLinkButton,
      TCO_DICTIONARY.fr.copyLinkCopied,
      TCO_DICTIONARY.fr.copyLinkError,
    ].join("\n");

    expect(serializedKeys).not.toMatch(forbidden);
    expect(serializedUrl).not.toMatch(forbidden);
    expect(presetsDump).not.toMatch(forbidden);
    expect(newCopyDump).not.toMatch(forbidden);
    expect(TCO_DICTIONARY.fr.copyLinkCopied).toContain("é");
  });
});
