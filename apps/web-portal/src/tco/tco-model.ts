import type { Locale } from "@zetik/ui";

/** Concrete Zetik commercial plan tier identifiers for TCO simulation. */
export type ZetikTcoTier = "pro" | "enterprise_490" | "enterprise_590" | "enterprise_890";

/** User-selectable tier mode: automatic selection or explicit manual override. */
export type ZetikTcoTierSelection = "auto" | ZetikTcoTier;

/** Canonical allowlist of selectable tier modes shared by UI and URL parser. */
export const ZETIK_TCO_TIER_SELECTIONS: readonly ZetikTcoTierSelection[] = [
  "auto",
  "pro",
  "enterprise_490",
  "enterprise_590",
  "enterprise_890",
];

/** Documented monthly HT rate per industrial site in integer euro cents. */
export const ZETIK_TIER_MONTHLY_RATE_CENTS: Readonly<Record<ZetikTcoTier, number>> = {
  pro: 19_000, // €190.00 HT/month/site
  enterprise_490: 49_000, // €490.00 HT/month/site
  enterprise_590: 59_000, // €590.00 HT/month/site
  enterprise_890: 89_000, // €890.00 HT/month/site
};

/** Optional annual billing commitment discount percentage. */
export const ZETIK_ANNUAL_DISCOUNT_PERCENT = 15;

/** Fixed TCO projection horizon in months (3 years). */
export const TCO_HORIZON_MONTHS = 36;

const MONTHS_PER_YEAR = 12;

/** Projection horizon in whole years, for annual cost lines. */
export const TCO_HORIZON_YEARS = TCO_HORIZON_MONTHS / MONTHS_PER_YEAR;

export const TCO_MIN_SITES = 1;
export const TCO_MAX_SITES = 50;
export const TCO_MIN_PRINTERS = 1;
export const TCO_MAX_PRINTERS = 500;
export const TCO_MIN_SEASONAL_PRINTERS = 0;
export const TCO_MAX_SEASONAL_PRINTERS = 500;
export const TCO_MIN_SEASONAL_MONTHS = 1;
export const TCO_MAX_SEASONAL_MONTHS = MONTHS_PER_YEAR;
/** Surge duration used when none is given, and whenever there is no seasonal printer. */
export const TCO_DEFAULT_SEASONAL_MONTHS = 3;
export const TCO_MIN_ESCALATION_PERCENT = 0;
export const TCO_MAX_ESCALATION_PERCENT = 50;
export const TCO_MIN_EUR_ASSUMPTION = 0;
export const TCO_MAX_PER_PRINTER_ANNUAL_EUR = 10_000;
export const TCO_MAX_WIN_SQL_PER_SITE_36M_EUR = 1_000_000;
export const TCO_MAX_IT_MAINT_ANNUAL_EUR = 500_000;
export const TCO_MAX_PART11_ANNUAL_EUR = 500_000;

/**
 * Editable competitor baseline assumptions, strictly in integer euro cents
 * and integer percentages to guarantee zero floating-point rounding drift.
 */
export interface CompetitorAssumptions {
  /** Incumbent per-printer annual license fee in euro cents (default: €280/printer/yr). */
  perPrinterAnnualLicenseCents: number;
  /** Compounded annual price escalation percentage (default: 10%). */
  annualEscalationPercent: number;
  /** Windows Server + CAL + SQL licenses per site over 36 months in euro cents (default: €4,000/site). */
  windowsSqlInfraPerSite36mCents: number;
  /** Annual Windows / spooler IT maintenance cost per site in euro cents (default: €1,000/site/yr). */
  annualItMaintenancePerSiteCents: number;
  /** Annual 21 CFR Part 11 quality governance license add-on per site in euro cents (default: €1,500/site/yr). */
  part11GovernanceAnnualPerSiteCents: number;
}

/**
 * Default legacy-suite assumptions. They have no public per-product price citation,
 * so every surface must present them as editable assumptions, not as sourced prices.
 */
