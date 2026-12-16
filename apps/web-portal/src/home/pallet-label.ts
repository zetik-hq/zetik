import {
  isWasmCancelledError,
  type LabelAuditReport,
  type LabelDocument,
  type PreviewFrameResult,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";

export interface StudioLivePalletInput {
  gtin: string;
  lot: string;
  bestBefore: string;
}

export const DEFAULT_PALLET_DATA: StudioLivePalletInput = {
  gtin: "03456789012340",
  lot: "LOT2026A",
  bestBefore: "271231",
};

/**
 * Verified Grade A Zetik IR pallet label (148x90 mm, GS1 logistic width) combining a
 * GS1-128 linear barcode and a GS1 Sunrise 2027 DataMatrix 2D symbol bound to live
 * GTIN (01), Lot (10), and Best-Before (15) variables.
 */
export const PALLET_LABEL_DOCUMENT: LabelDocument = {
  ir_version: "1.0",
  id: "0195f2c0-7a1b-7000-8000-000000000043",
  canvas: {
    width_um: 148_000,
    height_um: 90_000,
    corner_radius_um: 2_000,
    gap_um: 3_000,
    media_type: "direct_thermal",
    orientation: 0,
  },
  variables: {
    header_title: { type: "string", max_length: 80 },
    pallet_summary: { type: "string", max_length: 160 },
    gtin: { type: "gs1_gtin14" },
    lot: { type: "string", max_length: 20 },
    best_before: { type: "string", max_length: 6 },
  },
  computed: {},
  fragments: [],
  translations: {},
  layers: [
    {
      type: "shape_box",
      layer_id: "pallet_border",
      x_um: 2_000,
      y_um: 2_000,
      width_um: 144_000,
      height_um: 86_000,
      stroke_um: 400,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "pallet_header",
      x_um: 6_000,
      y_um: 6_000,
      width_um: 100_000,
      height_um: 10_000,
      font_family: "Inter",
      font_size_um: 3_000,
      auto_shrink_min_um: 1_800,
      text_expr: "header_title",
      align: "left",
      rotation: 0,
    },
    {
      type: "rich_text",
      layer_id: "pallet_meta",
      x_um: 6_000,
      y_um: 19_000,
      width_um: 100_000,
      height_um: 22_000,
      font_family: "Inter",
      font_size_um: 2_400,
      auto_shrink_min_um: 1_600,
      text_expr: "pallet_summary",
      align: "left",
      rotation: 0,
    },
    {
      type: "barcode_2d",
      layer_id: "sunrise_datamatrix",
      x_um: 112_000,
      y_um: 6_000,
      width_um: 30_000,
      height_um: 30_000,
      symbology: "gs1_datamatrix",
      target_module_um: 375,
      quiet_zone_modules: 2,
      gs1_elements: [
        { ai: "01", expr: "gtin" },
        { ai: "10", expr: "lot" },
        { ai: "15", expr: "best_before" },
      ],
      rotation: 0,
    },
    {
      type: "barcode_1d",
      layer_id: "gs1_128_pallet",
      x_um: 4_000,
      y_um: 48_000,
      width_um: 140_000,
      height_um: 34_000,
      symbology: "gs1_128",
      target_module_um: 375,
      quiet_zone_modules: 10,
      show_human_readable: true,
      gs1_elements: [
        { ai: "01", expr: "gtin" },
        { ai: "10", expr: "lot" },
        { ai: "15", expr: "best_before" },
      ],
      rotation: 0,
    },
  ],
};

/** Builds the concrete variable map bound to `PALLET_LABEL_DOCUMENT`. */
export function buildPalletVariableData(input: StudioLivePalletInput): Record<string, string> {
  const gtin = input.gtin.trim();
  const lot = input.lot.trim();
  const bestBefore = input.bestBefore.trim();

  return {
    header_title: "ZETIK PALLET // GS1-128 & SUNRISE 2027",
    pallet_summary: `GTIN (01): ${gtin}  |  LOT (10): ${lot}  |  BBD (15): ${bestBefore}`,
    gtin,
    lot,
    best_before: bestBefore,
  };
}

export interface StudioLivePreviewResult {
  dpi: SupportedDpi;
  audit: LabelAuditReport;
  preview: PreviewFrameResult | null;
  data: Record<string, string>;
}

/**
 * Audits and renders the Zetik Studio Live pallet label at the selected DPI
 * 100% locally via the injected `WasmClient`.
 */
export async function runStudioLivePreview(
  wasmClient: WasmClient,
  input: StudioLivePalletInput,
  dpi: SupportedDpi,
  referenceDate: string = new Date().toISOString().slice(0, 10),
): Promise<StudioLivePreviewResult> {
  const data = buildPalletVariableData(input);
  const docJson = JSON.stringify(PALLET_LABEL_DOCUMENT);
  const dataJson = JSON.stringify(data);

  const [audit, preview] = await Promise.all([
    wasmClient.auditLabel(docJson, dataJson, {
      dpi,
      regulatory_profile: "sunrise_2027",
      validation_profile: "standard",
      reference_date: referenceDate,
      holiday_country: "FR",
    }),
    wasmClient
      .renderPreview(docJson, dataJson, {
        dpi,
        reference_date: referenceDate,
        holiday_country: "FR",
      })
      .catch((err: unknown) => {
        if (isWasmCancelledError(err)) {
          throw err;
        }
        return null;
      }),
  ]);

  return {
    dpi,
    audit,
    preview,
    data,
  };
}
