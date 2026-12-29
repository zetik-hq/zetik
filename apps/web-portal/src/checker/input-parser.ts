import type {
  BarcodeSymbology,
  Gs1ElementExpr,
  Gs1ElementReport,
  LabelDocument,
  LabelLayer,
  VariableSpec,
} from "@zetik/wasm-client";
import type { CHECKER_DICTIONARY } from "./i18n.js";

export type CheckerInputKind =
  | "hri"
  | "raw_gs1"
  | "gtin"
  | "digital_link"
  | "zetik_ir"
  | "zpl"
  | "tspl"
  | "image";

export interface ExtractedBarcode {
  command: string;
  symbology: BarcodeSymbology;
  payload: string;
}

/** Display name of a symbol read in an image, and the notes on what the image does not establish. */
export interface ImageSymbolSummary {
  label: string;
  notes: Extract<keyof (typeof CHECKER_DICTIONARY)["en"], `note${string}`>[];
}

export interface ParsedCheckerInput {
  kind: CheckerInputKind;
  sourceName?: string;
  /** Set when the payload was read in an image. */
  imageSymbol?: ImageSymbolSummary;
  rawText: string;
  gs1Payload: string | null;
  gs1FormatHint?: "raw" | "hri" | "digital_link";
  document: LabelDocument;
  data: Record<string, unknown>;
  extractedBarcodes: ExtractedBarcode[];
  isPartialExtraction: boolean;
  extractionWarnings: string[];
}

export const DEFAULT_WIDTH_UM = 100_000;
export const DEFAULT_HEIGHT_UM = 60_000;
export const SYNTHETIC_DOC_ID = "0195f2c0-7a1b-7000-8000-000000000038";

function isLabelDocument(value: unknown): value is LabelDocument {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as Partial<LabelDocument>;
  return (
    candidate.ir_version === "1.0" &&
    typeof candidate.id === "string" &&
    typeof candidate.canvas === "object" &&
    candidate.canvas !== null &&
    typeof candidate.canvas.width_um === "number" &&
    typeof candidate.canvas.height_um === "number" &&
    Array.isArray(candidate.layers)
  );
}

/** Normalizes user-typed FNC1 placeholders (`<GS>`, `^]`, `{GS}`) into ASCII `0x1D`. */
export function normalizeFnc1Placeholders(raw: string): string {
  return raw
    .replace(/<GS>/gi, "\x1d")
    .replace(/\{GS\}/gi, "\x1d")
    .replace(/\^\]/g, "\x1d")
    .replace(/\\x1d/gi, "\x1d");
}

function decodeZplFieldData(rawField: string, hexIndicator: string | null): string {
  let decoded = rawField;
  if (hexIndicator !== null && hexIndicator.length === 1) {
    const escapedIndicator = hexIndicator.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const hexPattern = new RegExp(`${escapedIndicator}([0-9A-Fa-f]{2})`, "g");
    decoded = decoded.replace(hexPattern, (_match, hex: string) =>
      String.fromCharCode(Number.parseInt(hex, 16)),
    );
  }
  // Strip ZPL Code 128 Subset C / GS1-128 FNC1 invocation prefixes (`>;`, `>8`, `>:`, `>9`)
  // and DataMatrix GS1 FNC1 escape prefix (`_1`).
  decoded = decoded.replace(/^(?:>[;8:9])+/g, "");
  decoded = decoded.replace(/^_1/, "");
  return normalizeFnc1Placeholders(decoded.trim());
}

function detectZplDimensionsUm(zpl: string): { widthUm: number; heightUm: number } {
  // Assume 203 dpi (125 um/dot) as default legacy ZPL assumption when converting dots to um.
  const pwMatch = /\^PW(\d+)/i.exec(zpl);
  const llMatch = /\^LL(\d+)/i.exec(zpl);
  const widthDots = pwMatch?.[1] ? Number.parseInt(pwMatch[1], 10) : 0;
  const heightDots = llMatch?.[1] ? Number.parseInt(llMatch[1], 10) : 0;
  return {
    widthUm: widthDots >= 160 ? Math.min(250_000, widthDots * 125) : DEFAULT_WIDTH_UM,
    heightUm: heightDots >= 120 ? Math.min(350_000, heightDots * 125) : DEFAULT_HEIGHT_UM,
  };
}

