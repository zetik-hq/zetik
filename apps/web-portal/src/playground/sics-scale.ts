import { normalizeHidScanPayload } from "@zetik/ui";
import type { LabelDocument } from "@zetik/wasm-client";

export type SicsScalePhase = "IDLE" | "UNSTABLE" | "STABILIZING" | "STABLE" | "AUTO_PRINTED";

export interface SicsScaleTiming {
  /** Elapsed milliseconds in UNSTABLE before entering STABILIZING. */
  unstableMs: number;
  /** Elapsed milliseconds from weight change until weight becomes STABLE. */
  stabilizeMs: number;
  /** Elapsed milliseconds from weight change until AUTO_PRINTED fires (when enabled). */
  autoPrintMs: number;
}

export const DEFAULT_SICS_TIMING: Readonly<SicsScaleTiming> = {
  unstableMs: 300,
  stabilizeMs: 900,
  autoPrintMs: 1200,
};

export const SICS_MIN_WEIGHT_GRAMS = 50;
export const SICS_MAX_WEIGHT_GRAMS = 25_000;
export const DEFAULT_STATION_GTIN = "03456789012340";
export const DEFAULT_STATION_LOT = "LOT26441";
export const STATION_MISMATCH_SAMPLE_BARCODE = "(01)03456789012340(3103)009990(10)LOT99ERR";

export interface SicsPrintJobRecord {
  jobNumber: number;
  weightGrams: number;
  sicsFrame: string;
  expectedBarcode: string;
  printedAtMs: number;
}

export interface SicsScaleState {
  phase: SicsScalePhase;
  weightGrams: number;
  changedAtMs: number | null;
  stableSinceMs: number | null;
  autoPrintEnabled: boolean;
  printCount: number;
  lastPrintedJob: SicsPrintJobRecord | null;
  history: readonly SicsPrintJobRecord[];
}

export type MatchVerifyStatus = "MATCH" | "MISMATCH" | "NO_ACTIVE_JOB";

export interface MatchVerifyOutcome {
  status: MatchVerifyStatus;
  expected: string | null;
  scannedRaw: string;
  scannedNormalized: string;
  driftDetected: boolean;
  symbologyPrefix: string | null;
}

export interface StationParcelLabelPayload {
  document: LabelDocument;
  data: Record<string, string>;
}

const MAX_HISTORY_ENTRIES = 8;

/** Clamps a weight reading to whole integer grams within `[0, SICS_MAX_WEIGHT_GRAMS]`. */
export function clampScaleWeightGrams(grams: number): number {
  if (!Number.isFinite(grams) || grams <= 0) {
    return 0;
  }
  return Math.min(SICS_MAX_WEIGHT_GRAMS, Math.round(grams));
}

/** Formats integer grams as kilograms with 3 fixed decimal places (e.g. `1.450`). */
export function formatWeightKg(grams: number): string {
  const clamped = clampScaleWeightGrams(grams);
  const wholeKg = Math.floor(clamped / 1000);
  const remGrams = clamped % 1000;
  return `${wholeKg}.${String(remGrams).padStart(3, "0")}`;
}

/**
 * Formats a Mettler-Toledo MT-SICS `S` response frame:
 * `S S` for stable readings (`IDLE`, `STABLE`, `AUTO_PRINTED`) and
 * `S D` for dynamic/unstable readings (`UNSTABLE`, `STABILIZING`).
 */
export function formatSicsFrame(phase: SicsScalePhase, weightGrams: number): string {
  const statusFlag = phase === "UNSTABLE" || phase === "STABILIZING" ? "D" : "S";
  const kgText = formatWeightKg(weightGrams).padStart(8, " ");
  return `S ${statusFlag} ${kgText} kg`;
}

/** Formats integer grams into the 6-digit GS1 AI `(3103)` net weight value (kg with 3 decimals). */
export function formatGs1Weight3103(weightGrams: number): string {
  return String(clampScaleWeightGrams(weightGrams)).padStart(6, "0");
}

/** Builds the canonical expected GS1-128 HRI barcode for a weighed station parcel. */
export function buildExpectedParcelBarcode(
  weightGrams: number,
  gtin = DEFAULT_STATION_GTIN,
  lot = DEFAULT_STATION_LOT,
): string {
  return `(01)${gtin}(3103)${formatGs1Weight3103(weightGrams)}(10)${lot}`;
}

