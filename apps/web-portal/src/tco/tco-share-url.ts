import { trimEndChars, type Locale } from "@zetik/ui";
import { buildPortalPath } from "../router.js";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  TCO_DEFAULT_SEASONAL_MONTHS,
  TCO_MAX_ESCALATION_PERCENT,
  TCO_MAX_IT_MAINT_ANNUAL_EUR,
  TCO_MAX_PART11_ANNUAL_EUR,
  TCO_MAX_PER_PRINTER_ANNUAL_EUR,
  TCO_MAX_PRINTERS,
  TCO_MAX_SEASONAL_MONTHS,
  TCO_MAX_SEASONAL_PRINTERS,
  TCO_MAX_SITES,
  TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
  TCO_MIN_ESCALATION_PERCENT,
  TCO_MIN_EUR_ASSUMPTION,
  TCO_MIN_PRINTERS,
  TCO_MIN_SEASONAL_MONTHS,
  TCO_MIN_SEASONAL_PRINTERS,
  TCO_MIN_SITES,
  ZETIK_TCO_TIER_SELECTIONS,
  clampSeasonalSurge,
  type CompetitorAssumptions,
  type SeasonalSurge,
  type ZetikTcoTierSelection,
} from "./tco-model.js";

/** Strictly neutral query parameter keys for shareable `/tco` URLs (zero competitor brands). */
export const TCO_SHARE_QUERY_KEYS = {
  sites: "sites",
  printers: "printers",
  windowsSql: "winsql",
  part11: "part11",
  tier: "tier",
  annualDiscount: "annual",
  perPrinterLicenseEur: "license",
  escalationPercent: "escalation",
  windowsSqlPerSite36mEur: "infra",
  annualItMaintenanceEur: "maint",
  part11GovernanceAnnualEur: "gov",
  // Written only when there is a surge, so URLs without one stay identical to v1.2.0.
  seasonalPrinters: "seasonal",
  seasonalMonths: "months",
} as const;

/** Serializable TCO simulator input state stored in query parameters. */
export interface TcoShareState extends SeasonalSurge {
  sites: number;
  printers: number;
  hasDedicatedWindowsSql: boolean;
  requiresPart11: boolean;
  tierOverride: ZetikTcoTierSelection;
  annualBillingDiscount: boolean;
  assumptions: CompetitorAssumptions;
}

/** Scenario A baseline state used as the safe fallback for missing or invalid query values. */
export const DEFAULT_TCO_SHARE_STATE: Readonly<TcoShareState> = {
  sites: SCENARIO_A_PRESET.sites,
  printers: SCENARIO_A_PRESET.printers,
  seasonalPrinters: TCO_MIN_SEASONAL_PRINTERS,
  seasonalMonths: TCO_DEFAULT_SEASONAL_MONTHS,
  hasDedicatedWindowsSql: SCENARIO_A_PRESET.hasDedicatedWindowsSql,
  requiresPart11: SCENARIO_A_PRESET.requiresPart11,
  tierOverride: "auto",
  annualBillingDiscount: false,
  assumptions: { ...DEFAULT_COMPETITOR_ASSUMPTIONS },
};

const TIER_ALLOWLIST: ReadonlySet<string> = new Set(ZETIK_TCO_TIER_SELECTIONS);
const UNSIGNED_INT_PATTERN = /^\d+$/;

function readSingleParam(params: URLSearchParams, key: string): string | null {
  const values = params.getAll(key);
  if (values.length !== 1) {
    return null;
  }
  return values[0] ?? null;
}

function clampBoundedInt(value: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(value)) {
    return fallback;
  }
  return Math.min(max, Math.max(min, Math.trunc(value)));
}

function parseBoundedIntParam(
  params: URLSearchParams,
  key: string,
  min: number,
  max: number,
  fallback: number,
): number {
  const raw = readSingleParam(params, key);
  if (raw === null) {
    return fallback;
  }
  const trimmed = raw.trim();
  // Reject negative, decimal, exponential, empty, and non-numeric strings so they fall back safely.
  if (!UNSIGNED_INT_PATTERN.test(trimmed)) {
    return fallback;
  }
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) {
    return fallback;
  }
  return Math.min(max, Math.max(min, Math.trunc(parsed)));
}