export const DEFAULT_COMPETITOR_ASSUMPTIONS: Readonly<CompetitorAssumptions> = {
  perPrinterAnnualLicenseCents: 28_000,
  annualEscalationPercent: 10,
  windowsSqlInfraPerSite36mCents: 400_000,
  annualItMaintenancePerSiteCents: 100_000,
  part11GovernanceAnnualPerSiteCents: 150_000,
};

/** Complete input state for the 36-month TCO/ROI simulation. */
export interface TcoSimulationInput {
  /** Number of industrial sites (clamped to 1..50). */
  sites: number;
  /** Total number of thermal printers across sites (clamped to 1..500). */
  printers: number;
  /** Extra printers added on top of `printers` during the yearly peak (clamped to 0..500, default 0). */
  seasonalPrinters?: number;
  /** Months per year the extra printers are licensed (clamped to 1..12, default 3). */
  seasonalMonths?: number;
  /** Whether the site runs dedicated Windows Server / SQL infrastructure. */
  hasDedicatedWindowsSql: boolean;
  /** Whether FDA 21 CFR Part 11 / Annex 11 four-eyes validation is required. */
  requiresPart11: boolean;
  /** Automatic tier selection or manual override across Pro / Enterprise bands. */
  tierOverride?: ZetikTcoTierSelection;
  /** Whether the optional 15% annual billing discount is applied. */
  annualBillingDiscount?: boolean;
  /** Optional custom legacy-suite assumptions (defaults to `DEFAULT_COMPETITOR_ASSUMPTIONS`). */
  assumptions?: CompetitorAssumptions;
  /** Deterministic ISO YYYY-MM-DD reference date for reports and exports. */
  referenceDate: string;
}

/** Single-Site SME archetype (1 site, 15 printers). Figures are frozen since v1.2.0. */
export const SCENARIO_A_PRESET: Readonly<Omit<TcoSimulationInput, "referenceDate">> = {
  sites: 1,
  printers: 15,
  hasDedicatedWindowsSql: true,
  requiresPart11: false,
  tierOverride: "auto",
  annualBillingDiscount: false,
};

/**
 * Seasonal Peak Logistics Fleet archetype: 2 warehouses, 40 permanent printers,
 * 20 more for a 3-month peak. The fleet size is illustrative.
 */
export const SEASONAL_LOGISTICS_PRESET: Readonly<Omit<TcoSimulationInput, "referenceDate">> = {
  sites: 2,
  printers: 40,
  seasonalPrinters: 20,
  seasonalMonths: TCO_DEFAULT_SEASONAL_MONTHS,
  hasDedicatedWindowsSql: true,
  requiresPart11: false,
  tierOverride: "auto",
  annualBillingDiscount: false,
};

/** Multi-Site Regulated archetype (3 sites, 80 printers, 21 CFR Part 11). Figures are frozen since v1.2.0. */
export const SCENARIO_B_PRESET: Readonly<Omit<TcoSimulationInput, "referenceDate">> = {
  sites: 3,
  printers: 80,
  hasDedicatedWindowsSql: true,
  requiresPart11: true,
  tierOverride: "auto",
  annualBillingDiscount: false,
};

/** Extra printers added to the permanent fleet for part of each year. */
export interface SeasonalSurge {
  seasonalPrinters: number;
  seasonalMonths: number;
}

