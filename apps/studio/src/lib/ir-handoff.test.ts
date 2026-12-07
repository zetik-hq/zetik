import { deflateRawSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import {
  decodeIrHandoffHash,
  encodeIrHandoffPayload,
  extractIrHashParam,
} from "./ir-handoff.js";

function toBase64UrlNode(bytes: Uint8Array): string {
  return Buffer.from(bytes)
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/g, "");
}

describe("ir-handoff (#ir=<base64url(deflate-raw(json))>)", () => {
  it("extracts the ir parameter from URL hashes", () => {
    expect(extractIrHashParam("")).toBeNull();
    expect(extractIrHashParam("#other=123")).toBeNull();
    expect(extractIrHashParam("#ir=abc_123-XYZ")).toBe("abc_123-XYZ");
    expect(extractIrHashParam("#foo=1&ir=abc_123-XYZ&bar=2")).toBe("abc_123-XYZ");
  });

  it("decodes a raw LabelDocument compressed independently with RFC 1951 deflate-raw", async () => {
    const deflated = deflateRawSync(Buffer.from(JSON.stringify(SAMPLE_LABEL_DOCUMENT), "utf8"));
    const hash = `#ir=${toBase64UrlNode(deflated)}`;

    const result = await decodeIrHandoffHash(hash);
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

    const invalidDocDeflated = deflateRawSync(
      Buffer.from(JSON.stringify({ ir_version: "9.9", bad: true }), "utf8"),
    );
    const invalidDoc = await decodeIrHandoffHash(`#ir=${toBase64UrlNode(invalidDocDeflated)}`);
    expect(invalidDoc.ok).toBe(false);
    if (!invalidDoc.ok) {
      expect(invalidDoc.error).toContain("ir_version");
    }
  });
});