function extractZplBarcodes(zpl: string): {
  barcodes: ExtractedBarcode[];
  widthUm: number;
  heightUm: number;
  warnings: string[];
} {
  const barcodes: ExtractedBarcode[] = [];
  const warnings: string[] = [];
  const { widthUm, heightUm } = detectZplDimensionsUm(zpl);

  // Split by ^FS field separators and inspect each field for barcode commands + ^FD payload.
  const fields = zpl.split(/\^FS/i);
  for (const field of fields) {
    const fdIndex = field.search(/\^FD/i);
    if (fdIndex < 0) {
      continue;
    }
    const prefix = field.slice(0, fdIndex);
    const rawFd = field.slice(fdIndex + 3);

    const cmdMatch = /\^(BC|BX|BQ|BE|B2)(?=[NRIB,\s^]|$)/i.exec(prefix);
    if (!cmdMatch?.[1]) {
      continue;
    }
    const cmdUpper = `^${cmdMatch[1].toUpperCase()}`;

    // Check ^FH[indicator] (default indicator is `_` when omitted).
    const fhMatch = /\^FH([^^\r\n])?/i.exec(prefix);
    const hexIndicator = fhMatch ? (fhMatch[1] ?? "_") : null;

    let payload = decodeZplFieldData(rawFd, hexIndicator);
    // ZPL ^BQ QR payloads often start with `QA,` / `MA,` / `LA,` / `HA,` switches.
    if (cmdUpper === "^BQ") {
      payload = payload.replace(/^[LMQH][ANM],/i, "");
    }

    if (payload.length === 0) {
      continue;
    }

    const symbology: BarcodeSymbology =
      cmdUpper === "^BX"
        ? "gs1_datamatrix"
        : cmdUpper === "^BQ"
          ? payload.startsWith("http://") || payload.startsWith("https://")
            ? "gs1_digital_link_qr"
            : "qr_raw"
          : cmdUpper === "^BE"
            ? "ean13"
            : cmdUpper === "^B2"
              ? "itf14"
              : "gs1_128";

    barcodes.push({ command: cmdUpper, symbology, payload });
  }

  if (barcodes.length === 0) {
    warnings.push(
      "No supported ZPL barcode commands (^BC, ^BX, ^BQ, ^BE, ^B2 with ^FD) were detected.",
    );
  }

  return { barcodes, widthUm, heightUm, warnings };
}

function parseTsplSizeUm(tspl: string): { widthUm: number; heightUm: number } {
  const mmMatch = /^\s*SIZE\s+(\d+(?:\.\d+)?)\s*mm\s*,\s*(\d+(?:\.\d+)?)\s*mm/im.exec(tspl);
  if (mmMatch?.[1] && mmMatch[2]) {
    return {
      widthUm: Math.max(20_000, Math.round(Number.parseFloat(mmMatch[1]) * 1_000)),
      heightUm: Math.max(15_000, Math.round(Number.parseFloat(mmMatch[2]) * 1_000)),
    };
  }
  const inchMatch = /^\s*SIZE\s+(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)/im.exec(tspl);
  if (inchMatch?.[1] && inchMatch[2]) {
    return {
      widthUm: Math.max(20_000, Math.round(Number.parseFloat(inchMatch[1]) * 25_400)),
      heightUm: Math.max(15_000, Math.round(Number.parseFloat(inchMatch[2]) * 25_400)),
    };
  }
  return { widthUm: DEFAULT_WIDTH_UM, heightUm: DEFAULT_HEIGHT_UM };
}