/** Deterministic 36-month TCO/ROI output strictly in integer euro cents & basis points. */
export interface TcoSimulationResult {
  referenceDate: string;
  input: SeasonalSurge & {
    sites: number;
    printers: number;
    hasDedicatedWindowsSql: boolean;
    requiresPart11: boolean;
    tierOverride: ZetikTcoTierSelection;
    annualBillingDiscount: boolean;
  };
  assumptions: CompetitorAssumptions;
  autoSelectedTier: ZetikTcoTier;
  selectedTier: ZetikTcoTier;
  /** Standard list monthly rate per site in euro cents before annual discount. */
  zetikMonthlyPerSiteCents: number;
  /** Effective monthly rate per site in euro cents after optional 15% annual discount. */
  zetikEffectiveMonthlyPerSiteCents: number;
  /** Standard Zetik 36-month total in euro cents before annual discount. */
  zetikListTotal36mCents: number;
  /** Savings from the optional 15% annual billing discount over 36 months in euro cents. */
  zetikAnnualDiscountSavings36mCents: number;
  /** Final Zetik 36-month software TCO in euro cents. */
  zetikTotal36mCents: number;
  /** Zetik Windows/SQL infrastructure cost over 36 months (always 0). */
  zetikWindowsSql36mCents: 0;
  /** Zetik Windows/Spooler IT maintenance cost over 36 months (always 0). */
  zetikItMaintenance36mCents: 0;
  /** Competitor software subscription per year [Year 1, Year 2, Year 3] in euro cents. */
  competitorSoftwareYearlyCents: readonly [number, number, number];
  /** Year 1 share of the software line caused by seasonal printers, in euro cents. */
  competitorSeasonalYearlyCents: number;
  /** Competitor 36-month software subscription (+ Part 11 governance if required) in euro cents. */
  competitorSoftware36mCents: number;
  /** Competitor 36-month Windows Server + CAL + SQL infrastructure cost in euro cents. */
  competitorWindowsSql36mCents: number;
  /** Competitor 36-month Windows / Spooler IT maintenance cost in euro cents. */
  competitorItMaintenance36mCents: number;
  /** Competitor total 36-month TCO in euro cents. */
  competitorTotal36mCents: number;
  /** Net 36-month savings (`competitorTotal36mCents - zetikTotal36mCents`) in euro cents. */
  netSavings36mCents: number;
  /** Average annual net savings in euro cents. */
  annualAverageSavingsCents: number;
  /** Net savings percentage in basis points (`6728` = 67.28%). */
  savingsPercentBps: number;
}

function clampInt(value: number, min: number, max: number): number {
  const safe = Number.isFinite(value) ? Math.trunc(value) : min;
  return Math.min(max, Math.max(min, safe));
}

/**
 * Bounds a seasonal surge. A fleet with no seasonal printer has a single form
 * (`0` printers, default months), so equal figures always share the same URL.
 */
export function clampSeasonalSurge(
  seasonalPrinters: number,
  seasonalMonths: number,
): SeasonalSurge {
  const printers = clampInt(
    seasonalPrinters,
    TCO_MIN_SEASONAL_PRINTERS,
    TCO_MAX_SEASONAL_PRINTERS,
  );
  const months =
    printers > 0 && Number.isFinite(seasonalMonths) ? seasonalMonths : TCO_DEFAULT_SEASONAL_MONTHS;
  return {
    seasonalPrinters: printers,
    seasonalMonths: clampInt(months, TCO_MIN_SEASONAL_MONTHS, TCO_MAX_SEASONAL_MONTHS),
  };
}

/**
 * The model's only rounding rule: nearest integer, halves away from zero, computed on
 * integers. It runs once per computed amount, never per printer or month. Year 3 compounds on
 * the rounded Year 2 amount.
 */
function divRoundInt(numerator: number, denominator: number): number {
  if (denominator <= 0) {
    return 0;
  }
  const sign = numerator < 0 ? -1 : 1;
  const absNum = Math.abs(numerator);
  return sign * Math.floor((absNum + Math.floor(denominator / 2)) / denominator);
}

/** Auto-selects Zetik Pro (single site, no Part 11) or Zetik Enterprise €590 (multi-site or Part 11). */
export function resolveAutoZetikTier(sites: number, requiresPart11: boolean): ZetikTcoTier {
  return sites > 1 || requiresPart11 ? "enterprise_590" : "pro";
}

/**
 * Pure deterministic 36-month TCO/ROI calculator operating strictly in integer euro cents.
 */
