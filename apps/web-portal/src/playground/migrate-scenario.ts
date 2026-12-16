import {
  MAX_LEGACY_STREAM_BYTES,
  type LabelDocument,
  type LegacyLanguage,
  type MigrateStreamOptions,
  type MigrationReport,
  type PreviewFrameResult,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";

export type MigratePresetId =
  | "bartender-zpl-shipping"
  | "nicelabel-zpl-variables"
  | "tspl2-industrial";

export interface MigratePreset {
  id: MigratePresetId;
  fileName: string;
  vendor: string;
  language: LegacyLanguage;
  dpi: SupportedDpi;
  stream: string;
}

export const MIGRATE_PRESETS: readonly MigratePreset[] = [
  {
    id: "bartender-zpl-shipping",
    fileName: "bartender-shipping.zpl",
    vendor: "BarTender",
    language: "zpl",
    dpi: 203,
    stream: [
      "^XA",
      "^PW400",
      "^LL240",
      "^FO20,20^GB360,200,4^FS",
      "^FO40,50^A0N,30,30^FDLOT 2026-A^FS",
      "^BY2",
      "^FO40,100^BCN,70,N,N,N^FD12345678^FS",
      "^XZ",
    ].join("\n"),
  },
  {
    id: "nicelabel-zpl-variables",
    fileName: "nicelabel-diagnostics.prn",
    vendor: "NiceLabel",
    language: "zpl",
    dpi: 203,
    stream: [
      "^XA",
      "^PW120",
      "^LL80",
      "^FO10,10^A0N,20,20^FN1^FDLOT-001^FS",
      "^FO90,40^GB60,20,20^FS",
      "^XX1",
      "^XZ",
    ].join("\n"),
  },
  {
    id: "tspl2-industrial",
    fileName: "tsc-industrial.tspl",
    vendor: "TSC / NiceLabel",
    language: "tspl",
    dpi: 203,
    stream: [
      "SIZE 60 mm,40 mm",
      "CLS",
      "BAR 16,16,200,8",
      'TEXT 16,40,"3",0,1,1,"ZETIK TSPL"',
      'BARCODE 16,90,"128",60,1,0,2,2,"LOT42"',
      "PRINT 1",
    ].join("\r\n"),
  },
];

export type MigrateInputErrorCode = "empty" | "too_large" | "malformed";

export class MigrateInputError extends Error {
  readonly code: MigrateInputErrorCode;
  readonly byteLength?: number;

  constructor(code: MigrateInputErrorCode, message: string, byteLength?: number) {
    super(message);
    this.name = "MigrateInputError";
    this.code = code;
    if (byteLength !== undefined) {
      this.byteLength = byteLength;
    }
  }
}

export interface PixelOverlayStats {
  matchingInk: number;
  referenceOnlyInk: number;
  reconstructedOnlyInk: number;
}

export interface PixelOverlayOutput {
  frame: PreviewFrameResult;
  stats: PixelOverlayStats;
}

export type MigrateCompareView = "reference" | "reconstructed" | "overlay";

export interface MigrateLiveResult {
  report: MigrationReport;
  reconstructedDocument: LabelDocument;
  sampleData: Record<string, string>;
  referenceFrame: PreviewFrameResult;
  reconstructedFrame: PreviewFrameResult;
  overlayFrame: PreviewFrameResult;
  overlayStats: PixelOverlayStats;
}

const MATCHING_INK_RGBA: readonly [number, number, number, number] = [17, 24, 39, 255];
const REFERENCE_ONLY_RGBA: readonly [number, number, number, number] = [37, 99, 235, 255];
const RECONSTRUCTED_ONLY_RGBA: readonly [number, number, number, number] = [220, 38, 38, 255];
const PAPER_RGBA: readonly [number, number, number, number] = [255, 255, 255, 255];

function isInkedPixel(rgba: Uint8ClampedArray, offset: number): boolean {
  const r = rgba[offset] ?? 255;
  const g = rgba[offset + 1] ?? 255;
  const b = rgba[offset + 2] ?? 255;
  const a = rgba[offset + 3] ?? 255;
  return a > 0 && (r + g + b) / 3 < 128;
}

/**
 * Composites Reference vs Reconstructed 1-bit thermal RGBA frames into a
 * pixel-by-pixel optical diff overlay frame with exact ink-dot counts.
 */
export function buildPixelOverlayFrame(
  referenceRgba: Uint8ClampedArray,
  referenceWidthDots: number,
  referenceHeightDots: number,
  reconstructedRgba: Uint8ClampedArray,
  reconstructedWidthDots: number,
  reconstructedHeightDots: number,
): PixelOverlayOutput {
  const widthDots = Math.max(1, referenceWidthDots, reconstructedWidthDots);
  const heightDots = Math.max(1, referenceHeightDots, reconstructedHeightDots);
  const rgba = new Uint8ClampedArray(widthDots * heightDots * 4);

  let matchingInk = 0;
  let referenceOnlyInk = 0;
  let reconstructedOnlyInk = 0;

  for (let y = 0; y < heightDots; y += 1) {
    for (let x = 0; x < widthDots; x += 1) {
      const refInk =
        x < referenceWidthDots &&
        y < referenceHeightDots &&
        isInkedPixel(referenceRgba, (y * referenceWidthDots + x) * 4);
      const recInk =
        x < reconstructedWidthDots &&
        y < reconstructedHeightDots &&
        isInkedPixel(reconstructedRgba, (y * reconstructedWidthDots + x) * 4);

      const outIdx = (y * widthDots + x) * 4;
      let color = PAPER_RGBA;
      if (refInk && recInk) {
        color = MATCHING_INK_RGBA;
        matchingInk += 1;
      } else if (refInk) {
        color = REFERENCE_ONLY_RGBA;
        referenceOnlyInk += 1;
      } else if (recInk) {
        color = RECONSTRUCTED_ONLY_RGBA;
        reconstructedOnlyInk += 1;
      }

      rgba[outIdx] = color[0];
      rgba[outIdx + 1] = color[1];
      rgba[outIdx + 2] = color[2];
      rgba[outIdx + 3] = color[3];
    }
  }

  return {
    frame: {
      widthDots,
      heightDots,
      pageCount: 1,
      rgba,
      overlays: [],
    },
    stats: {
      matchingInk,
      referenceOnlyInk,
      reconstructedOnlyInk,
    },
  };
}

function buildSampleDataFromReport(report: MigrationReport): Record<string, string> {
  const sampleData: Record<string, string> = {};
  for (const variable of report.variables) {
    if (variable.sample !== null && variable.sample.length > 0) {
      sampleData[variable.name] = variable.sample;
    } else {
      sampleData[variable.name] = `SAMPLE_${variable.name.toUpperCase()}`;
    }
  }
  return sampleData;
}

/**
 * Runs real client-side `WasmClient.migrateLegacyStream` with bounded-size validation,
 * parses the reconstructed Zetik IR document, and prepares Reference / Reconstructed /
 * Pixel-Overlay frames.
 */
export async function runMigrateLive(
  wasmClient: WasmClient,
  input: string | Uint8Array,
  options: MigrateStreamOptions = {},
): Promise<MigrateLiveResult> {
  const streamBytes =
    typeof input === "string" ? new TextEncoder().encode(input) : input;

  if (streamBytes.byteLength === 0 || (typeof input === "string" && input.trim().length === 0)) {
    throw new MigrateInputError(
      "empty",
      "Please paste or drop a non-empty .zpl, .prn, or .tspl printer stream.",
      streamBytes.byteLength,
    );
  }

  if (streamBytes.byteLength > MAX_LEGACY_STREAM_BYTES) {
    throw new MigrateInputError(
      "too_large",
      `Stream exceeds the ${Math.round(MAX_LEGACY_STREAM_BYTES / 1024)} KiB browser safety limit (${streamBytes.byteLength} bytes).`,
      streamBytes.byteLength,
    );
  }

  let frameResult;
  try {
    frameResult = await wasmClient.migrateLegacyStream(streamBytes, options);
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    if (message.toLowerCase().includes("maximum allowed size")) {
      throw new MigrateInputError("too_large", message, streamBytes.byteLength);
    }
    throw new MigrateInputError("malformed", message, streamBytes.byteLength);
  }

  const reconstructedDocument = JSON.parse(
    frameResult.report.document_json,
  ) as LabelDocument;

  const referenceFrame: PreviewFrameResult = {
    widthDots: frameResult.referenceWidthDots,
    heightDots: frameResult.referenceHeightDots,
    pageCount: 1,
    rgba: frameResult.referenceRgba,
    overlays: [],
  };
  const reconstructedFrame: PreviewFrameResult = {
    widthDots: frameResult.reconstructedWidthDots,
    heightDots: frameResult.reconstructedHeightDots,
    pageCount: 1,
    rgba: frameResult.reconstructedRgba,
    overlays: [],
  };

  const overlay = buildPixelOverlayFrame(
    frameResult.referenceRgba,
    frameResult.referenceWidthDots,
    frameResult.referenceHeightDots,
    frameResult.reconstructedRgba,
    frameResult.reconstructedWidthDots,
    frameResult.reconstructedHeightDots,
  );

  return {
    report: frameResult.report,
    reconstructedDocument,
    sampleData: buildSampleDataFromReport(frameResult.report),
    referenceFrame,
    reconstructedFrame,
    overlayFrame: overlay.frame,
    overlayStats: overlay.stats,
  };
}