/** Creates the initial idle virtual SICS scale state. */
export function createInitialSicsScaleState(autoPrintEnabled = true): SicsScaleState {
  return {
    phase: "IDLE",
    weightGrams: 0,
    changedAtMs: null,
    stableSinceMs: null,
    autoPrintEnabled,
    printCount: 0,
    lastPrintedJob: null,
    history: [],
  };
}

/** Updates the Auto-Print on Stable Weight toggle without disturbing the current reading. */
export function setScaleAutoPrint(
  state: SicsScaleState,
  autoPrintEnabled: boolean,
): SicsScaleState {
  return {
    ...state,
    autoPrintEnabled,
  };
}

/**
 * Applies a new parcel weight reading at `nowMs`.
 * - Below `SICS_MIN_WEIGHT_GRAMS` (including 0 g): returns to `IDLE`.
 * - Any positive weight change cancels pending stabilization and restarts in `UNSTABLE`.
 */
export function setScaleWeight(
  state: SicsScaleState,
  nextWeightGrams: number,
  nowMs: number,
): SicsScaleState {
  const weightGrams = clampScaleWeightGrams(nextWeightGrams);
  if (weightGrams < SICS_MIN_WEIGHT_GRAMS) {
    return {
      ...state,
      phase: "IDLE",
      weightGrams: 0,
      changedAtMs: null,
      stableSinceMs: null,
    };
  }

  return {
    ...state,
    phase: "UNSTABLE",
    weightGrams,
    changedAtMs: nowMs,
    stableSinceMs: null,
  };
}

function recordPrintJob(state: SicsScaleState, printedAtMs: number): SicsScaleState {
  const nextJobNumber = state.printCount + 1;
  const job: SicsPrintJobRecord = {
    jobNumber: nextJobNumber,
    weightGrams: state.weightGrams,
    sicsFrame: formatSicsFrame("AUTO_PRINTED", state.weightGrams),
    expectedBarcode: buildExpectedParcelBarcode(state.weightGrams),
    printedAtMs,
  };
  const nextHistory = [job, ...state.history].slice(0, MAX_HISTORY_ENTRIES);
  return {
    ...state,
    phase: "AUTO_PRINTED",
    stableSinceMs: state.stableSinceMs ?? printedAtMs,
    printCount: nextJobNumber,
    lastPrintedJob: job,
    history: nextHistory,
  };
}

/**
 * Advances the deterministic SICS virtual scale state machine to `nowMs`.
 * Pure function suitable for both injectable-clock unit tests and browser interval ticks.
 */
export function tickSicsScale(
  state: SicsScaleState,
  nowMs: number,
  timing: SicsScaleTiming = DEFAULT_SICS_TIMING,
): SicsScaleState {
  if (state.phase === "IDLE" || state.phase === "AUTO_PRINTED" || state.changedAtMs === null) {
    return state;
  }

  const elapsed = Math.max(0, nowMs - state.changedAtMs);

  if (elapsed >= timing.autoPrintMs && state.autoPrintEnabled) {
    const stableAt = state.stableSinceMs ?? state.changedAtMs + timing.stabilizeMs;
    return recordPrintJob({ ...state, stableSinceMs: stableAt }, nowMs);
  }

  if (elapsed >= timing.stabilizeMs) {
    if (state.phase === "STABLE") {
      return state;
    }
    return {
      ...state,
      phase: "STABLE",
      stableSinceMs: state.changedAtMs + timing.stabilizeMs,
    };
  }

  if (elapsed >= timing.unstableMs) {
    if (state.phase === "STABILIZING") {
      return state;
    }
    return {
      ...state,
      phase: "STABILIZING",
      stableSinceMs: null,
    };
  }

  return state;
}

/** Manually triggers a thermal print when the scale is `STABLE` (e.g., when Auto-Print is off). */
export function triggerManualPrint(state: SicsScaleState, nowMs: number): SicsScaleState {
  if (state.phase !== "STABLE" || state.weightGrams < SICS_MIN_WEIGHT_GRAMS) {
    return state;
  }
  return recordPrintJob(state, nowMs);
}

/**
 * Evaluates a simulated or real USB HID keyboard-wedge barcode scan against the active
 * printed parcel barcode using `@zetik/ui`'s `normalizeHidScanPayload`.
 */