export function calculateTco36Months(rawInput: TcoSimulationInput): TcoSimulationResult {
  const sites = clampInt(rawInput.sites, TCO_MIN_SITES, TCO_MAX_SITES);
  const printers = clampInt(rawInput.printers, TCO_MIN_PRINTERS, TCO_MAX_PRINTERS);
  const { seasonalPrinters, seasonalMonths } = clampSeasonalSurge(
    rawInput.seasonalPrinters ?? TCO_MIN_SEASONAL_PRINTERS,
    rawInput.seasonalMonths ?? TCO_DEFAULT_SEASONAL_MONTHS,
  );
  const hasDedicatedWindowsSql = Boolean(rawInput.hasDedicatedWindowsSql);
  const requiresPart11 = Boolean(rawInput.requiresPart11);
  const tierOverride: ZetikTcoTierSelection = rawInput.tierOverride ?? "auto";
  const annualBillingDiscount = Boolean(rawInput.annualBillingDiscount);

  const rawAssumptions = rawInput.assumptions ?? DEFAULT_COMPETITOR_ASSUMPTIONS;
  const assumptions: CompetitorAssumptions = {
    perPrinterAnnualLicenseCents: clampInt(
      rawAssumptions.perPrinterAnnualLicenseCents,
      TCO_MIN_EUR_ASSUMPTION * 100,
      TCO_MAX_PER_PRINTER_ANNUAL_EUR * 100,
    ),
    annualEscalationPercent: clampInt(
      rawAssumptions.annualEscalationPercent,
      TCO_MIN_ESCALATION_PERCENT,
      TCO_MAX_ESCALATION_PERCENT,
    ),
    windowsSqlInfraPerSite36mCents: clampInt(
      rawAssumptions.windowsSqlInfraPerSite36mCents,
      TCO_MIN_EUR_ASSUMPTION * 100,
      TCO_MAX_WIN_SQL_PER_SITE_36M_EUR * 100,
    ),
    annualItMaintenancePerSiteCents: clampInt(
      rawAssumptions.annualItMaintenancePerSiteCents,
      TCO_MIN_EUR_ASSUMPTION * 100,
      TCO_MAX_IT_MAINT_ANNUAL_EUR * 100,
    ),
    part11GovernanceAnnualPerSiteCents: clampInt(
      rawAssumptions.part11GovernanceAnnualPerSiteCents,
      TCO_MIN_EUR_ASSUMPTION * 100,
      TCO_MAX_PART11_ANNUAL_EUR * 100,
    ),
  };

  const autoSelectedTier = resolveAutoZetikTier(sites, requiresPart11);
  const selectedTier: ZetikTcoTier = tierOverride === "auto" ? autoSelectedTier : tierOverride;

  const zetikMonthlyPerSiteCents = ZETIK_TIER_MONTHLY_RATE_CENTS[selectedTier];
  const zetikEffectiveMonthlyPerSiteCents = annualBillingDiscount
    ? divRoundInt(zetikMonthlyPerSiteCents * (100 - ZETIK_ANNUAL_DISCOUNT_PERCENT), 100)
    : zetikMonthlyPerSiteCents;

  const zetikListTotal36mCents = zetikMonthlyPerSiteCents * TCO_HORIZON_MONTHS * sites;
  const zetikTotal36mCents = zetikEffectiveMonthlyPerSiteCents * TCO_HORIZON_MONTHS * sites;
  const zetikAnnualDiscountSavings36mCents = zetikListTotal36mCents - zetikTotal36mCents;

  // Competitor software subscription compounded annually across 3 years.
  // Seasonal printers are licensed pro rata: printers x annual license x months / 12.
  const competitorSeasonalYearlyCents = divRoundInt(
    seasonalPrinters * assumptions.perPrinterAnnualLicenseCents * seasonalMonths,
    MONTHS_PER_YEAR,
  );
  const year1SoftwareBase =
    printers * assumptions.perPrinterAnnualLicenseCents +
    competitorSeasonalYearlyCents +
    (requiresPart11 ? sites * assumptions.part11GovernanceAnnualPerSiteCents : 0);
  const escalationFactor = 100 + assumptions.annualEscalationPercent;
  const year2Software = divRoundInt(year1SoftwareBase * escalationFactor, 100);
  const year3Software = divRoundInt(year2Software * escalationFactor, 100);
  const competitorSoftwareYearlyCents: readonly [number, number, number] = [
    year1SoftwareBase,
    year2Software,
    year3Software,
  ];
  const competitorSoftware36mCents = year1SoftwareBase + year2Software + year3Software;

  const competitorWindowsSql36mCents = hasDedicatedWindowsSql
    ? sites * assumptions.windowsSqlInfraPerSite36mCents
    : 0;
  const competitorItMaintenance36mCents = hasDedicatedWindowsSql
    ? sites * assumptions.annualItMaintenancePerSiteCents * TCO_HORIZON_YEARS
    : 0;

  const competitorTotal36mCents =
    competitorSoftware36mCents + competitorWindowsSql36mCents + competitorItMaintenance36mCents;

  const netSavings36mCents = competitorTotal36mCents - zetikTotal36mCents;
  const annualAverageSavingsCents = divRoundInt(netSavings36mCents, TCO_HORIZON_YEARS);
  const savingsPercentBps =
    competitorTotal36mCents > 0
      ? divRoundInt(netSavings36mCents * 10_000, competitorTotal36mCents)
      : 0;

  return {
    referenceDate: rawInput.referenceDate,
    input: {
      sites,
      printers,
      seasonalPrinters,
      seasonalMonths,
      hasDedicatedWindowsSql,
      requiresPart11,
      tierOverride,
      annualBillingDiscount,
    },
    assumptions,
    autoSelectedTier,
    selectedTier,
    zetikMonthlyPerSiteCents,
    zetikEffectiveMonthlyPerSiteCents,
    zetikListTotal36mCents,
    zetikAnnualDiscountSavings36mCents,
    zetikTotal36mCents,
    zetikWindowsSql36mCents: 0,
    zetikItMaintenance36mCents: 0,
    competitorSoftwareYearlyCents,
    competitorSeasonalYearlyCents,
    competitorSoftware36mCents,
    competitorWindowsSql36mCents,
    competitorItMaintenance36mCents,
    competitorTotal36mCents,
    netSavings36mCents,
    annualAverageSavingsCents,
    savingsPercentBps,
  };
}

