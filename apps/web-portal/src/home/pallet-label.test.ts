import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  DEFAULT_PALLET_DATA,
  PALLET_LABEL_DOCUMENT,
  runStudioLivePreview,
} from "./pallet-label.js";

describe("Zetik Studio Live pallet label engine", () => {
  it("defines a valid GS1-128 + Sunrise 2027 DataMatrix pallet label with GTIN, Lot, and Best-Before", () => {
    expect(PALLET_LABEL_DOCUMENT.ir_version).toBe("1.0");

    const barcode1d = PALLET_LABEL_DOCUMENT.layers.find((l) => l.type === "barcode_1d");
    const barcode2d = PALLET_LABEL_DOCUMENT.layers.find((l) => l.type === "barcode_2d");

    expect(barcode1d).toBeDefined();
    expect(barcode1d?.type === "barcode_1d" ? barcode1d.symbology : null).toBe("gs1_128");
    expect(barcode2d).toBeDefined();
    expect(barcode2d?.type === "barcode_2d" ? barcode2d.symbology : null).toBe("gs1_datamatrix");

    const ais1d =
      barcode1d?.type === "barcode_1d" ? (barcode1d.gs1_elements?.map((e) => e.ai) ?? []) : [];
    const ais2d =
      barcode2d?.type === "barcode_2d" ? (barcode2d.gs1_elements?.map((e) => e.ai) ?? []) : [];

    expect(ais1d).toEqual(["01", "10", "15"]);
    expect(ais2d).toEqual(["01", "10", "15"]);
  });

  it("renders thermal preview pixels and returns Dot-Snapping ISO Grade A across 203, 300, and 600 DPI", async () => {
    const wasmClient = createFakeWasmClient();

    for (const dpi of [203, 300, 600] as const) {
      const result = await runStudioLivePreview(
        wasmClient,
        {
          ...DEFAULT_PALLET_DATA,
          lot: "LOT2027B",
        },
        dpi,
        "2026-04-01",
      );

      expect(result.dpi).toBe(dpi);
      expect(result.audit.iso_grade).toBe("A");
      expect(result.audit.barcodes.length).toBeGreaterThanOrEqual(2);
      expect(result.preview).not.toBeNull();
      expect(result.preview?.widthDots ?? 0).toBeGreaterThan(0);
      expect(result.preview?.heightDots ?? 0).toBeGreaterThan(0);
    }

    wasmClient.dispose();
  });
});
