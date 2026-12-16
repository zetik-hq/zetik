/**
 * Visual DLC / DDM Formula Wizard — generates deterministic `zetik-expr` DSL expressions
 * and computes a local live preview without mutating runtime clock state.
 */

export const HOLIDAY_COUNTRIES = [
  { code: "", label: "Sunday / Weekend only" },
  { code: "FR", label: "France (FR)" },
  { code: "DE", label: "Germany (DE)" },
  { code: "ES", label: "Spain (ES)" },
  { code: "IT", label: "Italy (IT)" },
  { code: "NL", label: "Netherlands (NL)" },
  { code: "BE", label: "Belgium (BE)" },
  { code: "CH", label: "Switzerland (CH)" },
  { code: "LU", label: "Luxembourg (LU)" },
] as const;

export type HolidayCountryCode = (typeof HOLIDAY_COUNTRIES)[number]["code"];

export type DlcDateUnit = "days" | "months" | "years";
export type DlcRollMode = "none" | "previous_business_day" | "next_business_day";
export type DlcBaseSource = "today" | "variable" | "date_literal";

export interface DlcDateWizardConfig {
  mode: "dlc_date";
  baseSource: DlcBaseSource;
  baseVariable: string;
  baseDateLiteral: string;
  offsetAmount: number;
  offsetUnit: DlcDateUnit;
  endOfMonth: boolean;
  rollMode: DlcRollMode;
  holidayCountry: HolidayCountryCode;
  prefix: string;
}

export interface NetWeightWizardConfig {
  mode: "net_weight";
  netWeightVar: string;
  includeDrainedWeight: boolean;
  drainedWeightVar: string;
  unit: "g" | "kg";
  decimals: number;
  netLabel: string;
  drainedLabel: string;
}

export interface PricePerKgWizardConfig {
  mode: "price_per_kg";
  priceVar: string;
  weightVar: string;
  weightUnit: "g" | "kg";
  currency: string;
  decimals: number;
}

export interface ConditionalConcatWizardConfig {
  mode: "conditional_concat";
  conditionVar: string;
  prefix: string;
  suffix: string;
  fallback: string;
}

export type DlcWizardConfig =
  | DlcDateWizardConfig
  | NetWeightWizardConfig
  | PricePerKgWizardConfig
  | ConditionalConcatWizardConfig;

export type DlcWizardMode = DlcWizardConfig["mode"];

export interface WizardPreviewResult {
  expression: string;
  preview: string;
}

const DEFAULT_REFERENCE_DATE = "2026-12-07";

function sanitizeIdentifier(raw: string, fallback: string): string {
  const trimmed = raw.trim();
  if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(trimmed)) {
    return trimmed;
  }
  const cleaned = trimmed.replace(/[^A-Za-z0-9_]/g, "_");
  if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(cleaned)) {
    return cleaned;
  }
  return fallback;
}

function quoteString(value: string): string {
  return JSON.stringify(value);
}

function clampDecimals(value: number): number {
  return Math.min(4, Math.max(0, Math.round(value)));
}