function parseBooleanParam(params: URLSearchParams, key: string, fallback: boolean): boolean {
  const raw = readSingleParam(params, key);
  if (raw === null) {
    return fallback;
  }
  const trimmed = raw.trim();
  if (trimmed === "1" || trimmed === "true") {
    return true;
  }
  if (trimmed === "0" || trimmed === "false") {
    return false;
  }
  return fallback;
}

function parseTierParam(
  params: URLSearchParams,
  key: string,
  fallback: ZetikTcoTierSelection,
): ZetikTcoTierSelection {
  const raw = readSingleParam(params, key);
  if (raw === null) {
    return fallback;
  }
  const trimmed = raw.trim();
  if (TIER_ALLOWLIST.has(trimmed)) {
    return trimmed as ZetikTcoTierSelection;
  }
  return fallback;
}

/** Clamps every numeric field in a `TcoShareState` to declared simulator bounds. */
export function clampTcoShareState(state: TcoShareState): TcoShareState {
  const tierOverride: ZetikTcoTierSelection = TIER_ALLOWLIST.has(state.tierOverride)
    ? state.tierOverride
    : DEFAULT_TCO_SHARE_STATE.tierOverride;

  return {
    sites: clampBoundedInt(state.sites, TCO_MIN_SITES, TCO_MAX_SITES, DEFAULT_TCO_SHARE_STATE.sites),
    printers: clampBoundedInt(
      state.printers,
      TCO_MIN_PRINTERS,
      TCO_MAX_PRINTERS,
      DEFAULT_TCO_SHARE_STATE.printers,
    ),
    ...clampSeasonalSurge(state.seasonalPrinters, state.seasonalMonths),
    hasDedicatedWindowsSql: Boolean(state.hasDedicatedWindowsSql),
    requiresPart11: Boolean(state.requiresPart11),
    tierOverride,
    annualBillingDiscount: Boolean(state.annualBillingDiscount),
    assumptions: {
      perPrinterAnnualLicenseCents: clampBoundedInt(
        state.assumptions.perPrinterAnnualLicenseCents,
        TCO_MIN_EUR_ASSUMPTION * 100,
        TCO_MAX_PER_PRINTER_ANNUAL_EUR * 100,
        DEFAULT_COMPETITOR_ASSUMPTIONS.perPrinterAnnualLicenseCents,
      ),
      annualEscalationPercent: clampBoundedInt(
        state.assumptions.annualEscalationPercent,
        TCO_MIN_ESCALATION_PERCENT,
        TCO_MAX_ESCALATION_PERCENT,
        DEFAULT_COMPETITOR_ASSUMPTIONS.annualEscalationPercent,
      ),
      windowsSqlInfraPerSite36mCents: clampBoundedInt(
        state.assumptions.windowsSqlInfraPerSite36mCents,
        TCO_MIN_EUR_ASSUMPTION * 100,
        TCO_MAX_WIN_SQL_PER_SITE_36M_EUR * 100,
        DEFAULT_COMPETITOR_ASSUMPTIONS.windowsSqlInfraPerSite36mCents,
      ),
      annualItMaintenancePerSiteCents: clampBoundedInt(
        state.assumptions.annualItMaintenancePerSiteCents,
        TCO_MIN_EUR_ASSUMPTION * 100,
        TCO_MAX_IT_MAINT_ANNUAL_EUR * 100,
        DEFAULT_COMPETITOR_ASSUMPTIONS.annualItMaintenancePerSiteCents,
      ),
      part11GovernanceAnnualPerSiteCents: clampBoundedInt(
        state.assumptions.part11GovernanceAnnualPerSiteCents,
        TCO_MIN_EUR_ASSUMPTION * 100,
        TCO_MAX_PART11_ANNUAL_EUR * 100,
        DEFAULT_COMPETITOR_ASSUMPTIONS.part11GovernanceAnnualPerSiteCents,
      ),
    },
  };
}

/**
 * Strictly parses a `/tco` query string into a validated, bounded `TcoShareState`.
 * Clamps non-negative out-of-range integers to declared bounds, ignores unknown keys,
 * and falls back to Scenario A defaults on missing, duplicate, negative, or invalid values.
 */
