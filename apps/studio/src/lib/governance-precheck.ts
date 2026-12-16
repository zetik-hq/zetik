import type {
  AuditLabelOptions,
  LabelAuditReport,
  LabelDocument,
  WasmClient,
} from "@zetik/wasm-client";
import type { SkuRow } from "./sku-dataset.js";

/** Largest ERP batch the governance pre-check audits in one run. */
export const PRECHECK_MAX_SKUS = 200;

/** EU INCO 1169/2011 x-height floor applied by the clean-pass gate, whatever the validation profile. */
export const PRECHECK_INCO_MIN_FONT_UM = 1_200;

/** Reason a SKU blocks the governance clean pass. */
export type PrecheckBlocker = "overflow" | "inco_font" | "gs1" | "ghs";

export const PRECHECK_BLOCKERS: readonly PrecheckBlocker[] = ["overflow", "inco_font", "gs1", "ghs"];

export interface PrecheckClassification {
  blockers: PrecheckBlocker[];
  messages: string[];
}

export interface SkuPrecheckResult extends PrecheckClassification {
  rowIndex: number;
  label: string;
}

export interface BatchPrecheckResult {
  /** Rows actually audited, in catalog order. */
  rows: SkuPrecheckResult[];
  /** Audited rows with at least one blocker. */
  blockedRows: SkuPrecheckResult[];
  blockerCounts: Record<PrecheckBlocker, number>;
  checkedCount: number;
  /** Rows beyond `PRECHECK_MAX_SKUS` or left unchecked after an abort. */
  skippedCount: number;
  /** True only when every row was audited and none is blocked. */
  cleanPass: boolean;
}

export interface BatchPrecheckOptions {
  /** Record audited when the catalog is empty (the Studio sample data). */
  sample?: Record<string, unknown>;
  signal?: AbortSignal;
}

const OVERFLOW = /overflow/i;
const INCO = /inco|legal[ _]floor/i;
const GS1 = /gs1/i;
const GHS = /\bghs|clp\b|ghs_/i;

function incoFontViolations(doc: LabelDocument): string[] {
  const messages: string[] = [];
  for (const layer of doc.layers) {
    if (
      layer.type === "rich_text" &&
      layer.inco_formatter !== undefined &&
      layer.font_size_um < PRECHECK_INCO_MIN_FONT_UM
    ) {
      messages.push(
        `${layer.layer_id}: INCO text at ${layer.font_size_um} um is below ${PRECHECK_INCO_MIN_FONT_UM} um`,
      );
    }
  }
  return messages;
}

/**
 * Maps one audit report onto the clean-pass blockers: text overflow, INCO text
 * under 1.2 mm, GS1 errors, and GHS/CLP errors. Warnings never block.
 */
export function classifyPrecheckReport(
  report: LabelAuditReport,
  doc: LabelDocument,
): PrecheckClassification {
  const found = new Map<PrecheckBlocker, string[]>();
  const add = (blocker: PrecheckBlocker, message: string) => {
    const list = found.get(blocker) ?? [];
    list.push(message);
    found.set(blocker, list);
  };

  if (report.render_error) {
    const text = report.render_error;
    if (OVERFLOW.test(text)) add("overflow", text);
    else if (GHS.test(text)) add("ghs", text);
    else if (GS1.test(text)) add("gs1", text);
    else if (INCO.test(text)) add("inco_font", text);
  }

  for (const diag of report.ir_validation.diagnostics) {
    if (diag.severity !== "error") continue;
    const text = `${diag.code} ${diag.message}`;
    if (OVERFLOW.test(diag.code)) add("overflow", diag.message);
    else if (GHS.test(text)) add("ghs", diag.message);
    else if (GS1.test(diag.code)) add("gs1", diag.message);
    else if (INCO.test(text)) add("inco_font", diag.message);
  }

  for (const message of incoFontViolations(doc)) {
    add("inco_font", message);
  }

  for (const barcode of report.barcodes) {
    const gs1 = barcode.gs1_report;
    if (!gs1) continue;
    for (const error of gs1.syntax_errors) {
      add("gs1", `${barcode.layer_id}: ${error.message}`);
    }
    if (gs1.profile_result?.compliant === false) {
      add("gs1", `${barcode.layer_id}: ${gs1.profile_result.violations.join("; ") || "profile not compliant"}`);
    }
  }

  const blockers = PRECHECK_BLOCKERS.filter((blocker) => found.has(blocker));
  return { blockers, messages: blockers.flatMap((blocker) => found.get(blocker) ?? []) };
}

/**
 * Audits up to `PRECHECK_MAX_SKUS` catalog rows one after the other through
 * the Wasm worker and aggregates the clean-pass blockers. A batch larger than
 * the cap, or one cut short by `signal`, never yields a clean pass.
 */
export async function runBatchPrecheck(
  client: WasmClient,
  doc: LabelDocument,
  rows: readonly SkuRow[],
  auditOptions: AuditLabelOptions,
  options: BatchPrecheckOptions = {},
): Promise<BatchPrecheckResult> {
  const source: readonly SkuRow[] =
    rows.length > 0 ? rows : [{ index: 0, label: "Sample", data: options.sample ?? {} }];
  const batch = source.slice(0, PRECHECK_MAX_SKUS);
  const docJson = JSON.stringify(doc);
  const results: SkuPrecheckResult[] = [];

  for (const row of batch) {
    if (options.signal?.aborted) break;
    const report = await client.auditLabel(docJson, JSON.stringify(row.data), auditOptions);
    results.push({ rowIndex: row.index, label: row.label, ...classifyPrecheckReport(report, doc) });
  }

  const blockerCounts: Record<PrecheckBlocker, number> = { overflow: 0, inco_font: 0, gs1: 0, ghs: 0 };
  for (const result of results) {
    for (const blocker of result.blockers) blockerCounts[blocker] += 1;
  }
  const blockedRows = results.filter((result) => result.blockers.length > 0);
  const skippedCount = source.length - results.length;
  return {
    rows: results,
    blockedRows,
    blockerCounts,
    checkedCount: results.length,
    skippedCount,
    cleanPass: results.length > 0 && skippedCount === 0 && blockedRows.length === 0,
  };
}
