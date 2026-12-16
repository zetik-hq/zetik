import { describe, expect, it } from "vitest";
import { MAX_STATION_PHOTO_BYTES, buildStationKioskUrl } from "./constants.js";
import {
  formatMilligrams,
  normalizeHidScanPayload,
  validateProductPhoto,
} from "./scanner.js";

describe("USB HID scanner normalization & drift detection", () => {
  it("passes clean ASCII GS1/SKU barcodes through without flagging keyboard drift", () => {
    const result = normalizeHidScanPayload("010345678901234510LOT2026A\r\n");

    expect(result.raw).toBe("010345678901234510LOT2026A");
    expect(result.normalized).toBe("010345678901234510LOT2026A");
    expect(result.driftDetected).toBe(false);
    expect(result.driftHints).toEqual([]);
  });

  it("detects and normalizes French AZERTY top-row digit drift to ASCII digits", () => {
    // Classic French AZERTY unshifted top-row output when scanner emits US HID scancodes
    const result = normalizeHidScanPayload('&é"\'(-è_çà');

    expect(result.raw).toBe('&é"\'(-è_çà');
    expect(result.normalized).toBe("1234567890");
    expect(result.driftDetected).toBe(true);
    expect(result.driftHints.length).toBeGreaterThan(0);
  });

  it("normalizes AZERTY punctuation drift and strips GS1 ]C1 symbology prefix", () => {
    const result = normalizeHidScanPayload("]C1°&é°OF-2026");

    expect(result.normalized).toBe(")12)OF-2026");
    expect(result.symbologyPrefix).toBe("]C1");
    expect(result.driftDetected).toBe(true);
  });
});

describe("Product photo validation (Air-Gap <= 512 KiB)", () => {
  it("accepts WebP and PNG files up to 512 KiB", () => {
    expect(
      validateProductPhoto({
        name: "salmon.webp",
        type: "image/webp",
        size: MAX_STATION_PHOTO_BYTES,
      }),
    ).toEqual({ valid: true, error: null });

    expect(
      validateProductPhoto({
        name: "cheese.png",
        type: "image/png",
        size: 12_345,
      }),
    ).toEqual({ valid: true, error: null });
  });

  it("rejects files larger than 512 KiB or unsupported MIME types", () => {
    const tooLarge = validateProductPhoto({
      name: "huge.png",
      type: "image/png",
      size: MAX_STATION_PHOTO_BYTES + 1,
    });
    expect(tooLarge.valid).toBe(false);
    expect(tooLarge.error).toMatch(/512 KB/i);

    const wrongMime = validateProductPhoto({
      name: "photo.jpg",
      type: "image/jpeg",
      size: 1024,
    });
    expect(wrongMime.valid).toBe(false);
    expect(wrongMime.error).toMatch(/WebP|PNG/i);
  });
});

describe("Integer-milligram formatting & kiosk URL builder", () => {
  it("formats exact integer milligrams to kg or g without float rounding artifacts", () => {
    expect(formatMilligrams(0)).toBe("0 g");
    expect(formatMilligrams(450_000)).toBe("450.0 g");
    expect(formatMilligrams(1_250_500)).toBe("1.2505 kg");
    expect(formatMilligrams(-25_000)).toBe("-25.0 g");
  });

  it("builds a clean /station/ URL with encoded station selector", () => {
    expect(buildStationKioskUrl("station-pack-01")).toBe(
      "/station/?station=station-pack-01",
    );
    expect(buildStationKioskUrl("line A/1")).toBe("/station/?station=line%20A%2F1");
  });
});
