import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import {
  buildZetikFilename,
  parseZetikJsonPayload,
  serializeCanonicalZetikJson,
} from "./zetik-file.js";

describe("zetik-file (.zetik.json import/export)", () => {
  it("serializes a LabelDocument into canonical Zetik IR JSON without UI metadata", () => {
    const json = serializeCanonicalZetikJson(SAMPLE_LABEL_DOCUMENT);
    const parsed = JSON.parse(json) as Record<string, unknown>;

    expect(parsed["ir_version"]).toBe("1.0");
    expect(parsed["id"]).toBe(SAMPLE_LABEL_DOCUMENT.id);
    expect(Object.keys(parsed)).not.toContain("name");
    expect(Object.keys(parsed)).not.toContain("sampleData");

    // Re-parsing our own canonical output succeeds with identical structure.
    const roundTrip = parseZetikJsonPayload(json);
    expect(roundTrip.ok).toBe(true);
    if (roundTrip.ok) {
      expect(roundTrip.document).toEqual(SAMPLE_LABEL_DOCUMENT);
    }
  });

  it("accepts both raw LabelDocument JSON and { document, sampleData, name } envelope", () => {
    const rawResult = parseZetikJsonPayload(JSON.stringify(SAMPLE_LABEL_DOCUMENT));
    expect(rawResult.ok).toBe(true);
    if (rawResult.ok) {
      expect(rawResult.document.id).toBe(SAMPLE_LABEL_DOCUMENT.id);
      expect(rawResult.sampleData).toBeUndefined();
      expect(rawResult.name).toBeUndefined();
    }

    const envelopeResult = parseZetikJsonPayload(
      JSON.stringify({
        document: SAMPLE_LABEL_DOCUMENT,
        sampleData: SAMPLE_LABEL_DATA,
        name: "EU Dairy Label",
      }),
    );
    expect(envelopeResult.ok).toBe(true);
    if (envelopeResult.ok) {
      expect(envelopeResult.document.id).toBe(SAMPLE_LABEL_DOCUMENT.id);
      expect(envelopeResult.sampleData).toEqual(SAMPLE_LABEL_DATA);
      expect(envelopeResult.name).toBe("EU Dairy Label");
    }
  });

  it("rejects malformed JSON, wrong ir_version, unknown fields, and invalid canvas/layers", () => {
    const badJson = parseZetikJsonPayload("{not valid json");
    expect(badJson.ok).toBe(false);

    const wrongVersion = parseZetikJsonPayload(
      JSON.stringify({ ...SAMPLE_LABEL_DOCUMENT, ir_version: "2.0" }),
    );
    expect(wrongVersion.ok).toBe(false);

    const unknownField = parseZetikJsonPayload(
      JSON.stringify({ ...SAMPLE_LABEL_DOCUMENT, ui_only_flag: true }),
    );
    expect(unknownField.ok).toBe(false);
    if (!unknownField.ok) {
      expect(unknownField.errors.some((e) => e.includes("ui_only_flag"))).toBe(true);
    }

    const badCanvas = parseZetikJsonPayload(
      JSON.stringify({
        ...SAMPLE_LABEL_DOCUMENT,
        canvas: { ...SAMPLE_LABEL_DOCUMENT.canvas, width_um: -10 },
      }),
    );
    expect(badCanvas.ok).toBe(false);

    const badLayer = parseZetikJsonPayload(
      JSON.stringify({
        ...SAMPLE_LABEL_DOCUMENT,
        layers: [{ type: "unknown_layer", layer_id: "x" }],
      }),
    );
    expect(badLayer.ok).toBe(false);
  });

  it("builds safe .zetik.json filenames from draft names", () => {
    expect(buildZetikFilename("GS1-128 Logistics Label")).toBe("gs1-128-logistics-label.zetik.json");
    expect(buildZetikFilename("  ")).toBe("label.zetik.json");
    expect(buildZetikFilename("already.zetik.json")).toBe("already.zetik.json");
  });
});
