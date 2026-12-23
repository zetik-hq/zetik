import { createTranslator, type Locale, type TranslationParams } from "@zetik/ui";
import { TCO_DICTIONARY } from "./i18n.js";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  TCO_DEFAULT_SEASONAL_MONTHS,
  TCO_HORIZON_MONTHS,
  TCO_HORIZON_YEARS,
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  ZETIK_TIER_MONTHLY_RATE_CENTS,
  formatEuroCents,
  type CompetitorAssumptions,
  type SeasonalSurge,
  type ZetikTcoTier,
} from "./tco-model.js";

/**
 * Date of the disclosed defaults and rules. Change it by hand whenever a default,
 * a Zetik rate or a rule in `tco-model.ts` changes; it never follows the clock.
 */
export const TCO_METHODOLOGY_DATE = "2026-12-22";

/** Where a disclosed figure comes from. */
export type TcoMethodologyBasis = "list_price" | "assumption" | "rule";

export const TCO_METHODOLOGY_BASES: readonly TcoMethodologyBasis[] = [
  "list_price",
  "assumption",
  "rule",
];

export interface TcoMethodologyEntry {
  id: string;
  basis: TcoMethodologyBasis;
  label: string;
  /** Default figure, read from the same constants as the calculation. */
  value: string;
  /** Figure used by the current simulation when it differs from the default, else `null`. */
  valueInUse: string | null;
  detail: string;
}

export interface TcoMethodologyOptions {
  /** Assumptions of the current simulation. Defaults to the disclosed defaults. */
  assumptions?: CompetitorAssumptions;
  /** Seasonal surge of the current simulation. */
  surge?: SeasonalSurge;
  /** Writes `EUR` instead of the euro sign, for PDF standard fonts. */
  asciiCurrency?: boolean;
}

const TIER_PLANS: Readonly<Record<ZetikTcoTier, string>> = {
  pro: "Zetik Pro",
  enterprise_490: "Zetik Enterprise",
  enterprise_590: "Zetik Enterprise",
  enterprise_890: "Zetik Enterprise",
};

export function formatWholePercent(percent: number, locale: Locale): string {
  return locale === "fr" ? `${percent} %` : `${percent}%`;
}

export function formatMonths(count: number, locale: Locale): string {
  const t = createTranslator(TCO_DICTIONARY, locale);
  return count === 1 ? t("monthsOne") : t("monthsMany", { count });
}

/** Names a Zetik plan with its list price, for example "Zetik Pro (€190 HT/mo/site)". */
export function zetikTierLabel(
  tier: ZetikTcoTier,
  locale: Locale,
  options: { asciiCurrency?: boolean } = {},
): string {
  return createTranslator(TCO_DICTIONARY, locale)("tierOption", {
    plan: TIER_PLANS[tier],
    rate: formatEuroCents(ZETIK_TIER_MONTHLY_RATE_CENTS[tier], locale, options),
  });
}

/** Builds the disclosure shown on the TCO page and printed in the exported PDF. */
export function buildTcoMethodology(
  locale: Locale,
  options: TcoMethodologyOptions = {},
): readonly TcoMethodologyEntry[] {
  const translate = createTranslator(TCO_DICTIONARY, locale);
  const assumptions = options.assumptions ?? DEFAULT_COMPETITOR_ASSUMPTIONS;
  const euros = (cents: number) =>
    formatEuroCents(cents, locale, { asciiCurrency: options.asciiCurrency === true });
  const percent = (value: number) => formatWholePercent(value, locale);
  const params: TranslationParams = {
    pro: euros(ZETIK_TIER_MONTHLY_RATE_CENTS.pro),
    ent490: euros(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_490),
    ent590: euros(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_590),
    ent890: euros(ZETIK_TIER_MONTHLY_RATE_CENTS.enterprise_890),
    percent: percent(assumptions.annualEscalationPercent),
    months: TCO_HORIZON_MONTHS,
    years: TCO_HORIZON_YEARS,
  };
  const t = (key: Parameters<typeof translate>[0]) => translate(key, params);

  const assumption = (
    id: string,
    field: keyof CompetitorAssumptions,
    format: (value: number) => string,
    label: string,
    detail: string,
  ): TcoMethodologyEntry => ({
    id,
    basis: "assumption",
    label,
    value: format(DEFAULT_COMPETITOR_ASSUMPTIONS[field]),
    valueInUse:
      assumptions[field] === DEFAULT_COMPETITOR_ASSUMPTIONS[field]
        ? null
        : format(assumptions[field]),
    detail,
  });

  const { surge } = options;
  const surgeMonthsInUse =
    surge && surge.seasonalPrinters > 0 && surge.seasonalMonths !== TCO_DEFAULT_SEASONAL_MONTHS
      ? formatMonths(surge.seasonalMonths, locale)
      : null;

  return [
    {
      id: "zetikRates",
      basis: "list_price",
      label: t("methodZetikRatesLabel"),
      value: t("methodZetikRatesValue"),
      valueInUse: null,
      detail: t("methodZetikRatesDetail"),
    },
    {
      id: "zetikDiscount",
      basis: "list_price",
      label: t("methodZetikDiscountLabel"),
      value: percent(ZETIK_ANNUAL_DISCOUNT_PERCENT),
      valueInUse: null,
      detail: t("methodZetikDiscountDetail"),
    },
    assumption(
      "legacyLicense",
      "perPrinterAnnualLicenseCents",
      euros,
      t("methodLegacyLicenseLabel"),
      t("methodLegacyLicenseDetail"),
    ),
    assumption(
      "legacyEscalation",
      "annualEscalationPercent",
      percent,
      t("methodLegacyEscalationLabel"),
      t("methodLegacyEscalationDetail"),
    ),
    assumption(
      "windowsSql",
      "windowsSqlInfraPerSite36mCents",
      euros,
      t("methodWindowsSqlLabel"),
      t("methodWindowsSqlDetail"),
    ),
    assumption(
      "itMaintenance",
      "annualItMaintenancePerSiteCents",
      euros,
      t("methodItMaintenanceLabel"),
      t("methodItMaintenanceDetail"),
    ),
    assumption(
      "part11",
      "part11GovernanceAnnualPerSiteCents",
      euros,
      t("methodPart11Label"),
      t("methodPart11Detail"),
    ),
    {
      id: "seasonal",
      basis: "assumption",
      label: t("methodSeasonalLabel"),
      value: formatMonths(TCO_DEFAULT_SEASONAL_MONTHS, locale),
      valueInUse: surgeMonthsInUse,
      detail: t("methodSeasonalDetail"),
    },
    {
      id: "horizon",
      basis: "rule",
      label: t("methodHorizonLabel"),
      value: formatMonths(TCO_HORIZON_MONTHS, locale),
      valueInUse: null,
      detail: t("methodHorizonDetail"),
    },
    {
      id: "rounding",
      basis: "rule",
      label: t("methodRoundingLabel"),
      value: euros(1),
      valueInUse: null,
      detail: t("methodRoundingDetail"),
    },
    {
      id: "exclusions",
      basis: "rule",
      label: t("methodExclusionsLabel"),
      value: euros(0),
      valueInUse: null,
      detail: t("methodExclusionsDetail"),
    },
  ];
}