export function parseTcoShareSearch(search: string): TcoShareState {
  const normalized = search.startsWith("?") ? search.slice(1) : search;
  const params = new URLSearchParams(normalized);
  const defaults = DEFAULT_TCO_SHARE_STATE;

  const licenseEur = parseBoundedIntParam(
    params,
    TCO_SHARE_QUERY_KEYS.perPrinterLicenseEur,
    TCO_MIN_EUR_ASSUMPTION,
    TCO_MAX_PER_PRINTER_ANNUAL_EUR,
    Math.trunc(defaults.assumptions.perPrinterAnnualLicenseCents / 100),
  );
  const infraEur = parseBoundedIntParam(
    params,
    TCO_SHARE_QUERY_KEYS.windowsSqlPerSite36mEur,
    TCO_MIN_EUR_ASSUMPTION,
    TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
    Math.trunc(defaults.assumptions.windowsSqlInfraPerSite36mCents / 100),
  );
  const maintEur = parseBoundedIntParam(
    params,
    TCO_SHARE_QUERY_KEYS.annualItMaintenanceEur,
    TCO_MIN_EUR_ASSUMPTION,
    TCO_MAX_IT_MAINT_ANNUAL_EUR,
    Math.trunc(defaults.assumptions.annualItMaintenancePerSiteCents / 100),
  );
  const govEur = parseBoundedIntParam(
    params,
    TCO_SHARE_QUERY_KEYS.part11GovernanceAnnualEur,
    TCO_MIN_EUR_ASSUMPTION,
    TCO_MAX_PART11_ANNUAL_EUR,
    Math.trunc(defaults.assumptions.part11GovernanceAnnualPerSiteCents / 100),
  );

  return {
    sites: parseBoundedIntParam(
      params,
      TCO_SHARE_QUERY_KEYS.sites,
      TCO_MIN_SITES,
      TCO_MAX_SITES,
      defaults.sites,
    ),
    printers: parseBoundedIntParam(
      params,
      TCO_SHARE_QUERY_KEYS.printers,
      TCO_MIN_PRINTERS,
      TCO_MAX_PRINTERS,
      defaults.printers,
    ),
    ...clampSeasonalSurge(
      parseBoundedIntParam(
        params,
        TCO_SHARE_QUERY_KEYS.seasonalPrinters,
        TCO_MIN_SEASONAL_PRINTERS,
        TCO_MAX_SEASONAL_PRINTERS,
        defaults.seasonalPrinters,
      ),
      parseBoundedIntParam(
        params,
        TCO_SHARE_QUERY_KEYS.seasonalMonths,
        TCO_MIN_SEASONAL_MONTHS,
        TCO_MAX_SEASONAL_MONTHS,
        defaults.seasonalMonths,
      ),
    ),
    hasDedicatedWindowsSql: parseBooleanParam(
      params,
      TCO_SHARE_QUERY_KEYS.windowsSql,
      defaults.hasDedicatedWindowsSql,
    ),
    requiresPart11: parseBooleanParam(
      params,
      TCO_SHARE_QUERY_KEYS.part11,
      defaults.requiresPart11,
    ),
    tierOverride: parseTierParam(params, TCO_SHARE_QUERY_KEYS.tier, defaults.tierOverride),
    annualBillingDiscount: parseBooleanParam(
      params,
      TCO_SHARE_QUERY_KEYS.annualDiscount,
      defaults.annualBillingDiscount,
    ),
    assumptions: {
      perPrinterAnnualLicenseCents: licenseEur * 100,
      annualEscalationPercent: parseBoundedIntParam(
        params,
        TCO_SHARE_QUERY_KEYS.escalationPercent,
        TCO_MIN_ESCALATION_PERCENT,
        TCO_MAX_ESCALATION_PERCENT,
        defaults.assumptions.annualEscalationPercent,
      ),
      windowsSqlInfraPerSite36mCents: infraEur * 100,
      annualItMaintenancePerSiteCents: maintEur * 100,
      part11GovernanceAnnualPerSiteCents: govEur * 100,
    },
  };
}

