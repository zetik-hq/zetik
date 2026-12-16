import type {
  LabelDocument,
  LabelLayer,
  RfidSpec,
  VariableSpec,
} from "@zetik/wasm-client";
import { snapUm } from "./geometry.js";

export const ZETIK_COMPONENT_MIME = "application/x-zetik-component";
export const ZETIK_FRAGMENT_MIME = "application/x-zetik-fragment";

export type DomainComponentId =
  | "gs1_datamatrix"
  | "pallet_gs1_128"
  | "itf14"
  | "qr_digital_link"
  | "inco_ingredients"
  | "rich_text"
  | "ghs_pictogram"
  | "shape_box"
  | "line"
  | "rfid_zone";

export type DomainComponentGroup = "barcodes" | "regulatory" | "layout";

export interface DomainComponentDefinition {
  id: DomainComponentId;
  group: DomainComponentGroup;
  labelKey:
    | "compGs1DataMatrix"
    | "compPalletGs1128"
    | "compItf14"
    | "compQrDigitalLink"
    | "compIncoIngredients"
    | "compRichText"
    | "compGhsPictogram"
    | "compShapeBox"
    | "compLine"
    | "compRfidZone";
  badge: string;
}

export const DOMAIN_COMPONENTS: readonly DomainComponentDefinition[] = [
  {
    id: "gs1_datamatrix",
    group: "barcodes",
    labelKey: "compGs1DataMatrix",
    badge: "2D GS1",
  },
  {
    id: "pallet_gs1_128",
    group: "barcodes",
    labelKey: "compPalletGs1128",
    badge: "1D GS1",
  },
  {
    id: "itf14",
    group: "barcodes",
    labelKey: "compItf14",
    badge: "ITF-14",
  },
  {
    id: "qr_digital_link",
    group: "barcodes",
    labelKey: "compQrDigitalLink",
    badge: "DL QR",
  },
  {
    id: "inco_ingredients",
    group: "regulatory",
    labelKey: "compIncoIngredients",
    badge: "INCO",
  },
  {
    id: "ghs_pictogram",
    group: "regulatory",
    labelKey: "compGhsPictogram",
    badge: "GHS",
  },
  {
    id: "rfid_zone",
    group: "regulatory",
    labelKey: "compRfidZone",
    badge: "EPC",
  },
  {
    id: "rich_text",
    group: "layout",
    labelKey: "compRichText",
    badge: "TEXT",
  },
  {
    id: "shape_box",
    group: "layout",
    labelKey: "compShapeBox",
    badge: "BOX",
  },
  {
    id: "line",
    group: "layout",
    labelKey: "compLine",
    badge: "LINE",
  },
];

export interface InsertionPositionUm {
  x_um: number;
  y_um: number;
}

export interface DomainComponentInsertionResult {
  layer: LabelLayer;
  nextDocument: LabelDocument;
  nextSampleData: Record<string, unknown>;
}

function nextComponentLayerId(prefix: string, existingIds: ReadonlySet<string>): string {
  let index = 1;
  while (existingIds.has(`${prefix}_${index}`)) {
    index += 1;
  }
  return `${prefix}_${index}`;
}

function clampPositionToCanvas(
  rawXUm: number,
  rawYUm: number,
  widthUm: number,
  heightUm: number,
  canvasWidthUm: number,
  canvasHeightUm: number,
): { x_um: number; y_um: number } {
  const maxX = Math.max(0, canvasWidthUm - widthUm);
  const maxY = Math.max(0, canvasHeightUm - heightUm);
  const snappedX = snapUm(rawXUm, 1_000);
  const snappedY = snapUm(rawYUm, 1_000);
  return {
    x_um: Math.max(0, Math.min(maxX, snappedX)),
    y_um: Math.max(0, Math.min(maxY, snappedY)),
  };
}

function defaultPositionForLayer(
  doc: LabelDocument,
  widthUm: number,
  heightUm: number,
): { x_um: number; y_um: number } {
  const offset = (doc.layers.length % 5) * 2_000;
  return clampPositionToCanvas(
    4_000 + offset,
    4_000 + offset,
    widthUm,
    heightUm,
    doc.canvas.width_um,
    doc.canvas.height_um,
  );
}

