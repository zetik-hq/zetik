import type { LabelDocument } from "@zetik/wasm-client";

const ALLOWED_DOCUMENT_KEYS = new Set([
  "ir_version",
  "id",
  "canvas",
  "variables",
  "computed",
  "fragments",
  "rfid",
  "translations",
  "layers",
]);

const ALLOWED_MEDIA_TYPES = new Set([
  "direct_thermal",
  "thermal_transfer",
  "continuous_film",
  "die_cut_bicolor_ghs",
]);

const ALLOWED_ORIENTATIONS = new Set([0, 90, 180, 270]);

const ALLOWED_LAYER_TYPES = new Set([
  "rich_text",
  "barcode_1d",
  "barcode_2d",
  "shape_box",
  "line",
  "monochrome_graphic",
  "dynamic_table",
]);

export interface ParsedZetikPayloadSuccess {
  ok: true;
  document: LabelDocument;
  sampleData?: Record<string, unknown>;
  name?: string;
}

export interface ParsedZetikPayloadFailure {
  ok: false;
  errors: string[];
}

export type ParsedZetikPayload = ParsedZetikPayloadSuccess | ParsedZetikPayloadFailure;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0;
}

function isNonNegativeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

/** Validates an unknown value against the strict Zetik IR 1.0 LabelDocument contract. */
export function validateLabelDocument(value: unknown): string[] {
  const errors: string[] = [];

  if (!isPlainObject(value)) {
    return ["Document must be a JSON object."];
  }

  for (const key of Object.keys(value)) {
    if (!ALLOWED_DOCUMENT_KEYS.has(key)) {
      errors.push(`Unknown field "${key}" is not allowed on LabelDocument.`);
    }
  }

  if (value["ir_version"] !== "1.0") {
    errors.push('Field "ir_version" must be "1.0".');
  }

  if (typeof value["id"] !== "string" || value["id"].trim().length === 0) {
    errors.push('Field "id" must be a non-empty string.');
  }

  const canvas = value["canvas"];
  if (!isPlainObject(canvas)) {
    errors.push('Field "canvas" must be an object.');
  } else {
    if (!isPositiveInteger(canvas["width_um"])) {
      errors.push('Field "canvas.width_um" must be a positive integer (micrometers).');
    }
    if (!isPositiveInteger(canvas["height_um"])) {
      errors.push('Field "canvas.height_um" must be a positive integer (micrometers).');
    }
    if (
      typeof canvas["media_type"] !== "string" ||
      !ALLOWED_MEDIA_TYPES.has(canvas["media_type"])
    ) {
      errors.push('Field "canvas.media_type" must be a valid thermal media type.');
    }
    if (canvas["corner_radius_um"] !== undefined && !isNonNegativeInteger(canvas["corner_radius_um"])) {
      errors.push('Field "canvas.corner_radius_um" must be a non-negative integer.');
    }
    if (canvas["gap_um"] !== undefined && !isNonNegativeInteger(canvas["gap_um"])) {
      errors.push('Field "canvas.gap_um" must be a non-negative integer.');
    }
    if (
      canvas["orientation"] !== undefined &&
      (typeof canvas["orientation"] !== "number" || !ALLOWED_ORIENTATIONS.has(canvas["orientation"]))
    ) {
      errors.push('Field "canvas.orientation" must be 0, 90, 180, or 270.');
    }
  }

  const layers = value["layers"];
  if (!Array.isArray(layers)) {
    errors.push('Field "layers" must be an array.');
  } else {
    layers.forEach((layer, index) => {
      if (!isPlainObject(layer)) {
        errors.push(`Layer at index ${index} must be an object.`);
        return;
      }
      const layerType = layer["type"];
      if (typeof layerType !== "string" || !ALLOWED_LAYER_TYPES.has(layerType)) {
        errors.push(`Layer at index ${index} has unsupported type "${String(layerType)}".`);
      }
      const layerId = layer["layer_id"];
      if (typeof layerId !== "string" || layerId.trim().length === 0) {
        errors.push(`Layer at index ${index} must have a non-empty "layer_id".`);
      }
    });
  }

  return errors;
}

