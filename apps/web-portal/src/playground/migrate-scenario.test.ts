import { describe, expect, it, vi } from "vitest";
import { MAX_LEGACY_STREAM_BYTES } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  MIGRATE_PRESETS,
  MigrateInputError,
  buildPixelOverlayFrame,
  runMigrateLive,
} from "./migrate-scenario.js";

describe("Scenario 2 — Zetik Migrate Live decompilation & optical overlay", () => {
  it("exposes BarTender ZPL, NiceLabel ZPL with diagnostics, and TSPL2 built-in presets", () => {
    expect(MIGRATE_PRESETS.length).toBeGreaterThanOrEqual(3);
    const ids = MIGRATE_PRESETS.map((p) => p.id);
    expect(ids).toContain("bartender-zpl-shipping");
    expect(ids).toContain("nicelabel-zpl-variables");
    expect(ids).toContain("tspl2-industrial");

    for (const preset of MIGRATE_PRESETS) {
      expect(preset.stream.trim().length).toBeGreaterThan(20);
    }
  });

  it("decompiles BarTender ZPL, NiceLabel ZPL (variables + skipped command), and TSPL2 presets", async () => {
    const client = createFakeWasmClient();

    const bartender = MIGRATE_PRESETS.find((p) => p.id === "bartender-zpl-shipping");
    if (!bartender) {
      throw new Error("Expected bartender-zpl-shipping preset");
    }
    const zplResult = await runMigrateLive(client, bartender.stream, { dpi: 203 });
    expect(zplResult.report.detected_language).toBe("zpl");
    expect(zplResult.report.verdict?.outcome).toBe("equivalent");
    expect(zplResult.reconstructedDocument.layers.length).toBeGreaterThan(0);
    expect(zplResult.referenceFrame.widthDots).toBeGreaterThan(0);
    expect(zplResult.reconstructedFrame.widthDots).toBeGreaterThan(0);
    expect(zplResult.overlayFrame.widthDots).toBe(zplResult.referenceFrame.widthDots);

    const nicelabel = MIGRATE_PRESETS.find((p) => p.id === "nicelabel-zpl-variables");
    if (!nicelabel) {
      throw new Error("Expected nicelabel-zpl-variables preset");
    }
    const diagResult = await runMigrateLive(client, nicelabel.stream, { dpi: 203 });
    expect(diagResult.report.detected_language).toBe("zpl");
    expect(diagResult.report.variables.length).toBeGreaterThan(0);
    expect(diagResult.report.skipped_commands.length).toBeGreaterThan(0);
    expect(diagResult.report.verdict?.outcome).toBe("incomplete");

    const tspl = MIGRATE_PRESETS.find((p) => p.id === "tspl2-industrial");
    if (!tspl) {
      throw new Error("Expected tspl2-industrial preset");
    }
    const tsplResult = await runMigrateLive(client, tspl.stream, { dpi: 203 });
    expect(tsplResult.report.detected_language).toBe("tspl");
    expect(tsplResult.report.verdict?.outcome).toBe("equivalent");

    client.dispose();
  });

  it("rejects empty, malformed, and oversized (> 512 KiB) payloads gracefully", async () => {
    const client = createFakeWasmClient();
    const spy = vi.spyOn(client, "migrateLegacyStream");

    await expect(runMigrateLive(client, "   \n  ", { dpi: 203 })).rejects.toMatchObject({
      name: "MigrateInputError",
      code: "empty",
    });
    expect(spy).not.toHaveBeenCalled();

    const oversized = new Uint8Array(MAX_LEGACY_STREAM_BYTES + 1).fill(0x20);
    await expect(runMigrateLive(client, oversized, { dpi: 203 })).rejects.toMatchObject({
      name: "MigrateInputError",
      code: "too_large",
    });
    expect(spy).not.toHaveBeenCalled();

    await expect(
      runMigrateLive(client, "NOT_A_PRINTER_STREAM_12345", { dpi: 203 }),
    ).rejects.toBeInstanceOf(MigrateInputError);
    expect(spy).toHaveBeenCalledTimes(1);

    client.dispose();
  });

  it("computes pixel-by-pixel optical overlay distinguishing matching, reference-only, and reconstructed-only ink", () => {
    // 2x2 RGBA frames:
    // (0,0): both ink (0,0,0)
    // (1,0): reference ink only
    // (0,1): reconstructed ink only
    // (1,1): both paper (255,255,255)
    const ref = new Uint8ClampedArray([
      0, 0, 0, 255, 0, 0, 0, 255,
      255, 255, 255, 255, 255, 255, 255, 255,
    ]);
    const rec = new Uint8ClampedArray([
      0, 0, 0, 255, 255, 255, 255, 255,
      0, 0, 0, 255, 255, 255, 255, 255,
    ]);

    const { frame, stats } = buildPixelOverlayFrame(ref, 2, 2, rec, 2, 2);
    expect(frame.widthDots).toBe(2);
    expect(frame.heightDots).toBe(2);
    expect(stats).toEqual({
      matchingInk: 1,
      referenceOnlyInk: 1,
      reconstructedOnlyInk: 1,
    });

    // (0,0) matching ink -> dark charcoal [17, 24, 39, 255]
    expect(Array.from(frame.rgba.slice(0, 4))).toEqual([17, 24, 39, 255]);
    // (1,0) reference-only -> blue [37, 99, 235, 255]
    expect(Array.from(frame.rgba.slice(4, 8))).toEqual([37, 99, 235, 255]);
    // (0,1) reconstructed-only -> red [220, 38, 38, 255]
    expect(Array.from(frame.rgba.slice(8, 12))).toEqual([220, 38, 38, 255]);
    // (1,1) paper -> white [255, 255, 255, 255]
    expect(Array.from(frame.rgba.slice(12, 16))).toEqual([255, 255, 255, 255]);
  });
});
