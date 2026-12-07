import { describe, expect, it, vi } from "vitest";
import { SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { parseCheckerInput } from "./input-parser.js";
import { runReadinessAudit } from "./audit-engine.js";

const FIXED_REFERENCE_DATE = "2026-12-07";

describe("runReadinessAudit", () => {
  it("runs all 5 diagnostic pillars across 203, 300, and 600 DPI for a valid GS1 HRI", async () => {
    const client = createFakeWasmClient();
    const auditLabelSpy = vi.spyOn(client, "auditLabel");
    const parsed = parseCheckerInput("(01)03456789012340(10)LOT2026A(21)SN998877");

    const result = await runReadinessAudit(client, parsed, FIXED_REFERENCE_DATE);

    expect(auditLabelSpy).toHaveBeenCalledWith(
      expect.any(String),
      expect.any(String),
      expect.objectContaining({ reference_date: FIXED_REFERENCE_DATE }),
    );
    expect(result.gs1Report).not.toBeNull();
    expect(result.gs1Report?.syntax_errors).toHaveLength(0);
    expect(result.gs1Report?.elements.map((e) => e.ai)).toEqual(["01", "10", "21"]);

    expect(result.multiDpi.map((entry) => entry.dpi)).toEqual([203, 300, 600]);
    expect(result.multiDpi[0]?.preview?.widthDots).toBeGreaterThan(0);
    expect(result.multiDpi[1]?.audit.dpi).toBe(300);

    expect(result.sunrise2027.digitalLinkUri).toContain("https://id.gs1.org/01/03456789012340");
    expect(result.sunrise2027.dataMatrixPreview).not.toBeNull();
    expect(result.sunrise2027.digitalLinkQrPreview).not.toBeNull();

    expect(result.regulatory.batteryPassport.compliant).toBe(true);
    expect(result.regulatory.inco1169.hasIncoLayers).toBe(false);

    client.dispose();
  });

  it("flags EU INCO 1169/2011 1.2 mm legal font-floor violations on Zetik IR documents", async () => {
    const client = createFakeWasmClient();
    const invalidDoc = structuredClone(SAMPLE_LABEL_DOCUMENT);
    const incoLayer = invalidDoc.layers.find((l) => l.type === "rich_text");
    if (incoLayer && incoLayer.type === "rich_text") {
      incoLayer.font_size_um = 950;
    }

    const parsed = parseCheckerInput(JSON.stringify(invalidDoc), "inco-fail.zetik.json");
    const result = await runReadinessAudit(client, parsed, FIXED_REFERENCE_DATE);

    expect(result.regulatory.inco1169.hasIncoLayers).toBe(true);
    expect(result.regulatory.inco1169.compliant).toBe(false);
    expect(result.regulatory.inco1169.violations.length).toBeGreaterThan(0);

    client.dispose();
  });

  it("flags invalid Modulo-10 check digits and missing Battery DPP serial numbers", async () => {
    const client = createFakeWasmClient();
    // 03456789012349 has invalid check digit (expected 0).
    const parsed = parseCheckerInput("(01)03456789012349(10)LOT2026A");

    const result = await runReadinessAudit(client, parsed, FIXED_REFERENCE_DATE);

    expect(result.gs1Report?.syntax_errors.length).toBeGreaterThan(0);
    expect(result.regulatory.batteryPassport.compliant).toBe(false);

    client.dispose();
  });
});
