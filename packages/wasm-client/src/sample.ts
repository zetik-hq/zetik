import type { LabelDocument } from "./types.js";

/**
 * Verified Grade A Zetik IR sample label (100x60 mm) achieving IsoOpticalGrade::A
 * across 203, 300, and 600 dpi without module promotion.
 */
export const SAMPLE_LABEL_DOCUMENT: LabelDocument = {
  ir_version: "1.0",
  id: "0195f2c0-7a1b-7000-8000-000000000031",
  canvas: {
    width_um: 100_000,
    height_um: 60_000,
    corner_radius_um: 2_000,
    gap_um: 3_000,
    media_type: "direct_thermal",
    orientation: 0,
  },
  variables: {
    gtin: { type: "gs1_gtin14" },
    lot: { type: "string", max_length: 20 },
    ingredients: { type: "string", max_length: 400 },
  },
  computed: {},
  fragments: [],
  translations: {},
  layers: [
    {
      type: "shape_box",
      layer_id: "border",
      x_um: 2_000,
      y_um: 2_000,
      width_um: 96_000,
      height_um: 56_000,
      stroke_um: 400,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "inco_text",
      x_um: 5_000,
      y_um: 5_000,
      width_um: 90_000,
      height_um: 18_000,
      font_family: "Inter",
      font_size_um: 2_400,
      auto_shrink_min_um: 1_200,
      text_expr: "ingredients",
      align: "left",
      inco_formatter: { language: "fr", emphasis: "bold" },
      rotation: 0,
    },
    {
      type: "barcode_1d",
      layer_id: "gs1_bar",
      x_um: 5_000,
      y_um: 26_000,
      width_um: 90_000,
      height_um: 26_000,
      symbology: "gs1_128",
      target_module_um: 375,
      quiet_zone_modules: 10,
      show_human_readable: true,
      gs1_elements: [
        { ai: "01", expr: "gtin" },
        { ai: "10", expr: "lot" },
      ],
      rotation: 0,
    },
  ],
};

/** Default variable payload matching SAMPLE_LABEL_DOCUMENT. */
export const SAMPLE_LABEL_DATA: Record<string, string> = {
  gtin: "03456789012340",
  lot: "LOT2026A",
  ingredients: "Farine de ble, lait entier, oeufs frais.",
};
