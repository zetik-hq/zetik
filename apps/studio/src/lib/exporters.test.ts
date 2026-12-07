import { describe, expect, it, vi } from "vitest";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  DEFAULT_A4_SHEET_LAYOUT,
  buildCompileOptions,
  buildExportFilename,
  compileAndDownload,
  createDefaultExportForm,
  type BinaryDownloader,
} from "./exporters.js";

describe("exporters (ZPL II, TSPL2, SBPL, DPL, PDF/A-2b)", () => {
  it("builds bounded CompileOptions for thermal printers and omits sheet_layout", () => {
    const form = createDefaultExportForm(300);
    form.target = "zpl2";
    form.copies = 3;
    form.speed = 20; // clamped to 14
    form.darkness = -50; // clamped to -30
    form.offsetXMm = 1.5;
    form.offsetYMm = -0.5;
    form.forceFullRaster = true;

    const options = buildCompileOptions(form);
    expect(options).toEqual({
      target: "zpl2",
      dpi: 300,
      copies: 3,
      speed: 14,
      darkness: -30,
      offset_x_um: 1_500,
      offset_y_um: -500,
      force_full_raster: true,
    });
    expect(options.sheet_layout).toBeUndefined();
  });

  it("includes A4 multi-up SheetLayout when pdf_a2b multi-up mode is selected", () => {
    const form = createDefaultExportForm(300);
    form.target = "pdf_a2b";
    form.pdfLayoutMode = "a4_multi_up";

    const options = buildCompileOptions(form);
    expect(options.target).toBe("pdf_a2b");
    expect(options.sheet_layout).toEqual(DEFAULT_A4_SHEET_LAYOUT);

    form.pdfLayoutMode = "single";
    expect(buildCompileOptions(form).sheet_layout).toBeUndefined();
  });

  it("compiles all 5 targets via WasmClient.compile() and passes bytes to the downloader", async () => {
    const wasmClient = createFakeWasmClient();
    const compileSpy = vi.spyOn(wasmClient, "compile");
    const downloader: BinaryDownloader = vi.fn();

    const targets = ["zpl2", "tspl2", "sbpl", "dpl", "pdf_a2b"] as const;
    for (const target of targets) {
      const form = createDefaultExportForm(203);
      form.target = target;
      if (target === "pdf_a2b") {
        form.pdfLayoutMode = "a4_multi_up";
      }

      const result = await compileAndDownload(
        wasmClient,
        SAMPLE_LABEL_DOCUMENT,
        SAMPLE_LABEL_DATA,
        "Cold Chain Palette",
        form,
        downloader,
        "2026-12-07",
      );

      expect(result.byteLength).toBeGreaterThan(0);
      expect(result.filename).toBe(
        buildExportFilename("Cold Chain Palette", target, target === "pdf_a2b"),
      );
    }

    expect(compileSpy).toHaveBeenCalledTimes(5);
    for (const call of compileSpy.mock.calls) {
      expect(call[2]?.reference_date).toBe("2026-12-07");
    }
    expect(downloader).toHaveBeenCalledTimes(5);
    wasmClient.dispose();
  });
});
