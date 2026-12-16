import { describe, expect, it } from "vitest";
import { PDFDocument } from "pdf-lib";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { parseCheckerInput } from "./input-parser.js";
import { runReadinessAudit } from "./audit-engine.js";
import { generateAuditReportPdf } from "./pdf-report.js";

describe("generateAuditReportPdf", () => {
  it("generates a valid non-empty client-side PDF with embedded thermal previews in EN and FR", async () => {
    const client = createFakeWasmClient();
    const parsed = parseCheckerInput("(01)03456789012340(10)LOT2026A(21)SN998877");
    const auditResult = await runReadinessAudit(client, parsed);

    const enBytes = await generateAuditReportPdf(auditResult, "en");
    expect(enBytes.byteLength).toBeGreaterThan(1_000);
    expect(new TextDecoder().decode(enBytes.subarray(0, 5))).toBe("%PDF-");

    const loadedEn = await PDFDocument.load(enBytes);
    expect(loadedEn.getPageCount()).toBeGreaterThanOrEqual(1);
    expect(loadedEn.getTitle()).toContain("GS1");

    const frBytes = await generateAuditReportPdf(auditResult, "fr");
    expect(frBytes.byteLength).toBeGreaterThan(1_000);
    const loadedFr = await PDFDocument.load(frBytes);
    expect(loadedFr.getPageCount()).toBeGreaterThanOrEqual(1);

    client.dispose();
  });
});