function writeTcoParams(params: URLSearchParams, state: TcoShareState): void {
  const safe = clampTcoShareState(state);
  params.set(TCO_SHARE_QUERY_KEYS.sites, String(safe.sites));
  params.set(TCO_SHARE_QUERY_KEYS.printers, String(safe.printers));
  params.set(TCO_SHARE_QUERY_KEYS.windowsSql, safe.hasDedicatedWindowsSql ? "1" : "0");
  params.set(TCO_SHARE_QUERY_KEYS.part11, safe.requiresPart11 ? "1" : "0");
  params.set(TCO_SHARE_QUERY_KEYS.tier, safe.tierOverride);
  params.set(TCO_SHARE_QUERY_KEYS.annualDiscount, safe.annualBillingDiscount ? "1" : "0");
  params.set(
    TCO_SHARE_QUERY_KEYS.perPrinterLicenseEur,
    String(Math.trunc(safe.assumptions.perPrinterAnnualLicenseCents / 100)),
  );
  params.set(
    TCO_SHARE_QUERY_KEYS.escalationPercent,
    String(safe.assumptions.annualEscalationPercent),
  );
  params.set(
    TCO_SHARE_QUERY_KEYS.windowsSqlPerSite36mEur,
    String(Math.trunc(safe.assumptions.windowsSqlInfraPerSite36mCents / 100)),
  );
  params.set(
    TCO_SHARE_QUERY_KEYS.annualItMaintenanceEur,
    String(Math.trunc(safe.assumptions.annualItMaintenancePerSiteCents / 100)),
  );
  params.set(
    TCO_SHARE_QUERY_KEYS.part11GovernanceAnnualEur,
    String(Math.trunc(safe.assumptions.part11GovernanceAnnualPerSiteCents / 100)),
  );
  if (safe.seasonalPrinters > 0) {
    params.set(TCO_SHARE_QUERY_KEYS.seasonalPrinters, String(safe.seasonalPrinters));
    params.set(TCO_SHARE_QUERY_KEYS.seasonalMonths, String(safe.seasonalMonths));
  } else {
    params.delete(TCO_SHARE_QUERY_KEYS.seasonalPrinters);
    params.delete(TCO_SHARE_QUERY_KEYS.seasonalMonths);
  }
}

/** Serializes bounded TCO simulator state into a canonical `?sites=...` query string. */
export function serializeTcoShareSearch(state: TcoShareState): string {
  const params = new URLSearchParams();
  writeTcoParams(params, state);
  return `?${params.toString()}`;
}

/** Updates the TCO query parameters inside an existing query string while preserving unrelated keys. */
export function mergeTcoShareSearch(existingSearch: string, state: TcoShareState): string {
  const normalized = existingSearch.startsWith("?") ? existingSearch.slice(1) : existingSearch;
  const params = new URLSearchParams(normalized);
  writeTcoParams(params, state);
  return `?${params.toString()}`;
}

/** Builds a clean absolute shareable `/tco` (or `/fr/tco`) URL containing only neutral TCO parameters. */
export function buildTcoShareUrl(origin: string, locale: Locale, state: TcoShareState): string {
  const normalizedOrigin = trimEndChars(origin, "/");
  const path = buildPortalPath("tco", locale, serializeTcoShareSearch(state));
  return `${normalizedOrigin}${path}`;
}

/** Returns true when any cost assumption differs from the Scenario A default baseline. */
export function hasCustomTcoAssumptions(assumptions: CompetitorAssumptions): boolean {
  return (
    assumptions.perPrinterAnnualLicenseCents !==
      DEFAULT_COMPETITOR_ASSUMPTIONS.perPrinterAnnualLicenseCents ||
    assumptions.annualEscalationPercent !==
      DEFAULT_COMPETITOR_ASSUMPTIONS.annualEscalationPercent ||
    assumptions.windowsSqlInfraPerSite36mCents !==
      DEFAULT_COMPETITOR_ASSUMPTIONS.windowsSqlInfraPerSite36mCents ||
    assumptions.annualItMaintenancePerSiteCents !==
      DEFAULT_COMPETITOR_ASSUMPTIONS.annualItMaintenancePerSiteCents ||
    assumptions.part11GovernanceAnnualPerSiteCents !==
      DEFAULT_COMPETITOR_ASSUMPTIONS.part11GovernanceAnnualPerSiteCents
  );
}