/** Builds a valid, deterministic `zetik-expr` DSL expression from the wizard configuration. */
export function buildDlcFormula(config: DlcWizardConfig): string {
  switch (config.mode) {
    case "dlc_date": {
      let expr: string;
      if (config.baseSource === "today") {
        expr = "today()";
      } else if (config.baseSource === "date_literal") {
        const literal = /^\d{4}-\d{2}-\d{2}$/.test(config.baseDateLiteral.trim())
          ? config.baseDateLiteral.trim()
          : DEFAULT_REFERENCE_DATE;
        expr = `date(${quoteString(literal)})`;
      } else {
        const variable = sanitizeIdentifier(config.baseVariable, "production_date");
        expr = `date(${variable})`;
      }

      const offset = Math.round(config.offsetAmount);
      if (offset !== 0) {
        expr = `date_add(${expr}, ${offset}, ${quoteString(config.offsetUnit)})`;
      }

      if (config.endOfMonth) {
        expr = `end_of_month(${expr})`;
      }

      if (config.rollMode !== "none") {
        const direction = config.rollMode === "previous_business_day" ? "previous" : "next";
        expr = `roll_business_day(${expr}, ${quoteString(config.holidayCountry)}, ${quoteString(direction)})`;
      }

      if (config.prefix.length > 0) {
        return `concat(${quoteString(config.prefix)}, ${expr})`;
      }
      return expr;
    }

    case "net_weight": {
      const netVar = sanitizeIdentifier(config.netWeightVar, "net_weight_g");
      const decimals = clampDecimals(config.decimals);
      const unitSuffix = ` ${config.unit}`;
      const netPart = `round(${netVar}, ${decimals}, "half_up")`;

      if (config.includeDrainedWeight) {
        const drainedVar = sanitizeIdentifier(config.drainedWeightVar, "drained_weight_g");
        const drainedPart = `round(${drainedVar}, ${decimals}, "half_up")`;
        return `concat(${quoteString(config.netLabel)}, ${netPart}, ${quoteString(`${unitSuffix} / `)}, ${quoteString(config.drainedLabel)}, ${drainedPart}, ${quoteString(unitSuffix)})`;
      }

      return `concat(${quoteString(config.netLabel)}, ${netPart}, ${quoteString(unitSuffix)})`;
    }

    case "price_per_kg": {
      const priceVar = sanitizeIdentifier(config.priceVar, "price_eur");
      const weightVar = sanitizeIdentifier(config.weightVar, "net_weight_g");
      const decimals = clampDecimals(config.decimals);
      const numerator = config.weightUnit === "g" ? `${priceVar} * 1000` : priceVar;
      const currency = config.currency.trim() || "EUR";
      return `concat(div(${numerator}, ${weightVar}, ${decimals}, "half_up"), ${quoteString(` ${currency}/kg`)})`;
    }

    case "conditional_concat": {
      const condVar = sanitizeIdentifier(config.conditionVar, "origin");
      const concatArgs: string[] = [];
      if (config.prefix.length > 0) {
        concatArgs.push(quoteString(config.prefix));
      }
      concatArgs.push(condVar);
      if (config.suffix.length > 0) {
        concatArgs.push(quoteString(config.suffix));
      }
      const thenBranch =
        concatArgs.length === 1 ? condVar : `concat(${concatArgs.join(", ")})`;
      return `if ${condVar} != "" then ${thenBranch} else ${quoteString(config.fallback)}`;
    }
  }
}

interface CivilDate {
  year: number;
  month: number;
  day: number;
}

function parseIsoDate(iso: string): CivilDate | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso.trim());
  if (!match) {
    return null;
  }
  const year = Number.parseInt(match[1] ?? "", 10);
  const month = Number.parseInt(match[2] ?? "", 10);
  const day = Number.parseInt(match[3] ?? "", 10);
  const dt = new Date(Date.UTC(year, month - 1, day));
  if (
    dt.getUTCFullYear() !== year ||
    dt.getUTCMonth() + 1 !== month ||
    dt.getUTCDate() !== day
  ) {
    return null;
  }
  return { year, month, day };
}

