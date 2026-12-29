import type {
  CompileOptions,
  CompileTarget,
  LabelDocument,
  SheetLayoutOptions,
  SupportedDpi,
  WasmClient,
} from "@zetik/wasm-client";
import { mmNumberToUm } from "./mm-units.js";
import { serializeCanonicalZetikJson } from "./zetik-file.js";

export interface PrinterTargetSpec {
  target: CompileTarget;
  label: string;
  extension: string;
  mimeType: string;
}

export const PRINTER_TARGET_SPECS: readonly PrinterTargetSpec[] = [
  {
    target: "zpl2",
    label: "Zebra ZPL II",
    extension: ".zpl",
    mimeType: "text/plain;charset=utf-8",
  },
  {
    target: "tspl2",
    label: "TSC TSPL2",
    extension: ".tspl",
    mimeType: "text/plain;charset=utf-8",
  },
  {
    target: "sbpl",
    label: "SATO SBPL",
    extension: ".sbpl",
    mimeType: "application/octet-stream",
  },
  {
    target: "dpl",
    label: "Datamax-O'Neil DPL",
    extension: ".dpl",
    mimeType: "application/octet-stream",
  },
  {
    target: "pdf_a2b",
    label: "PDF/A-2b",
    extension: ".pdf",
    mimeType: "application/pdf",
  },
] as const;

export const DEFAULT_A4_SHEET_LAYOUT: SheetLayoutOptions = {
  page_width_um: 210_000,
  page_height_um: 297_000,
  columns: 2,
  rows: 4,
  margin_left_um: 5_000,
  margin_top_um: 8_500,
  pitch_x_um: 100_000,
  pitch_y_um: 70_000,
};

export type PdfLayoutMode = "single" | "a4_multi_up";

export interface ExportFormValues {
  target: CompileTarget;
  dpi: SupportedDpi;
  copies: number;
  speed: number;
  darkness: number;
  offsetXMm: number;
  offsetYMm: number;
  forceFullRaster: boolean;
  pdfLayoutMode: PdfLayoutMode;
  sheetColumns: number;
  sheetRows: number;
  sheetMarginLeftMm: number;
  sheetMarginTopMm: number;
  sheetPitchXMm: number;
  sheetPitchYMm: number;
}

export type BinaryDownloader = (bytes: Uint8Array, filename: string, mimeType: string) => void;

export function createDefaultExportForm(dpi: SupportedDpi = 300): ExportFormValues {
  return {
    target: "zpl2",
    dpi,
    copies: 1,
    speed: 6,
    darkness: 0,
    offsetXMm: 0,
    offsetYMm: 0,
    forceFullRaster: false,
    pdfLayoutMode: "single",
    sheetColumns: DEFAULT_A4_SHEET_LAYOUT.columns,
    sheetRows: DEFAULT_A4_SHEET_LAYOUT.rows,
    sheetMarginLeftMm: DEFAULT_A4_SHEET_LAYOUT.margin_left_um / 1_000,
    sheetMarginTopMm: DEFAULT_A4_SHEET_LAYOUT.margin_top_um / 1_000,
    sheetPitchXMm: DEFAULT_A4_SHEET_LAYOUT.pitch_x_um / 1_000,
    sheetPitchYMm: DEFAULT_A4_SHEET_LAYOUT.pitch_y_um / 1_000,
  };
}

function clampInt(value: number, min: number, max: number): number {
  const safe = Number.isFinite(value) ? Math.round(value) : min;
  return Math.min(max, Math.max(min, safe));
}