/**
 * Parses and strictly validates a `.zetik.json` string or `#ir=` JSON payload.
 * Accepts either a raw `LabelDocument` or a `{ document, sampleData?, name? }` envelope.
 */
export function parseZetikJsonPayload(rawJson: string): ParsedZetikPayload {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson);
  } catch (err) {
    return {
      ok: false,
      errors: [err instanceof Error ? `Invalid JSON: ${err.message}` : "Invalid JSON syntax."],
    };
  }

  if (!isPlainObject(parsed)) {
    return { ok: false, errors: ["Payload root must be a JSON object."] };
  }

  if ("document" in parsed && !("ir_version" in parsed)) {
    const errors = validateLabelDocument(parsed["document"]);
    if (errors.length > 0) {
      return { ok: false, errors };
    }

    const result: ParsedZetikPayloadSuccess = {
      ok: true,
      document: structuredClone(parsed["document"] as LabelDocument),
    };

    if (parsed["sampleData"] !== undefined) {
      if (!isPlainObject(parsed["sampleData"])) {
        return { ok: false, errors: ['Envelope field "sampleData" must be a JSON object.'] };
      }
      result.sampleData = structuredClone(parsed["sampleData"]);
    }

    if (parsed["name"] !== undefined) {
      if (typeof parsed["name"] !== "string" || parsed["name"].trim().length === 0) {
        return { ok: false, errors: ['Envelope field "name" must be a non-empty string.'] };
      }
      result.name = parsed["name"].trim();
    }

    return result;
  }

  const errors = validateLabelDocument(parsed);
  if (errors.length > 0) {
    return { ok: false, errors };
  }

  return {
    ok: true,
    document: structuredClone(parsed as unknown as LabelDocument),
  };
}

function canonicalizeValue(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(canonicalizeValue);
  }
  if (isPlainObject(value)) {
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(value).sort()) {
      const entry = value[key];
      if (entry !== undefined) {
        sorted[key] = canonicalizeValue(entry);
      }
    }
    return sorted;
  }
  return value;
}

/** Serializes a LabelDocument into deterministic canonical `.zetik.json` with zero UI metadata. */
export function serializeCanonicalZetikJson(document: LabelDocument): string {
  const cleanDocument: LabelDocument = {
    ir_version: document.ir_version,
    id: document.id,
    canvas: document.canvas,
    ...(document.variables !== undefined ? { variables: document.variables } : {}),
    ...(document.computed !== undefined ? { computed: document.computed } : {}),
    ...(document.fragments !== undefined ? { fragments: document.fragments } : {}),
    ...(document.rfid !== undefined ? { rfid: document.rfid } : {}),
    ...(document.translations !== undefined ? { translations: document.translations } : {}),
    layers: document.layers,
  };
  return `${JSON.stringify(canonicalizeValue(cleanDocument), null, 2)}\n`;
}

/** Reads a browser File as UTF-8 text with a FileReader fallback for jsdom environments. */
export function readFileAsText(file: File): Promise<string> {
  if (typeof file.text === "function") {
    return file.text();
  }
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () => reject(reader.error ?? new Error("Failed to read file."));
    reader.readAsText(file);
  });
}

/** Builds a clean, filesystem-safe `.zetik.json` filename from a draft name. */
export function buildZetikFilename(name: string): string {
  const trimmed = name.trim();
  if (trimmed.toLowerCase().endsWith(".zetik.json") && trimmed.length > ".zetik.json".length) {
    return trimmed;
  }
  const slug = trimmed
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    // Dash runs are already collapsed, so there is at most one dash at each end.
    .replace(/^-|-$/g, "");
  return `${slug.length > 0 ? slug : "label"}.zetik.json`;
}