function formatIsoDate(date: CivilDate): string {
  const y = String(date.year).padStart(4, "0");
  const m = String(date.month).padStart(2, "0");
  const d = String(date.day).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

function daysInMonth(year: number, month: number): number {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

function addDate(date: CivilDate, amount: number, unit: DlcDateUnit): CivilDate {
  if (unit === "days") {
    const dt = new Date(Date.UTC(date.year, date.month - 1, date.day + amount));
    return {
      year: dt.getUTCFullYear(),
      month: dt.getUTCMonth() + 1,
      day: dt.getUTCDate(),
    };
  }
  const totalMonths =
    date.year * 12 + (date.month - 1) + (unit === "years" ? amount * 12 : amount);
  const nextYear = Math.floor(totalMonths / 12);
  const nextMonth = ((totalMonths % 12) + 12) % 12 + 1;
  const maxDay = daysInMonth(nextYear, nextMonth);
  return {
    year: nextYear,
    month: nextMonth,
    day: Math.min(date.day, maxDay),
  };
}

function isFixedEuHoliday(date: CivilDate, country: HolidayCountryCode): boolean {
  if (country === "") {
    return false;
  }
  const mmdd = `${String(date.month).padStart(2, "0")}-${String(date.day).padStart(2, "0")}`;
  if (mmdd === "01-01" || mmdd === "05-01" || mmdd === "12-25") {
    return true;
  }
  if (country === "FR" && (mmdd === "07-14" || mmdd === "11-11")) {
    return true;
  }
  if (country === "DE" && mmdd === "10-03") {
    return true;
  }
  return false;
}

function rollBusinessDay(
  date: CivilDate,
  country: HolidayCountryCode,
  direction: "previous" | "next",
): CivilDate {
  const step = direction === "previous" ? -1 : 1;
  let current = date;
  for (let i = 0; i < 14; i++) {
    const weekday = new Date(Date.UTC(current.year, current.month - 1, current.day)).getUTCDay();
    const isWeekend = weekday === 0 || weekday === 6;
    if (!isWeekend && !isFixedEuHoliday(current, country)) {
      return current;
    }
    current = addDate(current, step, "days");
  }
  return current;
}

function toNumeric(value: unknown): number | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value;
  }
  if (typeof value === "string" && value.trim() !== "") {
    const parsed = Number(value.trim().replace(",", "."));
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

/**
 * Evaluates a deterministic live preview string for the current wizard configuration
 * against `sampleData` and a reference ISO date (`YYYY-MM-DD`).
 */
export function evaluateWizardPreview(
  config: DlcWizardConfig,
  sampleData: Record<string, unknown>,
  referenceDateIso = DEFAULT_REFERENCE_DATE,
): WizardPreviewResult {
  const expression = buildDlcFormula(config);

  switch (config.mode) {
    case "dlc_date": {
      let baseIso = referenceDateIso;
      if (config.baseSource === "date_literal") {
        baseIso = config.baseDateLiteral;
      } else if (config.baseSource === "variable") {
        const raw = sampleData[sanitizeIdentifier(config.baseVariable, "production_date")];
        if (typeof raw === "string" && raw.trim() !== "") {
          baseIso = raw.trim();
        }
      }

      let current = parseIsoDate(baseIso) ?? parseIsoDate(DEFAULT_REFERENCE_DATE);
      if (!current) {
        return { expression, preview: "Invalid date" };
      }

      const offset = Math.round(config.offsetAmount);
      if (offset !== 0) {
        current = addDate(current, offset, config.offsetUnit);
      }

      if (config.endOfMonth) {
        current = {
          year: current.year,
          month: current.month,
          day: daysInMonth(current.year, current.month),
        };
      }

      if (config.rollMode !== "none") {
        current = rollBusinessDay(
          current,
          config.holidayCountry,
          config.rollMode === "previous_business_day" ? "previous" : "next",
        );
      }

      return {
        expression,
        preview: `${config.prefix}${formatIsoDate(current)}`,
      };
    }

    case "net_weight": {
      const decimals = clampDecimals(config.decimals);
      const netVal = toNumeric(sampleData[sanitizeIdentifier(config.netWeightVar, "net_weight_g")]);
      const netStr = netVal !== null ? netVal.toFixed(decimals) : "—";
      if (config.includeDrainedWeight) {
        const drainedVal = toNumeric(
          sampleData[sanitizeIdentifier(config.drainedWeightVar, "drained_weight_g")],
        );
        const drainedStr = drainedVal !== null ? drainedVal.toFixed(decimals) : "—";
        return {
          expression,
          preview: `${config.netLabel}${netStr} ${config.unit} / ${config.drainedLabel}${drainedStr} ${config.unit}`,
        };
      }
      return {
        expression,
        preview: `${config.netLabel}${netStr} ${config.unit}`,
      };
    }

    case "price_per_kg": {
      const decimals = clampDecimals(config.decimals);
      const priceVal = toNumeric(sampleData[sanitizeIdentifier(config.priceVar, "price_eur")]);
      const weightVal = toNumeric(sampleData[sanitizeIdentifier(config.weightVar, "net_weight_g")]);
      const currency = config.currency.trim() || "EUR";
      if (priceVal === null || weightVal === null || weightVal <= 0) {
        return { expression, preview: `— ${currency}/kg` };
      }
      const perKg = config.weightUnit === "g" ? (priceVal * 1_000) / weightVal : priceVal / weightVal;
      return {
        expression,
        preview: `${perKg.toFixed(decimals)} ${currency}/kg`,
      };
    }

    case "conditional_concat": {
      const raw = sampleData[sanitizeIdentifier(config.conditionVar, "origin")];
      const str = raw === undefined || raw === null ? "" : String(raw);
      return {
        expression,
        preview: str !== "" ? `${config.prefix}${str}${config.suffix}` : config.fallback,
      };
    }
  }
}