function extractTsplBarcodes(tspl: string): {
  barcodes: ExtractedBarcode[];
  widthUm: number;
  heightUm: number;
  warnings: string[];
} {
  const barcodes: ExtractedBarcode[] = [];
  const warnings: string[] = [];
  const { widthUm, heightUm } = parseTsplSizeUm(tspl);

  const lines = tspl.split(/\r?\n/);
  for (const rawLine of lines) {
    const line = rawLine.trim();
    const cmdMatch = /^(BARCODE|DMATRIX|QRCODE)\s+/i.exec(line);
    if (!cmdMatch?.[1]) {
      continue;
    }
    const command = cmdMatch[1].toUpperCase();
    // Extract the last double-quoted payload on the command line. The closing quote is optional
    // in the regex: an unterminated string is then read once, not again from each escaped quote.
    let lastQuoted: string | undefined;
    for (const [, content, closingQuote] of line.matchAll(/"((?:[^"\\]|\\.)*)("?)/g)) {
      if (closingQuote) {
        lastQuoted = content;
      }
    }
    if (!lastQuoted) {
      continue;
    }
    const payload = normalizeFnc1Placeholders(lastQuoted.trim());
    if (payload.length === 0) {
      continue;
    }

    const symbology: BarcodeSymbology =
      command === "DMATRIX"
        ? "gs1_datamatrix"
        : command === "QRCODE"
          ? payload.startsWith("http://") || payload.startsWith("https://")
            ? "gs1_digital_link_qr"
            : "qr_raw"
          : "gs1_128";

    barcodes.push({ command, symbology, payload });
  }

  if (barcodes.length === 0) {
    warnings.push("No supported TSPL2 barcode commands (BARCODE, DMATRIX, QRCODE) were detected.");
  }

  return { barcodes, widthUm, heightUm, warnings };
}

