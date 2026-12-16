import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { SAMPLE_LABEL_DOCUMENT, type LabelAuditReport } from "@zetik/wasm-client";
import {
  auditSkuDataset,
  extractIncoFloorViolations,
  parseSkuCatalogText,
} from "./sku-dataset.js";

describe("sku-dataset CSV/JSON catalog parser & batch audit", () => {
  it("parses RFC-4180 CSV with quoted commas, escaped quotes, and CRLF", () => {
    const csv = [
      'sku,gtin,lot,ingredients',
      'SKU-001,03456789012340,LOT2026A,"Farine de ble, ""lait entier"", oeufs"',
      'SKU-002,03456789012357,LOT2026B,"Eau, sel"',
    ].join("\r\n");

    const parsed = parseSkuCatalogText(csv, "catalog.csv");
    expect(parsed.format).toBe("csv");
    expect(parsed.columns).toEqual(["sku", "gtin", "lot", "ingredients"]);
    expect(parsed.rows).toHaveLength(2);
    expect(parsed.rows[0]?.data).toEqual({
      sku: "SKU-001",
      gtin: "03456789012340",
      lot: "LOT2026A",
      ingredients: 'Farine de ble, "lait entier", oeufs',
    });
  });

  it("auto-detects European semicolon-delimited CSV exports", () => {
    const csv = "sku;net_weight_g;ingredients\nSKU-FR-1;250;Lait, oeufs\nSKU-FR-2;500;Beurre, sel";
    const parsed = parseSkuCatalogText(csv);
    expect(parsed.format).toBe("csv");
    expect(parsed.rows).toHaveLength(2);
    expect(parsed.rows[0]?.data["ingredients"]).toBe("Lait, oeufs");
  });

  it("parses JSON arrays and wrapper objects up to 250+ SKU rows", () => {
    const generated = Array.from({ length: 250 }, (_, idx) => ({
      sku: `SKU-${String(idx + 1).padStart(4, "0")}`,
      gtin: "03456789012340",
      lot: `LOT${idx + 1}`,
      ingredients: `Ingredient list for row ${idx + 1}`,
    }));

    const parsed = parseSkuCatalogText(JSON.stringify({ skus: generated }), "erp.json");
    expect(parsed.format).toBe("json");
    expect(parsed.rows).toHaveLength(250);
    expect(parsed.rows[249]?.label).toBe("SKU-0250");
  });

  it("batch-audits SKU rows via WasmClient and flags blocking errors and INCO 1.2 mm legal-floor overflows", async () => {
    const rows = parseSkuCatalogText(
      JSON.stringify([
        { sku: "OK-1", gtin: "03456789012340", lot: "L1", ingredients: "Short list" },
        {
          sku: "OVERFLOW-2",
          gtin: "03456789012340",
          lot: "L2",
          ingredients: "Very long ingredients list that overflows at 1.2 mm floor",
        },
        { sku: "OK-3", gtin: "03456789012340", lot: "L3", ingredients: "Normal list" },
      ]),
    ).rows;

    const client = createFakeWasmClient({
      overrideAuditLabel: (_doc, options): LabelAuditReport => ({
        dpi: options.dpi ?? 300,
        dot_pitch_nm: 84_667,
        page_count: 1,
        is_valid: true,
        iso_grade: "A",
        ir_validation: { profile: options.validation_profile ?? "standard", diagnostics: [] },
        render_diagnostics: [],
        barcodes: [],
      }),
    });

    // Wrap auditLabel so row 1 triggers a blocking EU INCO 1.2 mm legal floor overflow.
    const originalAudit = client.auditLabel.bind(client);
    client.auditLabel = async (docJson, dataJson = "{}", opts = {}) => {
      const data = JSON.parse(dataJson) as Record<string, unknown>;
      if (data["sku"] === "OVERFLOW-2") {
        return {
          dpi: opts.dpi ?? 300,
          dot_pitch_nm: 84_667,
          page_count: 1,
          is_valid: false,
          iso_grade: "F",
          ir_validation: {
            profile: opts.validation_profile ?? "standard",
            diagnostics: [
              {
                severity: "error",
                code: "inco_font_size_below_legal_floor",
                layer_id: "inco_text",
                path: "layers.inco_text.auto_shrink_min_um",
                message: "EU INCO 1169/2011 1.2 mm legal floor exceeded: text overflows box",
              },
            ],
          },
          render_diagnostics: [],
          barcodes: [],
        };
      }
      return originalAudit(docJson, dataJson, opts);
    };

    const results = await auditSkuDataset(client, SAMPLE_LABEL_DOCUMENT, rows, {
      dpi: 300,
      validation_profile: "standard",
    });

    expect(results).toHaveLength(3);
    expect(results[0]?.status).toBe("ok");
    expect(results[1]?.status).toBe("error");
    expect(results[1]?.hasIncoViolation).toBe(true);
    expect(results[1]?.isoGrade).toBe("F");
    expect(results[2]?.status).toBe("ok");

    const violations = extractIncoFloorViolations(results[1]?.report ?? null);
    expect(violations).toHaveLength(1);
    expect(violations[0]).toContain("1.2 mm");

    client.dispose();
  });
});
