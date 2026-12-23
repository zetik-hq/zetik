import type {
  BarcodeSymbology,
  Gs1ElementReport,
  LabelDocument,
  LabelLayer,
} from "@zetik/wasm-client";
import type { DecodedSymbol, DecodedSymbology } from "@zetik/wasm-client/decode";
import {
  DEFAULT_HEIGHT_UM,
  DEFAULT_WIDTH_UM,
  quickParseDigitalLink,
  quickParseRawGs1,
  SYNTHETIC_DOC_ID,
  synthesizeStarterDocument,
  type ImageSymbolSummary,
  type ParsedCheckerInput,
} from "./input-parser.js";

/**
 * What a decoded symbol offers to the GS1 audit, best first.
 *
 * - `gs1`: the carrier itself is a GS1 symbol (GS1-128, GS1 DataMatrix, GS1 Digital Link URI).
 * - `retail`: an EAN, UPC, or 14-digit ITF symbol, which carries a GTIN.
 * - `gs1_content`: the content reads as GS1 data, but the decoder reported no GS1 marker.
 * - `other`: no GS1 data.
 */
const ROLES = ["gs1", "retail", "gs1_content", "other"] as const;
type SymbolRole = (typeof ROLES)[number];

/** GS1 Digital Link URI: an official primary key and its value open the path. */
const DIGITAL_LINK_PATTERN =
  /^https?:\/\/[^/]+\/(?:01\/\d{14}|00\/\d{18}|41[47]\/\d{13}|25[35]\/\d{13}|8003\/\d{14}|801[78]\/\d{18}|80(?:04|10)\/[^/]+)/i;

/** Raw element string that opens with an SSCC or a GTIN. */
const GS1_CONTENT_PATTERN = /^(?:00\d{18}|0[12]\d{14})/;

const SYMBOLOGY_LABELS: Record<DecodedSymbology, string> = {
  gs1_128: "GS1-128",
  code128: "Code 128",
  gs1_data_matrix: "GS1 DataMatrix",
  data_matrix: "Data Matrix",
  qr_code: "QR Code",
  ean13: "EAN-13",
  ean8: "EAN-8",
  // Both symbols have the same bars, so an image cannot tell them apart.
  upc_a: "UPC-A / EAN-13 (0…)",
  upc_e: "UPC-E",
  itf: "ITF (Interleaved 2 of 5)",
};

/** Expands the 8 digits of a UPC-E symbol to its UPC-A number (GS1 zero-suppression rules). */
function expandUpcE(payload: string): string | null {
  if (!/^[01]\d{7}$/.test(payload)) {
    return null;
  }
  const head = payload.slice(0, 3);
  const last = payload.charAt(6);
  const check = payload.charAt(7);
  if (last <= "2") {
    return `${head}${last}0000${payload.slice(3, 6)}${check}`;
  }
  if (last === "3") {
    return `${payload.slice(0, 4)}00000${payload.slice(4, 6)}${check}`;
  }
  if (last === "4") {
    return `${payload.slice(0, 5)}00000${payload.charAt(5)}${check}`;
  }
  return `${payload.slice(0, 6)}0000${last}${check}`;
}

function retailGtin14({ symbology, payload }: DecodedSymbol): string | null {
  switch (symbology) {
    case "ean13":
    case "ean8":
    case "upc_a":
      return payload.padStart(14, "0");
    case "upc_e":
      return expandUpcE(payload)?.padStart(14, "0") ?? null;
    case "itf":
      return /^\d{14}$/.test(payload) ? payload : null;
    default:
      return null;
  }
}

function isDigitalLink({ symbology, payload }: DecodedSymbol): boolean {
  return (
    (symbology === "qr_code" || symbology === "data_matrix") && DIGITAL_LINK_PATTERN.test(payload)
  );
}

function symbolRole(symbol: DecodedSymbol): SymbolRole {
  const { symbology, payload } = symbol;
  if (symbology === "gs1_128" || symbology === "gs1_data_matrix" || isDigitalLink(symbol)) {
    return "gs1";
  }
  if (retailGtin14(symbol) !== null) {
    return "retail";
  }
  return symbology !== "itf" && GS1_CONTENT_PATTERN.test(payload) ? "gs1_content" : "other";
}

/** Index of the symbol to audit first: best GS1 role, then reading order. */
export function primarySymbolIndex(symbols: readonly DecodedSymbol[]): number {
  const priorities = symbols.map((symbol) => ROLES.indexOf(symbolRole(symbol)));
  return Math.max(0, priorities.indexOf(Math.min(...priorities)));
}

