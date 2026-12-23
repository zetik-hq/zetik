import { describe, expect, it } from "vitest";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  SEASONAL_LOGISTICS_PRESET,
} from "./tco-model.js";
import {
  DEFAULT_TCO_SHARE_STATE,
  buildTcoShareUrl,
  mergeTcoShareSearch,
  parseTcoShareSearch,
  serializeTcoShareSearch,
  type TcoShareState,
} from "./tco-share-url.js";

const V1_2_0_TAIL = "tier=auto&annual=0&license=280&escalation=10&infra=4000&maint=1000&gov=1500";

function stateFrom(preset: Partial<TcoShareState>): TcoShareState {
  return {
    ...DEFAULT_TCO_SHARE_STATE,
    ...preset,
    assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS },
  };
}

describe("tco-share-url: seasonal surge parameters", () => {
  it.each([
    {
      name: "Single-Site SME",
      preset: SCENARIO_A_PRESET,
      search: `?sites=1&printers=15&winsql=1&part11=0&${V1_2_0_TAIL}`,
    },
    {
      name: "Seasonal Peak Logistics Fleet",
      preset: SEASONAL_LOGISTICS_PRESET,
      search: `?sites=2&printers=40&winsql=1&part11=0&${V1_2_0_TAIL}&seasonal=20&months=3`,
    },
    {
      name: "Multi-Site Regulated",
      preset: SCENARIO_B_PRESET,
      search: `?sites=3&printers=80&winsql=1&part11=1&${V1_2_0_TAIL}`,
    },
  ])("round-trips the $name archetype through a literal URL", ({ preset, search }) => {
    const state = stateFrom(preset);
    expect(serializeTcoShareSearch(state)).toBe(search);
    expect(parseTcoShareSearch(search)).toEqual(state);
    expect(buildTcoShareUrl("https://zetik.io", "fr", state)).toBe(
      `https://zetik.io/fr/tco${search}`,
    );
  });

  it("round-trips a custom surge together with custom assumptions", () => {
    const state: TcoShareState = {
      ...stateFrom({ seasonalPrinters: 500, seasonalMonths: 12, tierOverride: "enterprise_890" }),
      assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS, perPrinterAnnualLicenseCents: 31_500 },
    };
    expect(parseTcoShareSearch(serializeTcoShareSearch(state))).toEqual(state);
  });

  it.each([
    { search: "", printers: 0, months: 3 },
    { search: "?seasonal=20", printers: 20, months: 3 },
    { search: "?months=6", printers: 0, months: 3 },
    { search: "?seasonal=500&months=12", printers: 500, months: 12 },
    { search: "?seasonal=501&months=13", printers: 500, months: 12 },
    { search: "?seasonal=99999999999999999999&months=99999999999", printers: 500, months: 12 },
    { search: "?seasonal=1&months=0", printers: 1, months: 1 },
    { search: "?seasonal=0&months=6", printers: 0, months: 3 },
    { search: "?seasonal=-4&months=6", printers: 0, months: 3 },
    { search: "?seasonal=4&months=-6", printers: 4, months: 3 },
    { search: "?seasonal=2.5&months=6", printers: 0, months: 3 },
    { search: "?seasonal=4&months=2.5", printers: 4, months: 3 },
    { search: "?seasonal=4&seasonal=9&months=6", printers: 0, months: 3 },
    { search: "?seasonal=4&months=6&months=7", printers: 4, months: 3 },
    { search: "?seasonal=abc&months=", printers: 0, months: 3 },
    { search: `?seasonal=${"9".repeat(400)}&months=6`, printers: 0, months: 3 },
    { search: "?seasonal=%E0%A4%A&months=%", printers: 0, months: 3 },
  ])("reads $search as $printers extra printers for $months months", (example) => {
    const state = parseTcoShareSearch(example.search);
    expect(state.seasonalPrinters).toBe(example.printers);
    expect(state.seasonalMonths).toBe(example.months);
  });

  it("removes stale surge parameters when the surge returns to zero", () => {
    const merged = mergeTcoShareSearch("?utm=plant-a&seasonal=20&months=6", {
      ...DEFAULT_TCO_SHARE_STATE,
      seasonalPrinters: 0,
      seasonalMonths: 6,
    });
    const params = new URLSearchParams(merged);
    expect(params.has("seasonal")).toBe(false);
    expect(params.has("months")).toBe(false);
    expect(params.get("utm")).toBe("plant-a");
  });

  it("bounds an out-of-range surge before it reaches the URL", () => {
    const search = serializeTcoShareSearch(
      stateFrom({ seasonalPrinters: 9_999, seasonalMonths: Number.NaN }),
    );
    const params = new URLSearchParams(search);
    expect(params.get("seasonal")).toBe("500");
    expect(params.get("months")).toBe("3");
  });
});
