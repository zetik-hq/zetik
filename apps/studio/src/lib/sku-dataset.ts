import type {
  AuditLabelOptions,
  IsoOpticalGrade,
  LabelAuditReport,
  LabelDocument,
  WasmClient,
} from "@zetik/wasm-client";

export interface SkuRow {
  index: number;
  label: string;
  data: Record<string, unknown>;
}

export interface ParsedSkuCatalog {
  format: "csv" | "json";
  columns: string[];
  rows: SkuRow[];
}

export type SkuAuditStatus = "ok" | "warning" | "error";

export interface SkuRowAuditResult {
  rowIndex: number;
  status: SkuAuditStatus;
  isoGrade: IsoOpticalGrade;
  hasIncoViolation: boolean;
  summary: string;
  report: LabelAuditReport;
}

const LABEL_CANDIDATE_KEYS = ["sku", "SKU", "code", "id", "product_name", "name", "gtin", "lot"];

function deriveRowLabel(data: Record<string, unknown>, index: number): string {
  for (const key of LABEL_CANDIDATE_KEYS) {
    const val = data[key];
    if (typeof val === "string" && val.trim() !== "") {
      return val.trim();
    }
    if (typeof val === "number" && Number.isFinite(val)) {
      return String(val);
    }
  }
  return `Row #${index + 1}`;
}

/** Converts persisted raw dataset row records into indexed `SkuRow` entries for the SKU stepper. */
export function buildSkuRowsFromRecords(records: readonly Record<string, unknown>[]): SkuRow[] {
  return records.map((data, index) => ({
    index,
    label: deriveRowLabel(data, index),
    data: structuredClone(data),
  }));
}

function detectCsvDelimiter(headerLine: string): "," | ";" {
  let commaCount = 0;
  let semicolonCount = 0;
  let inQuotes = false;

  for (let i = 0; i < headerLine.length; i++) {
    const ch = headerLine[i];
    if (ch === '"') {
      inQuotes = !inQuotes;
    } else if (!inQuotes) {
      if (ch === ",") commaCount += 1;
      else if (ch === ";") semicolonCount += 1;
    }
  }

  return semicolonCount > commaCount ? ";" : ",";
}

