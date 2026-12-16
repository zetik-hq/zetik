import { inflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { PDFDocument, PDFName, PDFRawStream } from "pdf-lib";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  calculateTco36Months,
} from "./tco-model.js";
import { generateTcoBudgetPdf } from "./tco-pdf.js";

/** Extracts decoded PDF text strings from `Tj` hex operands in a pdf-lib generated PDF. */
async function extractPdfTextContent(bytes: Uint8Array): Promise<string> {
  const doc = await PDFDocument.load(bytes);
  const lines: string[] = [];
  for (const [, obj] of doc.context.enumerateIndirectObjects()) {
    if (obj instanceof PDFRawStream) {
      const filter = obj.dict.get(PDFName.of("Filter"));
      const raw = obj.getContents();
      const decoded =
        filter && filter.toString().includes("FlateDecode")
          ? inflateSync(raw).toString("latin1")
          : Buffer.from(raw).toString("latin1");
      for (const match of decoded.matchAll(/<([0-9A-Fa-f]+)>\s*Tj/g)) {
        const hex = match[1];
        if (hex) {
          lines.push(Buffer.from(hex, "hex").toString("latin1"));
        }
      }
    }
  }
  return lines.join("\n");
}

describe("generateTcoBudgetPdf", () => {
  it("generates a valid client-side EN Budget Executive Summary PDF reproducing inputs, assumptions, and totals", async () => {
    const sim = calculateTco36Months({
      ...SCENARIO_A_PRESET,
      referenceDate: "2026-04-01",
    });

    const pdfBytes = await generateTcoBudgetPdf(sim, "en");
    expect(pdfBytes.byteLength).toBeGreaterThan(1_000);
    expect(new TextDecoder().decode(pdfBytes.subarray(0, 5))).toBe("%PDF-");

    const loaded = await PDFDocument.load(pdfBytes);
    expect(loaded.getPageCount()).toBe(1);
    expect(loaded.getTitle()).toContain("36-Month TCO");

    const streamText = await extractPdfTextContent(pdfBytes);
    expect(streamText).toContain("2026-04-01");
    expect(streamText).toContain("15");
    expect(streamText).toContain("EUR 280");
    expect(streamText).toContain("10%");
    expect(streamText).toContain("EUR 6,840");
    expect(streamText).toContain("EUR 20,902");
    expect(streamText).toContain("EUR 14,062");
    expect(streamText).toContain("67.3%");
  });

  it("generates a localized FR PDF reproducing Scenario B, 15% annual discount, and custom assumptions", async () => {
    const sim = calculateTco36Months({
      ...SCENARIO_B_PRESET,
      tierOverride: "enterprise_890",
      annualBillingDiscount: true,
      referenceDate: "2026-05-15",
      assumptions: {
        ...DEFAULT_COMPETITOR_ASSUMPTIONS,
        perPrinterAnnualLicenseCents: 32_000,
        annualEscalationPercent: 12,
      },
    });

    const pdfBytes = await generateTcoBudgetPdf(sim, "fr");
    expect(pdfBytes.byteLength).toBeGreaterThan(1_000);
    expect(new TextDecoder().decode(pdfBytes.subarray(0, 5))).toBe("%PDF-");

    const loaded = await PDFDocument.load(pdfBytes);
    expect(loaded.getPageCount()).toBe(1);
    expect(loaded.getTitle()).toContain("Synthese Budgetaire");

    const streamText = await extractPdfTextContent(pdfBytes);
    expect(streamText).toContain("2026-05-15");
    expect(streamText).toContain("80");
    expect(streamText).toContain("320 EUR");
    expect(streamText).toContain("12 %");
    expect(streamText).toContain("15 %");
  });
});
