import { describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import type { Gs1AuditReport, LabelAuditReport, LabelDocument } from "@zetik/wasm-client";
import {
  PRECHECK_MAX_SKUS,
  classifyPrecheckReport,
  runBatchPrecheck,
} from "./governance-precheck.js";
import type { SkuRow } from "./sku-dataset.js";

function cleanReport(overrides: Partial<LabelAuditReport> = {}): LabelAuditReport {
  return {
    dpi: 300,
    dot_pitch_nm: 84667,
    page_count: 1,
    is_valid: true,
    iso_grade: "A",
    ir_validation: { profile: "standard", diagnostics: [] },
    render_diagnostics: [],
    barcodes: [],
    ...overrides,
  };
}

function doc(incoFontUm = 1_400): LabelDocument {
  return {
    version: "1.0",
    canvas: { width_um: 100_000, height_um: 60_000 },
    layers: [
      {
        type: "rich_text",
        layer_id: "ingredients",
        x_um: 1_000,
        y_um: 1_000,
        width_um: 80_000,
        height_um: 20_000,
        text_expr: "ingredients",
        font_size_um: incoFontUm,
        inco_formatter: { allergens: ["lait"] },
      },
    ],
  } as unknown as LabelDocument;
}

function rows(count: number): SkuRow[] {
  return Array.from({ length: count }, (_, index) => ({
    index,
    label: `SKU-${index + 1}`,
    data: { sku: `SKU-${index + 1}` },
  }));
}

describe("classifyPrecheckReport", () => {
  it("passes a clean report", () => {
    expect(classifyPrecheckReport(cleanReport(), doc()).blockers).toEqual([]);
  });

  it("blocks text overflow reported by the renderer", () => {
    const result = classifyPrecheckReport(
      cleanReport({ is_valid: false, render_error: "Text overflow at floor in layer title" }),
      doc(),
    );
    expect(result.blockers).toEqual(["overflow"]);
    expect(result.messages[0]).toContain("overflow");
  });

  it("blocks an INCO text under 1.2 mm even under the small-package profile", () => {
    expect(classifyPrecheckReport(cleanReport(), doc(1_100)).blockers).toEqual(["inco_font"]);
    expect(classifyPrecheckReport(cleanReport(), doc(1_200)).blockers).toEqual([]);
  });

  it("blocks GS1 syntax errors, non-compliant profiles and GS1 IR errors", () => {
    const gs1Report: Gs1AuditReport = {
      format: "RawElementString",
      symbology: "Gs1128",
      elements: [],
      syntax_errors: [{ kind: "check_digit", ai: "01", offset: 2, message: "bad check digit" }],
      relation_diagnostics: [],
      warnings: [],
      profile_result: null,
      auth_tag_status: null,
      optimized: null,
      digital_link: null,
    };
    const report = cleanReport({
      barcodes: [
        {
          layer_id: "bc",
          symbology: "gs1_128",
          module_dots: 3,
          actual_module_nm: 254001,
          target_module_um: 250,
          jitter_nm: 4001,
          promoted_to_ceil: false,
          quiet_zone_valid: true,
          gs1_report: gs1Report,
          iso_grade: "A",
        },
      ],
    });
    expect(classifyPrecheckReport(report, doc()).blockers).toEqual(["gs1"]);

    const irReport = cleanReport({
      ir_validation: {
        profile: "standard",
        diagnostics: [
          { severity: "error", code: "gs1_company_prefix_mismatch", path: "layers.bc", message: "prefix" },
        ],
      },
    });
    expect(classifyPrecheckReport(irReport, doc()).blockers).toEqual(["gs1"]);
  });

  it("blocks GHS/CLP errors and ignores warnings", () => {
    const report = cleanReport({
      ir_validation: {
        profile: "standard",
        diagnostics: [
          { severity: "error", code: "ghs_pictogram_missing", path: "layers.ghs01", message: "missing" },
          { severity: "warning", code: "gs1_hint", path: "layers.bc", message: "hint" },
        ],
      },
    });
    expect(classifyPrecheckReport(report, doc()).blockers).toEqual(["ghs"]);
  });
});

describe("runBatchPrecheck", () => {
  it("audits every SKU through the Wasm client and reports a clean pass", async () => {
    const client = createFakeWasmClient();
    const spy = vi.spyOn(client, "auditLabel");
    const result = await runBatchPrecheck(client, doc(), rows(3), { dpi: 203 });
    expect(spy).toHaveBeenCalledTimes(3);
    expect(spy.mock.calls[1]?.[1]).toBe(JSON.stringify({ sku: "SKU-2" }));
    expect(result.checkedCount).toBe(3);
    expect(result.cleanPass).toBe(true);
    expect(result.blockedRows).toEqual([]);
  });

  it("blocks the clean pass when one SKU overflows", async () => {
    const client = createFakeWasmClient({
      overrideAuditLabel: () => cleanReport(),
    });
    let call = 0;
    vi.spyOn(client, "auditLabel").mockImplementation(async () => {
      call += 1;
      return call === 2 ? cleanReport({ is_valid: false, render_error: "text overflows its box" }) : cleanReport();
    });
    const result = await runBatchPrecheck(client, doc(), rows(3), {});
    expect(result.cleanPass).toBe(false);
    expect(result.blockedRows.map((row) => row.label)).toEqual(["SKU-2"]);
    expect(result.blockerCounts.overflow).toBe(1);
  });

  it(`checks at most ${PRECHECK_MAX_SKUS} SKUs and refuses a clean pass on a larger batch`, async () => {
    const client = createFakeWasmClient();
    const spy = vi.spyOn(client, "auditLabel");
    const result = await runBatchPrecheck(client, doc(), rows(PRECHECK_MAX_SKUS + 5), {});
    expect(spy).toHaveBeenCalledTimes(PRECHECK_MAX_SKUS);
    expect(result.checkedCount).toBe(PRECHECK_MAX_SKUS);
    expect(result.skippedCount).toBe(5);
    expect(result.cleanPass).toBe(false);
  });

  it("audits the sample record when the catalog is empty", async () => {
    const client = createFakeWasmClient();
    const spy = vi.spyOn(client, "auditLabel");
    const result = await runBatchPrecheck(client, doc(1_000), [], {}, { sample: { sku: "X" } });
    expect(spy).toHaveBeenCalledTimes(1);
    expect(result.checkedCount).toBe(1);
    expect(result.blockerCounts.inco_font).toBe(1);
    expect(result.cleanPass).toBe(false);
  });

  it("stops when the signal aborts and never reports a clean pass", async () => {
    const client = createFakeWasmClient();
    const controller = new AbortController();
    vi.spyOn(client, "auditLabel").mockImplementation(async () => {
      controller.abort();
      return cleanReport();
    });
    const result = await runBatchPrecheck(client, doc(), rows(4), {}, { signal: controller.signal });
    expect(result.checkedCount).toBe(1);
    expect(result.cleanPass).toBe(false);
  });
});
