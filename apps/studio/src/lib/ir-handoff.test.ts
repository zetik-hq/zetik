import { describe, expect, it } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  encodeIrHandoffFragment,
} from "@zetik/wasm-client";
import {
  decodeIrHandoffHash,
  encodeIrHandoffPayload,
  extractIrHashParam,
} from "./ir-handoff.js";

describe("ir-handoff (#ir=<base64url(deflate-raw(json))>)", () => {
  it("extracts the ir parameter from URL hashes", () => {
    expect(extractIrHashParam("")).toBeNull();
    expect(extractIrHashParam("#other=123")).toBeNull();
    expect(extractIrHashParam("#ir=abc_123-XYZ")).toBe("abc_123-XYZ");
    expect(extractIrHashParam("#foo=1&ir=abc_123-XYZ&bar=2")).toBe("abc_123-XYZ");
  });

  it("decodes a raw LabelDocument produced by @zetik/wasm-client encodeIrHandoffFragment", async () => {
    const { fragment } = await encodeIrHandoffFragment(SAMPLE_LABEL_DOCUMENT);

    const result = await decodeIrHandoffHash(fragment);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.document).toEqual(SAMPLE_LABEL_DOCUMENT);
      expect(result.sampleData).toBeUndefined();
    }
  });

  it("decodes a { document, sampleData, name } envelope compressed with deflate-raw", async () => {
    const hash = await encodeIrHandoffPayload({
      document: SAMPLE_LABEL_DOCUMENT,
      sampleData: SAMPLE_LABEL_DATA,
      name: "Checker Sunrise 2027 Fix",
    });

    expect(hash.startsWith("#ir=")).toBe(true);
    const result = await decodeIrHandoffHash(hash);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.document).toEqual(SAMPLE_LABEL_DOCUMENT);
      expect(result.sampleData).toEqual(SAMPLE_LABEL_DATA);
      expect(result.name).toBe("Checker Sunrise 2027 Fix");
    }
  });

  it("rejects malformed base64url, corrupt deflate bytes, and invalid LabelDocument JSON", async () => {
    const badB64 = await decodeIrHandoffHash("#ir=***not-base64url***");
    expect(badB64.ok).toBe(false);

    const corruptDeflate = await decodeIrHandoffHash("#ir=AAAA");
    expect(corruptDeflate.ok).toBe(false);

    const { fragment: invalidDocFragment } = await encodeIrHandoffFragment(
      JSON.stringify({ ir_version: "9.9", bad: true }),
    );
    const invalidDoc = await decodeIrHandoffHash(invalidDocFragment);
    expect(invalidDoc.ok).toBe(false);
    if (!invalidDoc.ok) {
      expect(invalidDoc.error).toContain("ir_version");
    }
  });
});