/** RFC-4180 CSV parser supporting quoted commas, escaped `""`, CRLF/LF, and `;` delimiter. */
function parseCsvRecords(input: string, delimiter: "," | ";"): string[][] {
  const records: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;

  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    if (ch === undefined) {
      break;
    }

    if (inQuotes) {
      if (ch === '"') {
        if (input[i + 1] === '"') {
          field += '"';
          i += 1;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
      continue;
    }

    if (ch === '"') {
      inQuotes = true;
    } else if (ch === delimiter) {
      row.push(field);
      field = "";
    } else if (ch === "\r" || ch === "\n") {
      if (ch === "\r" && input[i + 1] === "\n") {
        i += 1;
      }
      row.push(field);
      field = "";
      if (row.some((cell) => cell.trim() !== "")) {
        records.push(row);
      }
      row = [];
    } else {
      field += ch;
    }
  }

  if (field.length > 0 || row.length > 0) {
    row.push(field);
    if (row.some((cell) => cell.trim() !== "")) {
      records.push(row);
    }
  }

  return records;
}

function extractJsonArray(parsed: unknown): Record<string, unknown>[] {
  if (Array.isArray(parsed)) {
    return parsed.filter(
      (item): item is Record<string, unknown> =>
        typeof item === "object" && item !== null && !Array.isArray(item),
    );
  }
  if (typeof parsed === "object" && parsed !== null) {
    const record = parsed as Record<string, unknown>;
    for (const wrapperKey of ["skus", "items", "rows", "data", "products"]) {
      const candidate = record[wrapperKey];
      if (Array.isArray(candidate)) {
        return candidate.filter(
          (item): item is Record<string, unknown> =>
            typeof item === "object" && item !== null && !Array.isArray(item),
        );
      }
    }
  }
  throw new Error("JSON catalog must be an array of objects or contain a `skus`/`items`/`rows` array.");
}

/** Parses an ERP product catalog from CSV or JSON text into indexed SKU rows. */
export function parseSkuCatalogText(rawText: string, fileName?: string): ParsedSkuCatalog {
  const cleaned = rawText.replace(/^\uFEFF/, "").trim();
  if (cleaned === "") {
    throw new Error("Catalog input is empty.");
  }

  const looksLikeJson =
    fileName?.toLowerCase().endsWith(".json") ||
    cleaned.startsWith("[") ||
    cleaned.startsWith("{");

  if (looksLikeJson) {
    const parsed: unknown = JSON.parse(cleaned);
    const objects = extractJsonArray(parsed);
    if (objects.length === 0) {
      throw new Error("JSON catalog contains no SKU objects.");
    }
    const columnSet = new Set<string>();
    for (const obj of objects) {
      for (const key of Object.keys(obj)) {
        columnSet.add(key);
      }
    }
    const rows: SkuRow[] = objects.map((data, index) => ({
      index,
      label: deriveRowLabel(data, index),
      data,
    }));
    return {
      format: "json",
      columns: Array.from(columnSet),
      rows,
    };
  }

  const firstNewline = cleaned.search(/\r?\n/);
  const headerLine = firstNewline === -1 ? cleaned : cleaned.slice(0, firstNewline);
  const delimiter = detectCsvDelimiter(headerLine);
  const records = parseCsvRecords(cleaned, delimiter);
  if (records.length < 2) {
    throw new Error("CSV catalog must include a header row and at least one SKU row.");
  }

  const rawHeaders = records[0] ?? [];
  const columns = rawHeaders.map((h, idx) => {
    const trimmed = h.trim();
    return trimmed !== "" ? trimmed : `col_${idx + 1}`;
  });

  const rows: SkuRow[] = [];
  for (let i = 1; i < records.length; i++) {
    const cells = records[i] ?? [];
    const data: Record<string, unknown> = {};
    for (let col = 0; col < columns.length; col++) {
      const key = columns[col];
      if (key !== undefined) {
        data[key] = cells[col]?.trim() ?? "";
      }
    }
    const rowIndex = rows.length;
    rows.push({
      index: rowIndex,
      label: deriveRowLabel(data, rowIndex),
      data,
    });
  }

  return {
    format: "csv",
    columns,
    rows,
  };
}

/** Extracts EU INCO 1169/2011 legal-floor or text-overflow violation messages from an audit report. */
export function extractIncoFloorViolations(report: LabelAuditReport | null): string[] {
  if (!report) {
    return [];
  }

  const messages: string[] = [];

  for (const diag of report.ir_validation.diagnostics) {
    const code = diag.code.toLowerCase();
    const msg = diag.message.toLowerCase();
    if (
      diag.severity === "error" &&
      (code.includes("inco") ||
        code.includes("legal_floor") ||
        code.includes("auto_shrink") ||
        msg.includes("inco") ||
        msg.includes("legal floor"))
    ) {
      messages.push(diag.message);
    }
  }

  if (report.render_error) {
    const lower = report.render_error.toLowerCase();
    if (
      lower.includes("inco") ||
      lower.includes("legal floor") ||
      lower.includes("auto_shrink") ||
      lower.includes("overflow")
    ) {
      messages.push(report.render_error);
    }
  }

  return messages;
}

/** Classifies a single `LabelAuditReport` into an aggregate status for SKU table highlighting. */
export function classifyAuditReport(report: LabelAuditReport): {
  status: SkuAuditStatus;
  hasIncoViolation: boolean;
  summary: string;
} {
  const incoViolations = extractIncoFloorViolations(report);
  const hasIncoViolation = incoViolations.length > 0;

  if (!report.is_valid || report.iso_grade === "F" || report.render_error || hasIncoViolation) {
    const firstError =
      incoViolations[0] ??
      report.render_error ??
      report.ir_validation.diagnostics.find((d) => d.severity === "error")?.message ??
      report.barcodes.find((b) => !b.quiet_zone_valid || b.iso_grade === "F")?.layer_id ??
      "Blocking audit failure";
    return {
      status: "error",
      hasIncoViolation,
      summary: firstError,
    };
  }

  if (report.iso_grade !== "A" || report.render_diagnostics.length > 0) {
    const firstWarning =
      report.render_diagnostics[0]?.message ??
      report.ir_validation.diagnostics[0]?.message ??
      `ISO Grade ${report.iso_grade}`;
    return {
      status: "warning",
      hasIncoViolation: false,
      summary: firstWarning,
    };
  }

  return {
    status: "ok",
    hasIncoViolation: false,
    summary: "Grade A",
  };
}

/**
 * Batch-audits an imported SKU catalog through the injectable `WasmClient` seam.
 * Supports optional progress reporting and AbortSignal cancellation.
 */
export async function auditSkuDataset(
  client: WasmClient,
  document: LabelDocument,
  rows: readonly SkuRow[],
  options: AuditLabelOptions,
  signal?: AbortSignal,
): Promise<SkuRowAuditResult[]> {
  const docJson = JSON.stringify(document);
  const results: SkuRowAuditResult[] = [];

  for (const row of rows) {
    if (signal?.aborted) {
      break;
    }
    const report = await client.auditLabel(docJson, JSON.stringify(row.data), options);
    const classified = classifyAuditReport(report);
    results.push({
      rowIndex: row.index,
      status: classified.status,
      isoGrade: report.iso_grade,
      hasIncoViolation: classified.hasIncoViolation,
      summary: classified.summary,
      report,
    });
  }

  return results;
}

/** Built-in sample ERP CSV dataset for quick interactive testing inside Studio. */
export const SAMPLE_ERP_CSV = [
  "sku,gtin,lot,ingredients,net_weight_g,price_eur,origin",
  'SKU-001,03456789012340,LOT2026A,"Farine de ble, lait entier, oeufs frais.",400,3.60,France',
  'SKU-002,03456789012357,LOT2026B,"Eau, farine de ble, beurre, sel marin, levure.",250,2.50,France',
  'SKU-003,03456789012364,LOT2026C,"Lait pasteurise, ferments lactiques, presure, sel, noix, soja, gluten, celeri, moutarde, sesame.",500,6.25,Belgium',
].join("\n");