/** Converts export dialog form state into strictly bounded WasmClient CompileOptions. */
export function buildCompileOptions(form: ExportFormValues): CompileOptions {
  const options: CompileOptions = {
    target: form.target,
    dpi: form.dpi,
    copies: Math.max(1, Number.isFinite(form.copies) ? Math.round(form.copies) : 1),
    speed: clampInt(form.speed, 1, 14),
    darkness: clampInt(form.darkness, -30, 30),
    offset_x_um: mmNumberToUm(form.offsetXMm),
    offset_y_um: mmNumberToUm(form.offsetYMm),
    force_full_raster: Boolean(form.forceFullRaster),
  };

  if (form.target === "pdf_a2b" && form.pdfLayoutMode === "a4_multi_up") {
    options.sheet_layout = {
      page_width_um: DEFAULT_A4_SHEET_LAYOUT.page_width_um,
      page_height_um: DEFAULT_A4_SHEET_LAYOUT.page_height_um,
      columns: Math.max(1, clampInt(form.sheetColumns, 1, 20)),
      rows: Math.max(1, clampInt(form.sheetRows, 1, 40)),
      margin_left_um: Math.max(0, mmNumberToUm(form.sheetMarginLeftMm)),
      margin_top_um: Math.max(0, mmNumberToUm(form.sheetMarginTopMm)),
      pitch_x_um: Math.max(1_000, mmNumberToUm(form.sheetPitchXMm)),
      pitch_y_um: Math.max(1_000, mmNumberToUm(form.sheetPitchYMm)),
    };
  }

  return options;
}

const DEFAULT_TARGET_SPEC: PrinterTargetSpec = {
  target: "zpl2",
  label: "Zebra ZPL II",
  extension: ".zpl",
  mimeType: "text/plain;charset=utf-8",
};

export function getTargetSpec(target: CompileTarget): PrinterTargetSpec {
  return PRINTER_TARGET_SPECS.find((entry) => entry.target === target) ?? DEFAULT_TARGET_SPEC;
}

/** Builds a safe download filename for a compiled printer or PDF/A-2b artifact. */
export function buildExportFilename(
  documentName: string,
  target: CompileTarget,
  pdfMultiUp = false,
): string {
  const spec = getTargetSpec(target);
  const slug = documentName
    .trim()
    .toLowerCase()
    .replace(/\.zetik\.json$/i, "")
    .replace(/[^a-z0-9]+/g, "-")
    // Dash runs are already collapsed, so there is at most one dash at each end.
    .replace(/^-|-$/g, "");
  const base = slug.length > 0 ? slug : "label";
  const suffix = target === "pdf_a2b" && pdfMultiUp ? "-a4-multiup" : "";
  return `${base}${suffix}${spec.extension}`;
}

/** Triggers a local browser file download from an in-memory byte array or UTF-8 string. */
export function triggerBrowserDownload(
  content: Uint8Array | string,
  filename: string,
  mimeType: string,
): void {
  const blobPart: BlobPart =
    typeof content === "string"
      ? content
      : new Uint8Array(content.buffer, content.byteOffset, content.byteLength).slice();
  const blob = new Blob([blobPart], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.style.display = "none";
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(url);
}

/** Compiles the active LabelDocument via WasmClient.compile() and downloads the binary locally. */
export async function compileAndDownload(
  client: WasmClient,
  document: LabelDocument,
  sampleData: Record<string, unknown>,
  documentName: string,
  form: ExportFormValues,
  downloader: BinaryDownloader = triggerBrowserDownload,
  referenceDate: string = new Date().toISOString().slice(0, 10),
): Promise<{ filename: string; byteLength: number; options: CompileOptions }> {
  const options = buildCompileOptions(form);
  const compileOptions: CompileOptions = {
    ...options,
    reference_date: referenceDate,
    holiday_country: "FR",
  };
  const docJson = serializeCanonicalZetikJson(document);
  const dataJson = JSON.stringify(sampleData);
  const bytes = await client.compile(docJson, dataJson, compileOptions);
  const spec = getTargetSpec(form.target);
  const filename = buildExportFilename(
    documentName,
    form.target,
    form.target === "pdf_a2b" && form.pdfLayoutMode === "a4_multi_up",
  );
  downloader(bytes, filename, spec.mimeType);
  return { filename, byteLength: bytes.byteLength, options };
}