function quickParseHri(input: string): Gs1ElementReport[] {
  const elements: Gs1ElementReport[] = [];
  const regex = /\((\d{2,4})\)([^(]+)/g;
  let match = regex.exec(input);
  while (match !== null) {
    const ai = match[1];
    const value = match[2];
    if (ai !== undefined && value !== undefined && value.trim().length > 0) {
      elements.push({ ai, value: value.trim() });
    }
    match = regex.exec(input);
  }
  return elements;
}

export function quickParseDigitalLink(uri: string): Gs1ElementReport[] {
  try {
    const url = new URL(uri);
    const segments = url.pathname.split("/").filter((s) => s.length > 0);
    const elements: Gs1ElementReport[] = [];
    for (let i = 0; i + 1 < segments.length; i += 2) {
      const ai = segments[i];
      const val = segments[i + 1];
      if (ai && val && /^\d{2,4}$/.test(ai)) {
        elements.push({ ai, value: decodeURIComponent(val) });
      }
    }
    url.searchParams.forEach((value, key) => {
      if (/^\d{2,4}$/.test(key) && value.length > 0) {
        elements.push({ ai: key, value });
      }
    });
    return elements;
  } catch {
    return [];
  }
}

export function quickParseRawGs1(raw: string): Gs1ElementReport[] {
  const normalized = normalizeFnc1Placeholders(raw.trim());
  const elements: Gs1ElementReport[] = [];
  let cursor = 0;
  const fixedLengths: Record<string, number> = {
    "00": 18,
    "01": 14,
    "02": 14,
    "11": 6,
    "13": 6,
    "15": 6,
    "17": 6,
  };
  while (cursor < normalized.length) {
    if (normalized[cursor] === "\x1d") {
      cursor += 1;
      continue;
    }
    const ai2 = normalized.slice(cursor, cursor + 2);
    const fixedLen = fixedLengths[ai2];
    if (fixedLen !== undefined) {
      const val = normalized.slice(cursor + 2, cursor + 2 + fixedLen);
      if (val.length === fixedLen) {
        elements.push({ ai: ai2, value: val });
        cursor += 2 + fixedLen;
        continue;
      }
      break;
    }
    if (ai2 === "10" || ai2 === "21" || ai2 === "22") {
      const nextGs = normalized.indexOf("\x1d", cursor + 2);
      const end = nextGs >= 0 ? nextGs : normalized.length;
      const val = normalized.slice(cursor + 2, end);
      if (val.length > 0) {
        elements.push({ ai: ai2, value: val });
      }
      cursor = end + 1;
      continue;
    }
    break;
  }
  return elements;
}

/**
 * Synthesizes a strict `zetik-ir` `LabelDocument` (zero unknown fields) and matching `data`
 * context from GS1 elements for multi-DPI thermal audit and Studio handoff.
 */
export function synthesizeStarterDocument(options: {
  elements: Gs1ElementReport[];
  preferredSymbology: BarcodeSymbology;
  widthUm?: number;
  heightUm?: number;
  titleText?: string;
  digitalLinkDomain?: string;
}): { document: LabelDocument; data: Record<string, unknown> } {
  const effectiveElements: Gs1ElementReport[] =
    options.elements.length > 0
      ? options.elements
      : [
          { ai: "01", value: "03456789012340" },
          { ai: "10", value: "LOT2026A" },
        ];

  const is2D =
    options.preferredSymbology === "gs1_datamatrix" ||
    options.preferredSymbology === "gs1_digital_link_qr" ||
    options.preferredSymbology === "qr_raw";

  const totalGs1Chars = effectiveElements.reduce(
    (sum, el) => sum + el.ai.length + el.value.length,
    0,
  );
  const widthUm =
    options.widthUm !== undefined
      ? options.widthUm
      : !is2D && totalGs1Chars > 24
        ? 120_000
        : DEFAULT_WIDTH_UM;
  const heightUm = options.heightUm ?? DEFAULT_HEIGHT_UM;

  const variables: Record<string, VariableSpec> = {
    label_title: { type: "string", max_length: 120 },
  };
  const data: Record<string, unknown> = {
    label_title: options.titleText ?? "ZETIK GS1 SUNRISE 2027 AUDIT",
  };
  const gs1Elements: Gs1ElementExpr[] = [];

  effectiveElements.forEach((el, index) => {
    const varName = `ai_${el.ai}_${index}`;
    variables[varName] =
      el.ai === "01" && /^\d{14}$/.test(el.value)
        ? { type: "gs1_gtin14" }
        : { type: "string", max_length: 80 };
    data[varName] = el.value;
    gs1Elements.push({ ai: el.ai, expr: varName });
  });

  const layers: LabelLayer[] = [
    {
      type: "shape_box",
      layer_id: "frame",
      x_um: 2_000,
      y_um: 2_000,
      width_um: Math.max(10_000, widthUm - 4_000),
      height_um: Math.max(10_000, heightUm - 4_000),
      stroke_um: 400,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "header_text",
      x_um: 5_000,
      y_um: 5_000,
      width_um: Math.max(10_000, widthUm - 10_000),
      height_um: 10_000,
      font_family: "Inter",
      font_size_um: 2_800,
      text_expr: "label_title",
      align: "left",
      rotation: 0,
    },
  ];

  if (is2D) {
    const sym: "gs1_datamatrix" | "gs1_digital_link_qr" =
      options.preferredSymbology === "gs1_datamatrix"
        ? "gs1_datamatrix"
        : "gs1_digital_link_qr";
    const sizeUm = Math.min(34_000, Math.max(20_000, heightUm - 22_000));
    layers.push({
      type: "barcode_2d",
      layer_id: "gs1_2d",
      x_um: 6_000,
      y_um: 18_000,
      width_um: sizeUm,
      height_um: sizeUm,
      symbology: sym,
      target_module_um: sym === "gs1_digital_link_qr" ? 500 : 375,
      quiet_zone_modules: sym === "gs1_digital_link_qr" ? 4 : 2,
      ...(sym === "gs1_digital_link_qr"
        ? { digital_link_domain: options.digitalLinkDomain ?? "id.gs1.org" }
        : {}),
      gs1_elements: gs1Elements,
      rotation: 0,
    });
  } else {
    layers.push({
      type: "barcode_1d",
      layer_id: "gs1_1d",
      x_um: 5_000,
      y_um: 20_000,
      width_um: Math.max(20_000, widthUm - 10_000),
      height_um: Math.max(18_000, heightUm - 26_000),
      symbology: "gs1_128",
      target_module_um: totalGs1Chars > 24 ? 255 : 375,
      quiet_zone_modules: 10,
      show_human_readable: true,
      gs1_elements: gs1Elements,
      rotation: 0,
    });
  }

  return {
    document: {
      ir_version: "1.0",
      id: SYNTHETIC_DOC_ID,
      canvas: {
        width_um: widthUm,
        height_um: heightUm,
        corner_radius_um: 2_000,
        gap_um: 3_000,
        media_type: "direct_thermal",
        orientation: 0,
      },
      variables,
      computed: {},
      fragments: [],
      translations: {},
      layers,
    },
    data,
  };
}

/** Synthesizes a compact 2D-only LabelDocument for Sunrise 2027 DataMatrix or Digital Link QR preview. */
export function synthesizeSunrise2027PreviewDoc(
  symbology: "gs1_datamatrix" | "gs1_digital_link_qr",
  elements: Gs1ElementReport[],
  digitalLinkDomain = "id.gs1.org",
): { document: LabelDocument; data: Record<string, unknown> } {
  const effectiveElements =
    elements.length > 0 ? elements : [{ ai: "01", value: "03456789012340" }];
  const variables: Record<string, VariableSpec> = {};
  const data: Record<string, unknown> = {};
  const gs1Elements: Gs1ElementExpr[] = [];

  effectiveElements.forEach((el, index) => {
    const varName = `ai_${el.ai}_${index}`;
    variables[varName] =
      el.ai === "01" && /^\d{14}$/.test(el.value)
        ? { type: "gs1_gtin14" }
        : { type: "string", max_length: 80 };
    data[varName] = el.value;
    gs1Elements.push({ ai: el.ai, expr: varName });
  });

  return {
    document: {
      ir_version: "1.0",
      id: SYNTHETIC_DOC_ID,
      canvas: {
        width_um: 40_000,
        height_um: 40_000,
        corner_radius_um: 0,
        gap_um: 2_000,
        media_type: "direct_thermal",
        orientation: 0,
      },
      variables,
      computed: {},
      fragments: [],
      translations: {},
      layers: [
        {
          type: "barcode_2d",
          layer_id: symbology === "gs1_datamatrix" ? "sunrise_dm" : "sunrise_qr",
          x_um: 4_000,
          y_um: 4_000,
          width_um: 32_000,
          height_um: 32_000,
          symbology,
          target_module_um: symbology === "gs1_digital_link_qr" ? 500 : 375,
          quiet_zone_modules: symbology === "gs1_digital_link_qr" ? 4 : 2,
          ...(symbology === "gs1_digital_link_qr"
            ? { digital_link_domain: digitalLinkDomain }
            : {}),
          gs1_elements: gs1Elements,
          rotation: 0,
        },
      ],
    },
    data,
  };
}

function synthesizeDataForIrDocument(doc: LabelDocument): Record<string, unknown> {
  const data: Record<string, unknown> = {};
  for (const [key, spec] of Object.entries(doc.variables ?? {})) {
    if (spec.type === "gs1_gtin14") {
      data[key] = "03456789012340";
    } else if (spec.type === "date") {
      data[key] = "2027-12-31";
    } else if (spec.type === "int") {
      data[key] = spec.min ?? 1;
    } else {
      data[key] =
        key.toLowerCase().includes("ingredient") || key.toLowerCase().includes("allergen")
          ? "Wheat flour, whole milk, fresh eggs."
          : key.toLowerCase().includes("lot")
            ? "LOT2026A"
            : key.toLowerCase().includes("serial") || key.toLowerCase() === "sn"
              ? "SN20270001"
              : "SAMPLE";
    }
  }
  return data;
}

function extractGs1HriFromIrDocument(
  doc: LabelDocument,
  data: Record<string, unknown>,
): string | null {
  for (const layer of doc.layers) {
    if (
      (layer.type === "barcode_1d" || layer.type === "barcode_2d") &&
      layer.gs1_elements &&
      layer.gs1_elements.length > 0
    ) {
      const parts = layer.gs1_elements.map((el) => {
        const expr = el.expr.trim();
        let value = "";
        if (expr.startsWith('"') && expr.endsWith('"') && expr.length >= 2) {
          value = expr.slice(1, -1);
        } else if (expr in data) {
          value = String(data[expr]);
        } else {
          value = expr;
        }
        return `(${el.ai})${value}`;
      });
      return parts.join("");
    }
  }
  return null;
}

function detectFormatHint(payload: string): "raw" | "hri" | "digital_link" {
  const trimmed = payload.trim();
  if (/^https?:\/\//i.test(trimmed)) {
    return "digital_link";
  }
  if (/^\(\d{2,4}\)/.test(trimmed)) {
    return "hri";
  }
  return "raw";
}

/**
 * Detects and parses any supported Checker input format:
 * - Zetik IR `.json` (`LabelDocument` or `{ document, data }` envelope)
 * - Legacy `.zpl` print files (`^XA...^XZ`)
 * - Legacy `.tspl` print files (`SIZE` / `BARCODE` / `DMATRIX` / `QRCODE`)
 * - GS1 Digital Link URIs (`https://...`)
 * - Parenthesized GS1 HRI (`(01)...`)
 * - Typed EAN-8, UPC-A or EAN-13 numbers (exactly 8, 12 or 13 digits), audited as AI (01)
 * - Raw GS1 element strings (`01...` with optional `0x1D` / `<GS>` FNC1)
 */
export function parseCheckerInput(rawText: string, sourceName?: string): ParsedCheckerInput {
  const trimmed = rawText.trim();
  const lowerName = sourceName?.toLowerCase() ?? "";

  // 1. Zetik IR JSON
  if (trimmed.startsWith("{")) {
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (isLabelDocument(parsed)) {
        const data = synthesizeDataForIrDocument(parsed);
        const gs1Payload = extractGs1HriFromIrDocument(parsed, data);
        return {
          kind: "zetik_ir",
          ...(sourceName !== undefined ? { sourceName } : {}),
          rawText,
          gs1Payload,
          ...(gs1Payload !== null ? { gs1FormatHint: "hri" as const } : {}),
          document: parsed,
          data,
          extractedBarcodes: [],
          isPartialExtraction: false,
          extractionWarnings: [],
        };
      }
      if (
        typeof parsed === "object" &&
        parsed !== null &&
        "document" in parsed &&
        isLabelDocument((parsed as { document: unknown }).document)
      ) {
        const envelope = parsed as { document: LabelDocument; data?: Record<string, unknown> };
        const data = envelope.data ?? synthesizeDataForIrDocument(envelope.document);
        const gs1Payload = extractGs1HriFromIrDocument(envelope.document, data);
        return {
          kind: "zetik_ir",
          ...(sourceName !== undefined ? { sourceName } : {}),
          rawText,
          gs1Payload,
          ...(gs1Payload !== null ? { gs1FormatHint: "hri" as const } : {}),
          document: envelope.document,
          data,
          extractedBarcodes: [],
          isPartialExtraction: false,
          extractionWarnings: [],
        };
      }
    } catch {
      // Fall through to non-JSON detection.
    }
  }

  // 2. Legacy ZPL II
  const looksLikeZpl =
    lowerName.endsWith(".zpl") || /\^XA/i.test(trimmed) || /\^F[DO]/i.test(trimmed);
  if (looksLikeZpl) {
    const { barcodes, widthUm, heightUm, warnings } = extractZplBarcodes(trimmed);
    const primary = barcodes[0] ?? null;
    const gs1Payload = primary ? primary.payload : null;
    const formatHint = gs1Payload ? detectFormatHint(gs1Payload) : undefined;
    const elements =
      gs1Payload === null
        ? []
        : formatHint === "digital_link"
          ? quickParseDigitalLink(gs1Payload)
          : formatHint === "hri"
            ? quickParseHri(gs1Payload)
            : quickParseRawGs1(gs1Payload);
    const { document, data } = synthesizeStarterDocument({
      elements,
      preferredSymbology: primary?.symbology ?? "gs1_128",
      widthUm,
      heightUm,
      titleText: sourceName ? `ZPL EXTRACT: ${sourceName}` : "ZPL BARCODE EXTRACT",
    });
    return {
      kind: "zpl",
      ...(sourceName !== undefined ? { sourceName } : {}),
      rawText,
      gs1Payload,
      ...(formatHint !== undefined ? { gs1FormatHint: formatHint } : {}),
      document,
      data,
      extractedBarcodes: barcodes,
      isPartialExtraction: true,
      extractionWarnings: warnings,
    };
  }

  // 3. Legacy TSPL2
  const looksLikeTspl =
    lowerName.endsWith(".tspl") ||
    /^\s*(SIZE|BARCODE|DMATRIX|QRCODE|PRINT)\b/im.test(trimmed);
  if (looksLikeTspl) {
    const { barcodes, widthUm, heightUm, warnings } = extractTsplBarcodes(trimmed);
    const primary = barcodes[0] ?? null;
    const gs1Payload = primary ? primary.payload : null;
    const formatHint = gs1Payload ? detectFormatHint(gs1Payload) : undefined;
    const elements =
      gs1Payload === null
        ? []
        : formatHint === "digital_link"
          ? quickParseDigitalLink(gs1Payload)
          : formatHint === "hri"
            ? quickParseHri(gs1Payload)
            : quickParseRawGs1(gs1Payload);
    const { document, data } = synthesizeStarterDocument({
      elements,
      preferredSymbology: primary?.symbology ?? "gs1_128",
      widthUm,
      heightUm,
      titleText: sourceName ? `TSPL EXTRACT: ${sourceName}` : "TSPL BARCODE EXTRACT",
    });
    return {
      kind: "tspl",
      ...(sourceName !== undefined ? { sourceName } : {}),
      rawText,
      gs1Payload,
      ...(formatHint !== undefined ? { gs1FormatHint: formatHint } : {}),
      document,
      data,
      extractedBarcodes: barcodes,
      isPartialExtraction: true,
      extractionWarnings: warnings,
    };
  }

  // 4. GS1 Digital Link URI
  if (/^https?:\/\//i.test(trimmed)) {
    const elements = quickParseDigitalLink(trimmed);
    let domain = "id.gs1.org";
    try {
      domain = new URL(trimmed).host;
    } catch {
      // Keep default GS1 domain.
    }
    const { document, data } = synthesizeStarterDocument({
      elements,
      preferredSymbology: "gs1_digital_link_qr",
      digitalLinkDomain: domain,
      titleText: "GS1 DIGITAL LINK QR",
    });
    return {
      kind: "digital_link",
      ...(sourceName !== undefined ? { sourceName } : {}),
      rawText,
      gs1Payload: trimmed,
      gs1FormatHint: "digital_link",
      document,
      data,
      extractedBarcodes: [],
      isPartialExtraction: false,
      extractionWarnings: [],
    };
  }

  // 5. Parenthesized GS1 HRI
  if (/^\(\d{2,4}\)/.test(trimmed)) {
    const elements = quickParseHri(trimmed);
    const { document, data } = synthesizeStarterDocument({
      elements,
      preferredSymbology: "gs1_128",
      titleText: "GS1 HRI LABEL",
    });
    return {
      kind: "hri",
      ...(sourceName !== undefined ? { sourceName } : {}),
      rawText,
      gs1Payload: trimmed,
      gs1FormatHint: "hri",
      document,
      data,
      extractedBarcodes: [],
      isPartialExtraction: false,
      extractionWarnings: [],
    };
  }

  // 6. Typed retail number. A few element strings have the same shape, such as `17271231`: the
  // Checker says which reading it chose, and the parenthesized form stays available for them.
  if (/^(?:\d{8}|\d{12,13})$/.test(trimmed)) {
    const gs1Payload = `01${trimmed.padStart(14, "0")}`;
    const { document, data } = synthesizeStarterDocument({
      elements: quickParseRawGs1(gs1Payload),
      preferredSymbology: "gs1_128",
      titleText: "GTIN LABEL",
    });
    return {
      kind: "gtin",
      ...(sourceName !== undefined ? { sourceName } : {}),
      rawText,
      gs1Payload,
      gs1FormatHint: "raw",
      document,
      data,
      extractedBarcodes: [],
      isPartialExtraction: false,
      extractionWarnings: [],
    };
  }

  // 7. Raw GS1 Element String (default fallback)
  const normalizedRaw = normalizeFnc1Placeholders(trimmed);
  const elements = quickParseRawGs1(normalizedRaw);
  const { document, data } = synthesizeStarterDocument({
    elements,
    preferredSymbology: "gs1_128",
    titleText: "GS1 ELEMENT STRING",
  });
  return {
    kind: "raw_gs1",
    ...(sourceName !== undefined ? { sourceName } : {}),
    rawText,
    gs1Payload: normalizedRaw.length > 0 ? normalizedRaw : null,
    gs1FormatHint: "raw",
    document,
    data,
    extractedBarcodes: [],
    isPartialExtraction: false,
    extractionWarnings: [],
  };
}
