import { describe, expect, it } from "vitest";
import {
  DEFAULT_SICS_TIMING,
  buildStationParcelDocument,
  createInitialSicsScaleState,
  evaluateMatchAndVerify,
  formatSicsFrame,
  setScaleAutoPrint,
  setScaleWeight,
  tickSicsScale,
  triggerManualPrint,
} from "./sics-scale.js";

describe("SICS virtual scale deterministic state machine", () => {
  it("transitions IDLE -> UNSTABLE -> STABILIZING -> STABLE -> AUTO_PRINTED on injectable clock ticks", () => {
    let state = createInitialSicsScaleState();
    expect(state.phase).toBe("IDLE");
    expect(state.printCount).toBe(0);
    expect(state.lastPrintedJob).toBeNull();
    expect(formatSicsFrame(state.phase, state.weightGrams)).toBe("S S    0.000 kg");

    // Place a 1,450 g parcel on the scale at t = 1000 ms.
    state = setScaleWeight(state, 1450, 1000);
    expect(state.phase).toBe("UNSTABLE");
    expect(state.weightGrams).toBe(1450);
    expect(state.changedAtMs).toBe(1000);
    expect(formatSicsFrame(state.phase, state.weightGrams)).toBe("S D    1.450 kg");

    // Before UNSTABLE delay completes -> remains UNSTABLE.
    state = tickSicsScale(state, 1000 + DEFAULT_SICS_TIMING.unstableMs - 1);
    expect(state.phase).toBe("UNSTABLE");

    // At UNSTABLE delay -> enters STABILIZING.
    state = tickSicsScale(state, 1000 + DEFAULT_SICS_TIMING.unstableMs);
    expect(state.phase).toBe("STABILIZING");

    // At STABLE delay -> enters STABLE.
    state = tickSicsScale(state, 1000 + DEFAULT_SICS_TIMING.stabilizeMs);
    expect(state.phase).toBe("STABLE");
    expect(state.stableSinceMs).toBe(1000 + DEFAULT_SICS_TIMING.stabilizeMs);
    expect(state.printCount).toBe(0);
    expect(formatSicsFrame(state.phase, state.weightGrams)).toBe("S S    1.450 kg");

    // At AUTO_PRINTED delay -> triggers Auto-Print and increments session ledger once.
    state = tickSicsScale(state, 1000 + DEFAULT_SICS_TIMING.autoPrintMs);
    expect(state.phase).toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(1);
    expect(state.lastPrintedJob).not.toBeNull();
    expect(state.lastPrintedJob?.jobNumber).toBe(1);
    expect(state.lastPrintedJob?.weightGrams).toBe(1450);
    expect(state.lastPrintedJob?.expectedBarcode).toBe("(01)03456789012340(3103)001450(10)LOT26441");
    expect(state.lastPrintedJob?.printedAtMs).toBe(1000 + DEFAULT_SICS_TIMING.autoPrintMs);

    // Subsequent ticks do not double-print the same settled parcel.
    state = tickSicsScale(state, 1000 + DEFAULT_SICS_TIMING.autoPrintMs + 5000);
    expect(state.phase).toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(1);
  });

  it("cancels stabilization when re-disturbed before STABLE and restarts the clock", () => {
    let state = createInitialSicsScaleState();
    state = setScaleWeight(state, 2000, 100);
    state = tickSicsScale(state, 100 + DEFAULT_SICS_TIMING.unstableMs);
    expect(state.phase).toBe("STABILIZING");

    // Operator nudges the parcel at t = 600 ms -> cancels stabilization back to UNSTABLE.
    state = setScaleWeight(state, 2150, 600);
    expect(state.phase).toBe("UNSTABLE");
    expect(state.changedAtMs).toBe(600);
    expect(state.stableSinceMs).toBeNull();

    // Old stabilization deadline (100 + stabilizeMs) must NOT stabilize the new reading.
    state = tickSicsScale(state, 100 + DEFAULT_SICS_TIMING.stabilizeMs);
    expect(state.phase).not.toBe("STABLE");
    expect(state.phase).not.toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(0);

    // Reaching the new auto-print deadline prints the updated 2150 g weight.
    state = tickSicsScale(state, 600 + DEFAULT_SICS_TIMING.autoPrintMs);
    expect(state.phase).toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(1);
    expect(state.lastPrintedJob?.weightGrams).toBe(2150);
  });

  it("returns to IDLE when weight is removed to 0 g and preserves session print count", () => {
    let state = createInitialSicsScaleState();
    state = setScaleWeight(state, 800, 0);
    state = tickSicsScale(state, DEFAULT_SICS_TIMING.autoPrintMs);
    expect(state.phase).toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(1);

    state = setScaleWeight(state, 0, 2000);
    expect(state.phase).toBe("IDLE");
    expect(state.weightGrams).toBe(0);
    expect(state.printCount).toBe(1);
    expect(state.lastPrintedJob?.jobNumber).toBe(1);
  });

  it("holds at STABLE when autoPrintEnabled is false and allows manual print", () => {
    let state = setScaleAutoPrint(createInitialSicsScaleState(), false);
    state = setScaleWeight(state, 3250, 0);
    state = tickSicsScale(state, DEFAULT_SICS_TIMING.autoPrintMs + 1000);
    expect(state.phase).toBe("STABLE");
    expect(state.printCount).toBe(0);

    state = triggerManualPrint(state, 5000);
    expect(state.phase).toBe("AUTO_PRINTED");
    expect(state.printCount).toBe(1);
    expect(state.lastPrintedJob?.weightGrams).toBe(3250);
  });

  it("evaluates Match & Verify pass/fail outcomes including USB HID symbology prefix and AZERTY drift", () => {
    const expected = "(01)03456789012340(3103)001450(10)LOT26441";

    // Exact match
    const pass = evaluateMatchAndVerify(expected, expected);
    expect(pass.status).toBe("MATCH");
    expect(pass.scannedNormalized).toBe(expected);
    expect(pass.driftDetected).toBe(false);

    // Symbology prefix `]C1` stripped by @zetik/ui normalizeHidScanPayload
    const withPrefix = evaluateMatchAndVerify(expected, `]C1${expected}\r\n`);
    expect(withPrefix.status).toBe("MATCH");
    expect(withPrefix.symbologyPrefix).toBe("]C1");

    // Wrong parcel barcode -> MISMATCH
    const mismatch = evaluateMatchAndVerify(
      expected,
      "(01)03456789012340(3103)009990(10)LOT99ERR",
    );
    expect(mismatch.status).toBe("MISMATCH");

    // No active printed job -> NO_ACTIVE_JOB
    const noJob = evaluateMatchAndVerify(null, expected);
    expect(noJob.status).toBe("NO_ACTIVE_JOB");
  });

  it("builds a valid 100x60 mm Zetik IR thermal parcel document for the printed job", () => {
    let state = createInitialSicsScaleState();
    state = setScaleWeight(state, 1450, 0);
    state = tickSicsScale(state, DEFAULT_SICS_TIMING.autoPrintMs);
    const job = state.lastPrintedJob;
    expect(job).not.toBeNull();
    if (!job) {
      throw new Error("Expected auto-printed job record");
    }

    const { document, data } = buildStationParcelDocument(job);
    expect(document.ir_version).toBe("1.0");
    expect(document.canvas.width_um).toBe(100_000);
    expect(document.canvas.height_um).toBe(60_000);
    const barcodeLayer = document.layers.find((l) => l.type === "barcode_1d");
    expect(barcodeLayer).toBeDefined();
    expect(data.weight_3103).toBe("001450");
    expect(data.gtin).toBe("03456789012340");
  });
});
