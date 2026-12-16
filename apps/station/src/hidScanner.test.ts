import { renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { normalizeKeyboardWedgePayload, useGlobalHidScanner } from "./hidScanner.js";

describe("HID keyboard-wedge scanner normalization & global capture", () => {
  it("preserves clean parenthesized GS1 payloads", () => {
    expect(normalizeKeyboardWedgePayload("(01)03760123456789(10)LOT-26-441A")).toBe(
      "(01)03760123456789(10)LOT-26-441A",
    );
  });

  it("strips symbology identifiers and normalizes GS1 group separators", () => {
    expect(normalizeKeyboardWedgePayload("]C10103760123456789<GS>10LOT-26-441A")).toBe(
      "0103760123456789\x1d10LOT-26-441A",
    );
    expect(normalizeKeyboardWedgePayload("]d20103760123456789~110LOT-26-441A")).toBe(
      "0103760123456789\x1d10LOT-26-441A",
    );
  });

  it("normalizes French AZERTY unshifted number-row wedge drift", () => {
    // QWERTY scanner emitting `03760123456789` into an AZERTY OS layout
    expect(normalizeKeyboardWedgePayload(`à"è-à&é"'(-è_ç`)).toBe("03760123456789");
    // QWERTY scanner emitting `010376012345678910LOT26` into an AZERTY OS layout
    expect(normalizeKeyboardWedgePayload(`à&à"è-à&é"'(-è_ç&àLOTé-`)).toBe(
      "010376012345678910LOT26",
    );
  });

  it("captures rapid focus-free keydown bursts terminated by Enter", () => {
    const onScan = vi.fn();
    let now = 1_000;

    renderHook(() =>
      useGlobalHidScanner({
        enabled: true,
        onScan,
        maxInterKeyMs: 80,
        now: () => now,
      }),
    );

    const payload = `à"è-à&é"'(-è_ç`;
    for (const ch of payload) {
      now += 10;
      window.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
    }
    now += 10;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

    expect(onScan).toHaveBeenCalledTimes(1);
    expect(onScan).toHaveBeenCalledWith("03760123456789");
  });

  it("passes Fountain Code frames through verbatim, trailing Base45 space included", () => {
    const onScan = vi.fn();
    let now = 3_000;

    renderHook(() =>
      useGlobalHidScanner({
        enabled: true,
        onScan,
        maxInterKeyMs: 80,
        now: () => now,
      }),
    );

    const frame = "ZTKF1:08CE561D:1/3:4931:%69 VD92EX0-12 ";
    for (const ch of frame) {
      now += 5;
      window.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
    }
    now += 5;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

    expect(onScan).toHaveBeenCalledWith(frame);
  });

  it("ignores slow manual typing and keystrokes inside focused inputs", () => {
    const onScan = vi.fn();
    let now = 2_000;

    renderHook(() =>
      useGlobalHidScanner({
        enabled: true,
        onScan,
        maxInterKeyMs: 50,
        now: () => now,
      }),
    );

    // Slow typing (200ms between keys) should not register as a scanner burst
    for (const ch of "03760123456789") {
      now += 200;
      window.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
    }
    now += 200;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(onScan).not.toHaveBeenCalled();

    // Keystrokes dispatched from an <input> must not trigger global HID capture
    const input = document.createElement("input");
    document.body.appendChild(input);
    input.focus();
    for (const ch of "03760123456789") {
      now += 5;
      input.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
    }
    now += 5;
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    document.body.removeChild(input);

    expect(onScan).not.toHaveBeenCalled();
  });
});
