import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { parseCheckerInput } from "./input-parser.js";

describe("parseCheckerInput", () => {
  it("detects parenthesized GS1 HRI and synthesizes a starter LabelDocument", () => {
    const parsed = parseCheckerInput("(01)03456789012340(10)LOT2026A(17)271231");

    expect(parsed.kind).toBe("hri");
    expect(parsed.gs1FormatHint).toBe("hri");
    expect(parsed.gs1Payload).toBe("(01)03456789012340(10)LOT2026A(17)271231");
    expect(parsed.isPartialExtraction).toBe(false);
    expect(parsed.document.ir_version).toBe("1.0");
    expect(parsed.document.layers.some((l) => l.type === "barcode_1d")).toBe(true);
  });

  it("detects raw GS1 element strings and normalizes <GS> placeholders to 0x1D", () => {
    const parsed = parseCheckerInput("010345678901234010LOT2026A<GS>17271231");

    expect(parsed.kind).toBe("raw_gs1");
    expect(parsed.gs1FormatHint).toBe("raw");
    expect(parsed.gs1Payload).toBe("010345678901234010LOT2026A\x1d17271231");
    expect(parsed.isPartialExtraction).toBe(false);
  });

  it.each([
    ["EAN-13", "5901234123457", "0105901234123457"],
    ["EAN-13 that starts like AI (400)", "4006381333931", "0104006381333931"],
    ["EAN-8", "96385074", "0100000096385074"],
    ["UPC-A", "036000291452", "0100036000291452"],
    ["EAN-13 with spaces around it", " 5901234123457\n", "0105901234123457"],
  ])("reads a typed %s as a GTIN in AI (01)", (_label, typed, payload) => {
    const parsed = parseCheckerInput(typed);

    expect(parsed.kind).toBe("gtin");
    expect(parsed.gs1FormatHint).toBe("raw");
    expect(parsed.gs1Payload).toBe(payload);
    expect(parsed.rawText).toBe(typed);
  });

  it.each([
    ["an element string in parentheses", "(96)385074", "hri"],
    ["an element string with a GTIN", "0105901234123457", "raw_gs1"],
    ["an SSCC", "00340123450000000017", "raw_gs1"],
    ["11 digits", "03600029145", "raw_gs1"],
    ["14 digits", "05901234123457", "raw_gs1"],
    ["13 characters that are not all digits", "10LOT20262027", "raw_gs1"],
  ])("does not read %s as a typed retail number", (_label, typed, kind) => {
    const parsed = parseCheckerInput(typed);

    expect(parsed.kind).toBe(kind);
    expect(parsed.gs1Payload).toBe(typed);
  });

  it("detects GS1 Digital Link URIs and synthesizes a 2D QR starter document", () => {
    const uri = "https://id.gs1.org/01/03456789012340/10/LOT2026A?17=271231";
    const parsed = parseCheckerInput(uri);

    expect(parsed.kind).toBe("digital_link");
    expect(parsed.gs1FormatHint).toBe("digital_link");
    expect(parsed.gs1Payload).toBe(uri);
    expect(parsed.document.layers.some((l) => l.type === "barcode_2d")).toBe(true);
  });

  it("parses Zetik IR .json documents directly and extracts embedded GS1 elements", () => {
    const rawJson = JSON.stringify(SAMPLE_LABEL_DOCUMENT);
    const parsed = parseCheckerInput(rawJson, "shipping.zetik.json");

    expect(parsed.kind).toBe("zetik_ir");
    expect(parsed.isPartialExtraction).toBe(false);
    expect(parsed.document.id).toBe(SAMPLE_LABEL_DOCUMENT.id);
    expect(parsed.document.layers.length).toBe(SAMPLE_LABEL_DOCUMENT.layers.length);
  });

  it("extracts barcode payloads from ZPL II files (^BC, ^BX, ^BQ, ^FD, ^FH) with partial notice", () => {
    const zpl = [
      "^XA",
      "^PW812",
      "^LL480",
      "^FO40,40^A0N,30,30^FDBarTender Legacy Label^FS",
      "^FO40,120^BY3^BCN,120,Y,N,N^FH\\^FD>;>8010345678901234010LOT2026A\\1d17271231^FS",
      "^FO520,120^BXN,6,200^FD_1010345678901234021SN9988^FS",
      "^XZ",
    ].join("\n");

    const parsed = parseCheckerInput(zpl, "bartender-export.zpl");

    expect(parsed.kind).toBe("zpl");
    expect(parsed.isPartialExtraction).toBe(true);
    expect(parsed.extractedBarcodes).toHaveLength(2);
    expect(parsed.extractedBarcodes[0]?.command).toBe("^BC");
    expect(parsed.extractedBarcodes[0]?.payload).toBe("010345678901234010LOT2026A\x1d17271231");
    expect(parsed.extractedBarcodes[1]?.command).toBe("^BX");
    expect(parsed.extractedBarcodes[1]?.symbology).toBe("gs1_datamatrix");
    expect(parsed.gs1Payload).toBe("010345678901234010LOT2026A\x1d17271231");
    expect(parsed.document.ir_version).toBe("1.0");
  });

  it("extracts barcode payloads from TSPL2 files (BARCODE, DMATRIX, QRCODE) with partial notice", () => {
    const tspl = [
      "SIZE 100 mm, 60 mm",
      "GAP 3 mm, 0 mm",
      "CLS",
      'BARCODE 40,120,"128",100,1,0,3,3,"(01)03456789012340(10)LOT2026A"',
      'QRCODE 500,120,M,5,A,0,"https://id.gs1.org/01/03456789012340"',
      "PRINT 1,1",
    ].join("\r\n");

    const parsed = parseCheckerInput(tspl, "warehouse.tspl");

    expect(parsed.kind).toBe("tspl");
    expect(parsed.isPartialExtraction).toBe(true);
    expect(parsed.extractedBarcodes).toHaveLength(2);
    expect(parsed.extractedBarcodes[0]?.command).toBe("BARCODE");
    expect(parsed.extractedBarcodes[0]?.payload).toBe("(01)03456789012340(10)LOT2026A");
    expect(parsed.extractedBarcodes[1]?.command).toBe("QRCODE");
    expect(parsed.gs1Payload).toBe("(01)03456789012340(10)LOT2026A");
    expect(parsed.document.canvas.width_um).toBe(100_000);
    expect(parsed.document.canvas.height_um).toBe(60_000);
  });

  it("reads the last complete quoted string of a TSPL2 command", () => {
    const lastPayload = (args: string) =>
      parseCheckerInput(`SIZE 100 mm, 60 mm\nBARCODE ${args}`, "label.tspl").extractedBarcodes[0]
        ?.payload;

    expect(lastPayload('40,120,"128",100,"A\\"B"')).toBe('A\\"B');
    expect(lastPayload('40,120,"128",100,"LOT2026A')).toBe("128");
    expect(lastPayload('40,120,"128",100,"LOT2026A\\"')).toBe("128");
  });

  // A quadratic scan needs far more than the test timeout for this input.
  it("reads an unterminated string with many escaped quotes in linear time", () => {
    const tspl = `SIZE 100 mm, 60 mm\nBARCODE 40,120,"128",100,"${'\\"'.repeat(150_000)}`;

    const parsed = parseCheckerInput(tspl, "label.tspl");

    expect(parsed.extractedBarcodes.map((barcode) => barcode.payload)).toEqual(["128"]);
  });
});