export function evaluateMatchAndVerify(
  expectedBarcode: string | null,
  rawScanInput: string,
): MatchVerifyOutcome {
  const normalized = normalizeHidScanPayload(rawScanInput, {
    normalizeGs1Separators: true,
    trim: true,
  });

  if (!expectedBarcode) {
    return {
      status: "NO_ACTIVE_JOB",
      expected: null,
      scannedRaw: normalized.raw,
      scannedNormalized: normalized.normalized,
      driftDetected: normalized.driftDetected,
      symbologyPrefix: normalized.symbologyPrefix,
    };
  }

  const isMatch = normalized.normalized === expectedBarcode;
  return {
    status: isMatch ? "MATCH" : "MISMATCH",
    expected: expectedBarcode,
    scannedRaw: normalized.raw,
    scannedNormalized: normalized.normalized,
    driftDetected: normalized.driftDetected,
    symbologyPrefix: normalized.symbologyPrefix,
  };
}

/**
 * Builds a verified 100x60 mm Zetik IR parcel shipping label for `zetik-wasm` thermal rendering.
 */
export function buildStationParcelDocument(job: SicsPrintJobRecord): StationParcelLabelPayload {
  const weightKg = formatWeightKg(job.weightGrams);
  const weight3103 = formatGs1Weight3103(job.weightGrams);

  const document: LabelDocument = {
    ir_version: "1.0",
    id: "0195f2c0-7a1b-7000-8000-000000000303",
    canvas: {
      width_um: 100_000,
      height_um: 60_000,
      corner_radius_um: 1_500,
      gap_um: 3_000,
      media_type: "direct_thermal",
      orientation: 0,
    },
    variables: {
      station_header: { type: "string", max_length: 80 },
      weight_banner: { type: "string", max_length: 60 },
      sics_meta: { type: "string", max_length: 120 },
      gtin: { type: "gs1_gtin14" },
      weight_3103: { type: "string", max_length: 6 },
      lot: { type: "string", max_length: 20 },
    },
    computed: {},
    fragments: [],
    translations: {},
    layers: [
      {
        type: "shape_box",
        layer_id: "parcel_border",
        x_um: 2_000,
        y_um: 2_000,
        width_um: 96_000,
        height_um: 56_000,
        stroke_um: 350,
        corner_radius_um: 0,
        filled: false,
      },
      {
        type: "rich_text",
        layer_id: "station_header",
        x_um: 5_000,
        y_um: 4_500,
        width_um: 90_000,
        height_um: 7_000,
        font_family: "Inter",
        font_size_um: 2_400,
        auto_shrink_min_um: 1_600,
        text_expr: "station_header",
        align: "left",
        rotation: 0,
      },
      {
        type: "rich_text",
        layer_id: "weight_readout",
        x_um: 5_000,
        y_um: 12_500,
        width_um: 90_000,
        height_um: 9_000,
        font_family: "Inter",
        font_size_um: 3_600,
        auto_shrink_min_um: 2_200,
        text_expr: "weight_banner",
        align: "left",
        rotation: 0,
      },
      {
        type: "rich_text",
        layer_id: "sics_frame_meta",
        x_um: 5_000,
        y_um: 22_000,
        width_um: 90_000,
        height_um: 6_000,
        font_family: "Inter",
        font_size_um: 1_800,
        auto_shrink_min_um: 1_400,
        text_expr: "sics_meta",
        align: "left",
        rotation: 0,
      },
      {
        type: "barcode_1d",
        layer_id: "gs1_128_parcel",
        x_um: 4_000,
        y_um: 30_000,
        width_um: 92_000,
        height_um: 25_000,
        symbology: "gs1_128",
        target_module_um: 250,
        quiet_zone_modules: 10,
        show_human_readable: true,
        gs1_elements: [
          { ai: "01", expr: "gtin" },
          { ai: "3103", expr: "weight_3103" },
          { ai: "10", expr: "lot" },
        ],
        rotation: 0,
      },
    ],
  };

  return {
    document,
    data: {
      station_header: `ZETIK STATION // JOB #${String(job.jobNumber).padStart(4, "0")}`,
      weight_banner: `NET WEIGHT: ${weightKg} kg`,
      sics_meta: `MT-SICS: ${job.sicsFrame}  |  LOT: ${DEFAULT_STATION_LOT}`,
      gtin: DEFAULT_STATION_GTIN,
      weight_3103: weight3103,
      lot: DEFAULT_STATION_LOT,
    },
  };
}