/** Display name of a symbol, and the notes on what the image does not establish. */
export function describeSymbol(symbol: DecodedSymbol): ImageSymbolSummary {
  const label = SYMBOLOGY_LABELS[symbol.symbology];
  switch (symbolRole(symbol)) {
    case "retail":
      return {
        label,
        notes:
          symbol.symbology === "upc_a"
            ? ["noteUpcAOrEan13", "noteRetailGtin"]
            : ["noteRetailGtin"],
      };
    case "gs1_content":
      return {
        label,
        notes: [symbol.symbology === "qr_code" ? "noteQrFnc1Unknown" : "noteMissingFnc1"],
      };
    case "other":
      return { label, notes: ["noteNoGs1Data"] };
    default:
      return { label, notes: [] };
  }
}

/** Label that carries the exact content of a symbol without any GS1 structure. */
function synthesizeRawDocument({ symbology, payload }: DecodedSymbol): {
  document: LabelDocument;
  data: Record<string, unknown>;
} {
  const isQr = symbology === "qr_code";
  const barcode: LabelLayer =
    isQr || symbology === "data_matrix" || symbology === "gs1_data_matrix"
      ? {
          type: "barcode_2d",
          layer_id: "decoded_2d",
          x_um: 6_000,
          y_um: 18_000,
          width_um: 34_000,
          height_um: 34_000,
          symbology: isQr ? "qr_raw" : "datamatrix_raw",
          target_module_um: 375,
          quiet_zone_modules: isQr ? 4 : 2,
          data_expr: "decoded_content",
          rotation: 0,
        }
      : {
          type: "barcode_1d",
          layer_id: "decoded_1d",
          x_um: 5_000,
          y_um: 20_000,
          width_um: DEFAULT_WIDTH_UM - 10_000,
          height_um: DEFAULT_HEIGHT_UM - 26_000,
          symbology: "code128_raw",
          target_module_um: 255,
          quiet_zone_modules: 10,
          show_human_readable: true,
          data_expr: "decoded_content",
          rotation: 0,
        };
  return {
    document: {
      ir_version: "1.0",
      id: SYNTHETIC_DOC_ID,
      canvas: {
        width_um: DEFAULT_WIDTH_UM,
        height_um: DEFAULT_HEIGHT_UM,
        corner_radius_um: 2_000,
        gap_um: 3_000,
        media_type: "direct_thermal",
        orientation: 0,
      },
      variables: { decoded_content: { type: "string" } },
      computed: {},
      fragments: [],
      translations: {},
      layers: [barcode],
    },
    data: { decoded_content: payload },
  };
}

/** Turns a symbol read from an image into the input of the readiness audit. */
export function symbolToCheckerInput(
  symbol: DecodedSymbol,
  sourceName: string,
): ParsedCheckerInput {
  const digitalLink = isDigitalLink(symbol);
  const gtin = retailGtin14(symbol);
  const base = {
    kind: "image",
    sourceName,
    rawText: symbol.payload,
    imageSymbol: describeSymbol(symbol),
  } as const;
  const complete = { isPartialExtraction: false, extractionWarnings: [] };

  if (symbolRole(symbol) === "other") {
    return {
      ...base,
      gs1Payload: null,
      ...synthesizeRawDocument(symbol),
      extractedBarcodes: [],
      ...complete,
    };
  }

  const gs1Payload = gtin === null ? symbol.payload : `01${gtin}`;
  let carrier: BarcodeSymbology = "gs1_128";
  if (digitalLink) {
    carrier = "gs1_digital_link_qr";
  } else if (["gs1_data_matrix", "data_matrix", "qr_code"].includes(symbol.symbology)) {
    carrier = "gs1_datamatrix";
  }
  const elements: Gs1ElementReport[] = digitalLink
    ? quickParseDigitalLink(gs1Payload)
    : quickParseRawGs1(gs1Payload);

  return {
    ...base,
    gs1Payload,
    gs1FormatHint: digitalLink ? "digital_link" : "raw",
    // Without elements the starter label would carry sample data, not the decoded content.
    ...(elements.length > 0
      ? synthesizeStarterDocument({ elements, preferredSymbology: carrier })
      : synthesizeRawDocument(symbol)),
    extractedBarcodes: [{ command: symbol.symbology, symbology: carrier, payload: gs1Payload }],
    ...complete,
  };
}
