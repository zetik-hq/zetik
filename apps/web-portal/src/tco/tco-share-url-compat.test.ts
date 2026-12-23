import { describe, expect, it } from "vitest";
import { calculateTco36Months } from "./tco-model.js";
import { parseTcoShareSearch, serializeTcoShareSearch } from "./tco-share-url.js";

/** Figures recorded from the v1.2.0 model. Each literal is a promise to a link already shared. */
const V1_2_0_URLS = [
  {
    name: "Scenario A preset",
    url: "https://zetik.io/tco?sites=1&printers=15&winsql=1&part11=0&tier=auto&annual=0&license=280&escalation=10&infra=4000&maint=1000&gov=1500",
    yearly: [420_000, 462_000, 508_200],
    legacyTotal: 2_090_200,
    zetikTotal: 684_000,
    net: 1_406_200,
    bps: 6_728,
  },
  {
    name: "Scenario B preset",
    url: "https://zetik.io/fr/tco?sites=3&printers=80&winsql=1&part11=1&tier=auto&annual=0&license=280&escalation=10&infra=4000&maint=1000&gov=1500",
    yearly: [2_690_000, 2_959_000, 3_254_900],
    legacyTotal: 11_003_900,
    zetikTotal: 6_372_000,
    net: 4_631_900,
    bps: 4_209,
  },
  {
    name: "custom assumptions, manual tier, annual billing",
    url: "https://zetik.io/tco?sites=3&printers=80&winsql=0&part11=1&tier=enterprise_890&annual=1&license=320&escalation=12&infra=5000&maint=1200&gov=2000",
    yearly: [3_160_000, 3_539_200, 3_963_904],
    legacyTotal: 10_663_104,
    zetikTotal: 8_170_200,
    net: 2_492_904,
    bps: 2_338,
  },
  {
    name: "partial URL with a tracking parameter",
    url: "https://zetik.io/tco?utm_source=newsletter&sites=4",
    yearly: [420_000, 462_000, 508_200],
    legacyTotal: 4_190_200,
    zetikTotal: 8_496_000,
    net: -4_305_800,
    bps: -10_276,
  },
  {
    name: "bare page",
    url: "https://zetik.io/tco",
    yearly: [420_000, 462_000, 508_200],
    legacyTotal: 2_090_200,
    zetikTotal: 684_000,
    net: 1_406_200,
    bps: 6_728,
  },
] as const;

describe("tco-share-url: v1.2.0 URLs already in circulation", () => {
  it.each(V1_2_0_URLS)("keeps the v1.2.0 figures for $name", (pinned) => {
    const state = parseTcoShareSearch(new URL(pinned.url).search);
    const result = calculateTco36Months({ ...state, referenceDate: "2026-06-01" });

    expect(result.competitorSoftwareYearlyCents).toEqual(pinned.yearly);
    expect(result.competitorTotal36mCents).toBe(pinned.legacyTotal);
    expect(result.zetikTotal36mCents).toBe(pinned.zetikTotal);
    expect(result.netSavings36mCents).toBe(pinned.net);
    expect(result.savingsPercentBps).toBe(pinned.bps);
  });

  it.each(V1_2_0_URLS.slice(0, 3))("re-serializes $name to the same query string", ({ url }) => {
    const { search } = new URL(url);
    expect(serializeTcoShareSearch(parseTcoShareSearch(search))).toBe(search);
  });
});