function ensureVariables(
  doc: LabelDocument,
  sampleData: Record<string, unknown>,
  required: readonly { name: string; spec: VariableSpec; sample: unknown }[],
): { variables: Record<string, VariableSpec>; sampleData: Record<string, unknown> } {
  const nextVariables: Record<string, VariableSpec> = { ...(doc.variables ?? {}) };
  const nextSampleData: Record<string, unknown> = structuredClone(sampleData);

  for (const item of required) {
    if (!(item.name in nextVariables)) {
      nextVariables[item.name] = item.spec;
    }
    if (!(item.name in nextSampleData)) {
      nextSampleData[item.name] = item.sample;
    }
  }

  return { variables: nextVariables, sampleData: nextSampleData };
}

/**
 * Builds a valid Zetik IR v1.0 layer (and any required variables/RFID metadata)
 * positioned in integer micrometers (`i64`) for the requested domain component.
 */
export function buildDomainComponentInsertion(
  componentId: DomainComponentId,
  document: LabelDocument,
  sampleData: Record<string, unknown>,
  positionUm?: InsertionPositionUm,
): DomainComponentInsertionResult {
  const existingIds = new Set(document.layers.map((l) => l.layer_id));
  const canvasW = document.canvas.width_um;
  const canvasH = document.canvas.height_um;

  const place = (w: number, h: number) => {
    const clampedW = Math.min(Math.round(w), Math.max(2_000, canvasW - 2_000));
    const clampedH = Math.min(Math.round(h), Math.max(2_000, canvasH - 2_000));
    const coords = positionUm
      ? clampPositionToCanvas(
          positionUm.x_um,
          positionUm.y_um,
          clampedW,
          clampedH,
          canvasW,
          canvasH,
        )
      : defaultPositionForLayer(document, clampedW, clampedH);
    return { ...coords, width_um: clampedW, height_um: clampedH };
  };

  let layer: LabelLayer;
  let requiredVars: { name: string; spec: VariableSpec; sample: unknown }[] = [];
  let nextRfid: RfidSpec | undefined = document.rfid;

  switch (componentId) {
    case "gs1_datamatrix": {
      const box = place(22_000, 22_000);
      requiredVars = [
        { name: "gtin", spec: { type: "gs1_gtin14" }, sample: "03456789012340" },
        { name: "lot", spec: { type: "string", max_length: 20 }, sample: "LOT2026A" },
      ];
      layer = {
        type: "barcode_2d",
        layer_id: nextComponentLayerId("gs1_dm", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        symbology: "gs1_datamatrix",
        target_module_um: 340,
        quiet_zone_modules: 2,
        gs1_elements: [
          { ai: "01", expr: "gtin" },
          { ai: "10", expr: "lot" },
        ],
        rotation: 0,
      };
      break;
    }

    case "pallet_gs1_128": {
      const box = place(86_000, 26_000);
      requiredVars = [
        { name: "gtin", spec: { type: "gs1_gtin14" }, sample: "03456789012340" },
        { name: "lot", spec: { type: "string", max_length: 20 }, sample: "LOT2026A" },
      ];
      layer = {
        type: "barcode_1d",
        layer_id: nextComponentLayerId("gs1_128", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        symbology: "gs1_128",
        target_module_um: 340,
        quiet_zone_modules: 10,
        show_human_readable: true,
        gs1_elements: [
          { ai: "01", expr: "gtin" },
          { ai: "10", expr: "lot" },
        ],
        rotation: 0,
      };
      break;
    }

    case "itf14": {
      const box = place(86_000, 28_000);
      requiredVars = [{ name: "gtin", spec: { type: "gs1_gtin14" }, sample: "13760123450208" }];
      layer = {
        type: "barcode_1d",
        layer_id: nextComponentLayerId("itf14", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        symbology: "itf14",
        target_module_um: 510,
        quiet_zone_modules: 10,
        show_human_readable: true,
        data_expr: "gtin",
        rotation: 0,
      };
      break;
    }

    case "qr_digital_link": {
      const box = place(26_000, 26_000);
      requiredVars = [{ name: "gtin", spec: { type: "gs1_gtin14" }, sample: "03456789012340" }];
      layer = {
        type: "barcode_2d",
        layer_id: nextComponentLayerId("qr_dl", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        symbology: "gs1_digital_link_qr",
        target_module_um: 425,
        quiet_zone_modules: 4,
        digital_link_domain: "https://id.zetik.io",
        gs1_elements: [{ ai: "01", expr: "gtin" }],
        rotation: 0,
      };
      break;
    }

    case "inco_ingredients": {
      const box = place(84_000, 18_000);
      requiredVars = [
        {
          name: "ingredients",
          spec: { type: "string", max_length: 400 },
          sample: "Farine de ble, lait entier, oeufs frais, sel.",
        },
      ];
      layer = {
        type: "rich_text",
        layer_id: nextComponentLayerId("inco_block", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        font_family: "Inter",
        font_size_um: 2_000,
        auto_shrink_min_um: 1_200,
        text_expr: "ingredients",
        align: "left",
        inco_formatter: { language: "fr", emphasis: "bold" },
        rotation: 0,
      };
      break;
    }

    case "rich_text": {
      const box = place(60_000, 10_000);
      layer = {
        type: "rich_text",
        layer_id: nextComponentLayerId("text", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        font_family: "Inter",
        font_size_um: 2_800,
        text_expr: "\"LABEL TEXT\"",
        align: "left",
        rotation: 0,
      };
      break;
    }

    case "ghs_pictogram": {
      const box = place(20_000, 20_000);
      layer = {
        type: "monochrome_graphic",
        layer_id: nextComponentLayerId("ghs_picto", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        asset_ref: "builtin://zetik-b3-stencil",
        dither_mode: "threshold",
        rotation: 0,
      };
      break;
    }

    case "shape_box": {
      const box = place(40_000, 20_000);
      layer = {
        type: "shape_box",
        layer_id: nextComponentLayerId("box", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        stroke_um: 400,
        corner_radius_um: 0,
        filled: false,
      };
      break;
    }

    case "line": {
      const box = place(60_000, 2_000);
      layer = {
        type: "line",
        layer_id: nextComponentLayerId("line", existingIds),
        x1_um: box.x_um,
        y1_um: box.y_um,
        x2_um: box.x_um + box.width_um,
        y2_um: box.y_um,
        stroke_um: 400,
      };
      break;
    }

    case "rfid_zone": {
      const box = place(32_000, 14_000);
      // SGTIN-96 reads the GTIN from the document's single gs1_gtin14 variable: reuse it when
      // present and derive a 7-digit company prefix from its sample value.
      const existingGtin = Object.entries(document.variables ?? {}).find(
        ([, spec]) => spec.type === "gs1_gtin14",
      )?.[0];
      const gtinName = existingGtin ?? "gtin";
      const gtinSample = existingGtin === undefined ? undefined : sampleData[existingGtin];
      const companyPrefix =
        typeof gtinSample === "string" && /^\d{14}$/.test(gtinSample)
          ? gtinSample.slice(1, 8)
          : "3760123";
      requiredVars = [
        { name: gtinName, spec: { type: "gs1_gtin14" }, sample: "13760123450208" },
        { name: "rfid_serial", spec: { type: "string", max_length: 12 }, sample: "1001" },
      ];
      nextRfid = document.rfid ?? {
        scheme: "sgtin_96",
        gs1_company_prefix: companyPrefix,
        serial_expr: "rfid_serial",
        verify_after_write: true,
        void_pattern_on_fail: true,
      };
      layer = {
        type: "shape_box",
        layer_id: nextComponentLayerId("rfid_zone", existingIds),
        x_um: box.x_um,
        y_um: box.y_um,
        width_um: box.width_um,
        height_um: box.height_um,
        stroke_um: 300,
        corner_radius_um: 2_000,
        filled: false,
      };
      break;
    }
  }

  const ensured = ensureVariables(document, sampleData, requiredVars);
  const nextDocument: LabelDocument = {
    ...structuredClone(document),
    variables: ensured.variables,
    layers: [...structuredClone(document.layers), layer],
  };
  if (nextRfid) {
    nextDocument.rfid = structuredClone(nextRfid);
  }

  return {
    layer,
    nextDocument,
    nextSampleData: ensured.sampleData,
  };
}
