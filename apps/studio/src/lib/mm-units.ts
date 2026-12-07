/**
 * Pure integer decimal-string conversions between physical millimeters (UI)
 * and exact integer micrometers (Zetik IR `i64` unit) without IEEE-754 float drift.
 */

const DECIMAL_PATTERN = /^([+-])?(\d+)(?:\.(\d*))?$/;
const LEADING_DOT_PATTERN = /^([+-])?\.(\d+)$/;

/**
 * Parses a millimeter string (supporting `.` or `,` decimal separators) into an exact
 * integer number of micrometers (`1 mm = 1,000 µm`).
 *
 * Rounds half-away-from-zero if more than 3 fractional digits are supplied.
 * Returns `null` if the string is empty, malformed, or outside safe integer bounds.
 */
export function parseMmToUm(raw: string): number | null {
  const normalized = raw.trim().replace(",", ".");
  if (normalized === "") {
    return null;
  }

  let sign = 1;
  let intPartStr = "0";
  let fracPartStr = "";

  const fullMatch = DECIMAL_PATTERN.exec(normalized);
  if (fullMatch) {
    if (fullMatch[1] === "-") {
      sign = -1;
    }
    intPartStr = fullMatch[2] ?? "0";
    fracPartStr = fullMatch[3] ?? "";
  } else {
    const leadingMatch = LEADING_DOT_PATTERN.exec(normalized);
    if (!leadingMatch) {
      return null;
    }
    if (leadingMatch[1] === "-") {
      sign = -1;
    }
    fracPartStr = leadingMatch[2] ?? "";
  }

  const intPart = Number.parseInt(intPartStr, 10);
  if (!Number.isSafeInteger(intPart)) {
    return null;
  }

  const paddedFrac = `${fracPartStr}000`;
  const microPart = Number.parseInt(paddedFrac.slice(0, 3), 10);
  const nextDigit = fracPartStr.length > 3 ? Number.parseInt(fracPartStr.charAt(3), 10) : 0;
  const roundBump = nextDigit >= 5 ? 1 : 0;

  const magnitude = intPart * 1_000 + microPart + roundBump;
  if (!Number.isSafeInteger(magnitude)) {
    return null;
  }

  return magnitude === 0 ? 0 : sign * magnitude;
}

/**
 * Formats an integer micrometer value as a clean millimeter input string
 * with up to 3 decimal places and no redundant trailing zeros.
 */
export function formatUmToMmInput(um: number): string {
  const rounded = Math.round(um);
  if (rounded === 0) {
    return "0";
  }

  const sign = rounded < 0 ? "-" : "";
  const abs = Math.abs(rounded);
  const whole = Math.floor(abs / 1_000);
  const rem = abs % 1_000;

  if (rem === 0) {
    return `${sign}${whole}`;
  }

  const frac = String(rem).padStart(3, "0").replace(/0+$/, "");
  return `${sign}${whole}.${frac}`;
}

/**
 * Converts a finite numeric millimeter value into integer micrometers (`1 mm = 1,000 µm`),
 * delegating through `parseMmToUm` to avoid IEEE-754 decimal multiplication drift.
 * Non-finite inputs return `0`.
 */
export function mmNumberToUm(mm: number): number {
  if (!Number.isFinite(mm)) {
    return 0;
  }
  return parseMmToUm(mm.toFixed(6)) ?? 0;
}
