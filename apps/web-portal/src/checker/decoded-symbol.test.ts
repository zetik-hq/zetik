import { describe, expect, it } from "vitest";
import type { DecodedSymbol, DecodedSymbology } from "@zetik/wasm-client/decode";
import {
  describeSymbol,
  primarySymbolIndex,
  symbolToCheckerInput,
} from "./decoded-symbol.js";

const GS = "\x1d";

function symbol(symbology: DecodedSymbology, payload: string): DecodedSymbol {
  return { symbology, payload, bounds: null };
}

describe("symbolToCheckerInput", () => {
  it("audits a GS1-128 payload with its separators and names the image", () => {
    const parsed = symbolToCheckerInput(
      symbol("gs1_128", `010950600013435210LOT42${GS}21SER7`),
      "carton.png",
    );
    expect(parsed.kind).toBe("image");
    expect(parsed.sourceName).toBe("carton.png");
    expect(parsed.gs1Payload).toBe(`010950600013435210LOT42${GS}21SER7`);
    expect(parsed.gs1FormatHint).toBe("raw");
    expect(parsed.data).toMatchObject({
      ai_01_0: "09506000134352",
      ai_10_1: "LOT42",
      ai_21_2: "SER7",
    });
  });

  it("does not read a barcode payload as a print file or an IR document", () => {
    for (const payload of ["10^XA^FDhello", "10BARCODE 1", '10{"layers":[]}']) {
      const parsed = symbolToCheckerInput(symbol("gs1_128", payload), "x.png");
      expect(parsed.kind).toBe("image");
      expect(parsed.gs1Payload).toBe(payload);
    }
  });

  // GTIN-14 values from the GS1 General Specifications: leading zeros, same check digit.
  it.each<[DecodedSymbology, string, string]>([
    ["ean13", "5901234123457", "05901234123457"],
    ["ean8", "96385074", "00000096385074"],
    ["upc_a", "036000291452", "00036000291452"],
    ["itf", "10012345678902", "10012345678902"],
    // UPC-E examples of the GS1 zero-suppression table, one per rule.
    ["upc_e", "06543217", "00065100004327"],
    ["upc_e", "01234531", "00012300000451"],
    ["upc_e", "01234543", "00012340000053"],
    ["upc_e", "01234565", "00012345000065"],
  ])("reads %s %s as GTIN %s", (symbology, payload, gtin) => {
    const parsed = symbolToCheckerInput(symbol(symbology, payload), "shelf.jpg");
    expect(parsed.gs1Payload).toBe(`01${gtin}`);
    expect(parsed.data).toMatchObject({ ai_01_0: gtin });
  });

  it("audits a QR Code as a Digital Link only when the URI carries a GS1 key", () => {
    const uri = "https://id.gs1.org/01/09506000134352/10/LOT42";
    const link = symbolToCheckerInput(symbol("qr_code", uri), "qr.png");
    expect(link.gs1Payload).toBe(uri);
    expect(link.gs1FormatHint).toBe("digital_link");
    expect(link.extractedBarcodes[0]?.symbology).toBe("gs1_digital_link_qr");

    const website = symbolToCheckerInput(symbol("qr_code", "https://example.com/2024/11"), "qr.png");
    expect(website.gs1Payload).toBeNull();
  });

  it.each<[DecodedSymbology, string, string]>([
    ["code128", "ZETIK-128-99", "code128_raw"],
    ["itf", "101234", "code128_raw"],
    ["qr_code", "https://example.com/", "qr_raw"],
    ["data_matrix", "SN 42", "datamatrix_raw"],
  ])("keeps the real content of a non-GS1 %s in the label", (symbology, payload, irSymbology) => {
    const parsed = symbolToCheckerInput(symbol(symbology, payload), "misc.png");
    expect(parsed.gs1Payload).toBeNull();
    expect(Object.values(parsed.data)).toContain(payload);
    expect(JSON.stringify(parsed.data)).not.toContain("03456789012340");
    expect(parsed.document.layers).toContainEqual(
      expect.objectContaining({ symbology: irSymbology }),
    );
  });
});

describe("primarySymbolIndex", () => {
  it("prefers GS1 carriers, then retail codes, then plain codes with GS1 content", () => {
    const website = symbol("qr_code", "https://example.com/");
    const plain = symbol("code128", "0109506000134352");
    const retail = symbol("ean13", "5901234123457");
    const gs1 = symbol("gs1_data_matrix", "0109506000134352");
    const link = symbol("qr_code", "https://id.gs1.org/01/09506000134352");
    expect(primarySymbolIndex([website, plain, retail, gs1])).toBe(3);
    expect(primarySymbolIndex([website, retail, link])).toBe(2);
    expect(primarySymbolIndex([website, plain, retail])).toBe(2);
    expect(primarySymbolIndex([website, plain])).toBe(1);
  });

  it("keeps the reading order between equal candidates", () => {
    const first = symbol("gs1_128", "0109506000134352");
    const second = symbol("gs1_data_matrix", "0109506000134352");
    expect(primarySymbolIndex([first, second])).toBe(0);
  });
});

describe("describeSymbol", () => {
  it("does not choose between UPC-A and an EAN-13 that starts with 0", () => {
    expect(describeSymbol(symbol("upc_a", "036000291452"))).toEqual({
      label: "UPC-A / EAN-13 (0…)",
      notes: ["noteUpcAOrEan13", "noteRetailGtin"],
    });
  });

  it("says that a retail barcode has no Application Identifier of its own", () => {
    expect(describeSymbol(symbol("ean8", "96385074")).notes).toEqual(["noteRetailGtin"]);
  });

  it("states what the decoder cannot tell about a QR Code with GS1 content", () => {
    expect(describeSymbol(symbol("qr_code", "0109506000134352"))).toEqual({
      label: "QR Code",
      notes: ["noteQrFnc1Unknown"],
    });
  });

  it("warns when a Code 128 or Data Matrix with GS1 content has no FNC1", () => {
    const payload = "0109506000134352";
    expect(describeSymbol(symbol("code128", payload)).notes).toEqual(["noteMissingFnc1"]);
    expect(describeSymbol(symbol("data_matrix", payload)).notes).toEqual(["noteMissingFnc1"]);
    expect(describeSymbol(symbol("gs1_128", payload)).notes).toEqual([]);
  });

  it("says that a symbol carries no GS1 data", () => {
    expect(describeSymbol(symbol("qr_code", "https://example.com/")).notes).toEqual([
      "noteNoGs1Data",
    ]);
  });
});
