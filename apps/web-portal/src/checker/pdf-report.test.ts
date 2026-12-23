import { describe, expect, it } from "vitest";
import { PDFDocument } from "pdf-lib";
import type { Locale } from "@zetik/ui";
import type { DecodedSymbol } from "@zetik/wasm-client/decode";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { flatten, readDrawnTexts } from "../shared/testing-pdf.js";
import { symbolToCheckerInput } from "./decoded-symbol.js";
import { parseCheckerInput, type ParsedCheckerInput } from "./input-parser.js";
import { runReadinessAudit } from "./audit-engine.js";
import { generateAuditReportPdf } from "./pdf-report.js";

const PRINTABLE_RIGHT = 595.28 - 40;

async function renderReport(parsed: ParsedCheckerInput, locale: Locale) {
  const client = createFakeWasmClient();
  const bytes = await generateAuditReportPdf(await runReadinessAudit(client, parsed), locale);
  client.dispose();
  const runs = await readDrawnTexts(bytes);
  return { runs, text: flatten(runs.map((run) => run.text).join(" ")) };
}

function decoded(symbology: DecodedSymbol["symbology"], payload: string): ParsedCheckerInput {
  return symbolToCheckerInput({ symbology, payload, bounds: null }, "carton.png");
}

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

  it("states what the image of a label does not establish, as the page does", async () => {
    const { runs, text } = await renderReport(decoded("upc_a", "036000291452"), "en");
    expect(text).toContain("Barcode read in the image: UPC-A / EAN-13 (0...)");
    expect(text).toContain("An image cannot tell them apart.");
    expect(text).toContain("It is audited as AI (01) with the 14-digit form of that GTIN.");
    expect(text).toContain("It does not measure the print quality of the photographed label.");

    // The longest header leaves room for the previews, the last section and the footer.
    expect(text).toContain("GS1 DataMatrix");
    const section4 = runs.find((run) => run.text.startsWith("4. "));
    const footer = runs.find((run) => run.text.startsWith("Generated 100%"));
    expect(section4?.y).toBeGreaterThan((footer?.y ?? Infinity) + 40);
    for (const run of runs) {
      expect(run.right).toBeLessThanOrEqual(PRINTABLE_RIGHT);
    }
  });

  it("states the limits of an image audit in accented French", async () => {
    const { text } = await renderReport(decoded("data_matrix", "0109506000134352"), "fr");
    expect(text).toContain("Code-barres lu dans l'image : Data Matrix");
    expect(text).toContain("Aucun marqueur FNC1 de GS1 n'a été lu dans ce symbole");
    expect(text).toContain("Il ne mesure pas la qualité d'impression de l'étiquette photographiée.");
  });

  it("adds no image limits to the report of a typed payload", async () => {
    const { text } = await renderReport(parseCheckerInput("(01)03456789012340"), "en");
    expect(text).not.toContain("Barcode read in the image");
    expect(text).not.toContain("photographed label");
  });

  it("states how a typed retail number was read, in EN and FR", async () => {
    const parsed = parseCheckerInput("5901234123457");
    const en = await renderReport(parsed, "en");
    expect(en.text).toContain("Detected input format: GTIN");
    expect(en.text).toContain("read as a GTIN (EAN-8, UPC-A or EAN-13)");
    expect(en.text).toContain("such as (17)271231");
    const fr = await renderReport(parsed, "fr");
    expect(fr.text).toContain("lu comme un GTIN (EAN-8, UPC-A ou EAN-13)");
    expect(fr.text).toContain("par exemple (17)271231");

    const elementString = await renderReport(parseCheckerInput("(01)05901234123457"), "en");
    expect(elementString.text).not.toContain("read as a GTIN");
  });

  it("writes the French report with its accents", async () => {
    const { text } = await renderReport(parseCheckerInput("(01)03456789012340"), "fr");
    for (const label of [
      "Vérification 100 % locale dans le navigateur (0 octet transmis sur le réseau)",
      "1. Syntaxe GS1, clé Modulo-10 et séparateur FNC1 (0x1D)",
      "4. Pré-contrôles réglementaires (Passeport Batterie UE & INCO 1169/2011)",
      "Format d'entrée détecté : HRI",
      "Chaîne GS1 canonique avec FNC1 :",
      "Passeport Numérique Batterie UE (fév. 2027) :",
      "UE INCO 1169/2011 (14 allergènes & plancher 1,2 mm)",
      "Généré 100 % localement dans votre navigateur",
    ]) {
      expect(text).toContain(label);
    }
  });

  it.each([
    { locale: "en", pass: "Status: PASS", sunrise: "Not ready for 2D" },
    { locale: "fr", pass: "Status: CONFORME", sunrise: "Non prêt pour le 2D" },
  ] as const)(
    "passes the syntax of a valid EAN-13 and gives the Sunrise 2027 reason ($locale)",
    async ({ locale, pass, sunrise }) => {
      const { runs, text } = await renderReport(decoded("ean13", "5901234123457"), locale);
      expect(text).toContain(pass);
      expect(text).toContain(sunrise);
      expect(text).toContain("Sunrise 2027 requires an uncompressed HTTPS GS1 Digital Link URI");
      for (const run of runs) {
        expect(run.right).toBeLessThanOrEqual(PRINTABLE_RIGHT);
      }
    },
  );

  it("reports a GS1 Digital Link as ready for 2D", async () => {
    const parsed = parseCheckerInput("https://id.gs1.org/01/03456789012340/10/LOT2026A");
    const { text } = await renderReport(parsed, "en");
    expect(text).toContain("Ready for 2D");
    expect(text).not.toContain("Not ready for 2D");
  });

  it("says in accented French that the input holds no GS1 data", async () => {
    const { text } = await renderReport(decoded("qr_code", "https://example.com/"), "fr");
    expect(text).toContain("Aucune chaîne GS1 détectée dans l'entrée.");
  });
});
