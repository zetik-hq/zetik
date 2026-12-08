import type { WearAlertLevel } from "./types.js";

export const WEAR_AMBER_THRESHOLD_PCT = 80;
export const WEAR_RED_THRESHOLD_PCT = 95;

export interface WearSummary {
  percent: number;
  clampedPercent: number;
  level: WearAlertLevel;
  colorHex: "#10B981" | "#F59E0B" | "#EF4444";
  label: "Nominal" | "Amber Preventive" | "Red Critical";
}

/**
 * Computes thermal printhead wear percentage and Antigravity 00.4 semantic color:
 * - Optical Green (#10B981): < 80%
 * - Industrial Amber (#F59E0B): >= 80% and < 95%
 * - Safety Red (#EF4444): >= 95%
 */
export function computeWearSummary(
  headOdometerMm: number,
  headLimitMm: number,
): WearSummary {
  if (headLimitMm <= 0) {
    return {
      percent: 0,
      clampedPercent: 0,
      level: "NORMAL",
      colorHex: "#10B981",
      label: "Nominal",
    };
  }

  const rawPct = (Math.max(0, headOdometerMm) / headLimitMm) * 100;
  const percent = Math.round(rawPct * 10) / 10;
  const clampedPercent = Math.min(100, Math.max(0, rawPct));

  if (rawPct >= WEAR_RED_THRESHOLD_PCT) {
    return {
      percent,
      clampedPercent,
      level: "RED",
      colorHex: "#EF4444",
      label: "Red Critical",
    };
  }
  if (rawPct >= WEAR_AMBER_THRESHOLD_PCT) {
    return {
      percent,
      clampedPercent,
      level: "AMBER",
      colorHex: "#F59E0B",
      label: "Amber Preventive",
    };
  }
  return {
    percent,
    clampedPercent,
    level: "NORMAL",
    colorHex: "#10B981",
    label: "Nominal",
  };
}

/** Formats printhead millimeter travel into human-readable km or m units. */
export function formatOdometerMm(mm: number): string {
  const safe = Math.max(0, mm);
  if (safe >= 1_000_000) {
    return `${(safe / 1_000_000).toFixed(2)} km`;
  }
  if (safe >= 1_000) {
    return `${(safe / 1_000).toFixed(1)} m`;
  }
  return `${safe} mm`;
}