function formatGroupedInteger(absWhole: number, separator: string): string {
  const digits = String(absWhole);
  let out = "";
  for (let i = 0; i < digits.length; i += 1) {
    const posFromRight = digits.length - i;
    if (i > 0 && posFromRight % 3 === 0) {
      out += separator;
    }
    out += digits[i];
  }
  return out;
}

/**
 * Deterministic locale-aware euro-cent formatter (no `Intl` locale-data variance across OSes).
 * Uses `EUR` suffix when `asciiCurrency` is true (for WinAnsi-safe `pdf-lib` StandardFonts).
 */
export function formatEuroCents(
  cents: number,
  locale: Locale,
  options: { asciiCurrency?: boolean; alwaysShowCents?: boolean } = {},
): string {
  const safeCents = Number.isFinite(cents) ? Math.trunc(cents) : 0;
  const sign = safeCents < 0 ? "-" : "";
  const absCents = Math.abs(safeCents);
  const whole = Math.floor(absCents / 100);
  const remainder = absCents % 100;
  const showCents = options.alwaysShowCents === true || remainder !== 0;
  const centsStr = showCents ? String(remainder).padStart(2, "0") : "";

  if (locale === "fr") {
    const grouped = formatGroupedInteger(whole, " ");
    const numberPart = showCents ? `${grouped},${centsStr}` : grouped;
    return `${sign}${numberPart} ${options.asciiCurrency ? "EUR" : "€"}`;
  }

  const grouped = formatGroupedInteger(whole, ",");
  const numberPart = showCents ? `${grouped}.${centsStr}` : grouped;
  return options.asciiCurrency ? `${sign}EUR ${numberPart}` : `${sign}€${numberPart}`;
}

/** Formats basis points (e.g., `6728` -> `"67.3%"` in EN, `"67,3 %"` in FR). */
export function formatPercentBps(bps: number, locale: Locale): string {
  const tenths = divRoundInt(bps, 10);
  const sign = tenths < 0 ? "-" : "";
  const absTenths = Math.abs(tenths);
  const whole = Math.floor(absTenths / 10);
  const frac = absTenths % 10;
  if (locale === "fr") {
    return `${sign}${whole},${frac} %`;
  }
  return `${sign}${whole}.${frac}%`;
}
