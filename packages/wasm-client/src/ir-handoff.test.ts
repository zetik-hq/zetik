import { describe, expect, it } from "vitest";
import {
  IR_HANDOFF_PREFIX,
  MAX_HANDOFF_FRAGMENT_LENGTH,
  buildStudioHandoffUrl,
  decodeIrHandoffEnvelope,
  decodeIrHandoffFragment,
  encodeIrHandoffFragment,
  extractIrHashParam,
} from "./ir-handoff.js";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "./sample.js";
import type { LabelDocument } from "./types.js";

describe("IR #ir= URL fragment handoff codec", () => {
  it("round-trips a LabelDocument through deflate-raw + base64url", async () => {
    const encoded = await encodeIrHandoffFragment(SAMPLE_LABEL_DOCUMENT);

    expect(encoded.fragment.startsWith(IR_HANDOFF_PREFIX)).toBe(true);
    expect(encoded.exceedsLimit).toBe(false);
    expect(encoded.length).toBe(encoded.fragment.length);

    const payload = encoded.fragment.slice(IR_HANDOFF_PREFIX.length);
    // Base64url must not contain standard base64 +, /, or = padding characters.
    expect(payload).toMatch(/^[A-Za-z0-9_-]+$/);

    const decoded = await decodeIrHandoffFragment(encoded.fragment);
    expect(decoded).toEqual(SAMPLE_LABEL_DOCUMENT);
  });

  it("flags fragments exceeding the configured URL length threshold", async () => {
    const encoded = await encodeIrHandoffFragment(SAMPLE_LABEL_DOCUMENT, {
      maxFragmentLength: 40,
    });

    expect(encoded.exceedsLimit).toBe(true);
    expect(encoded.length).toBeGreaterThan(40);
    expect(MAX_HANDOFF_FRAGMENT_LENGTH).toBe(32_768);
  });

  it("builds a clean Studio URL without duplicating an existing fragment", async () => {
    const encoded = await encodeIrHandoffFragment(SAMPLE_LABEL_DOCUMENT);
    const url = buildStudioHandoffUrl("https://studio.zetik.local/#old", encoded.fragment);

    expect(url).toBe(`https://studio.zetik.local/${encoded.fragment}`);
  });

  it("rejects malformed or non-IR fragments cleanly", async () => {
    await expect(decodeIrHandoffFragment("#other=123")).rejects.toThrow(/#ir=/i);

    const invalidDocJson = JSON.stringify({ not_a_label: true });
    const badFragment = await encodeIrHandoffFragment(invalidDocJson as unknown as LabelDocument);
    await expect(decodeIrHandoffFragment(badFragment.fragment)).rejects.toThrow(/LabelDocument/i);
  });

  it("preserves { document, sampleData, name } envelopes and multi-parameter hashes", async () => {
    const encoded = await encodeIrHandoffFragment({
      document: SAMPLE_LABEL_DOCUMENT,
      sampleData: SAMPLE_LABEL_DATA,
      name: "Sunrise 2027 Checker Export",
    });

    const multiParamHash = `#source=checker&${encoded.fragment.slice(1)}&mode=edit`;
    expect(extractIrHashParam(multiParamHash)).toBe(encoded.fragment.slice(IR_HANDOFF_PREFIX.length));

    const envelope = await decodeIrHandoffEnvelope(multiParamHash);
    expect(envelope.document).toEqual(SAMPLE_LABEL_DOCUMENT);
    expect(envelope.sampleData).toEqual(SAMPLE_LABEL_DATA);
    expect(envelope.name).toBe("Sunrise 2027 Checker Export");
  });

  it("round-trips ir_version 1.1 LabelDocuments produced by zetik-migrate", async () => {
    const docV11: LabelDocument = {
      ...SAMPLE_LABEL_DOCUMENT,
      ir_version: "1.1",
    };
    const encoded = await encodeIrHandoffFragment({ document: docV11, name: "migrated-zpl" });
    const decoded = await decodeIrHandoffFragment(encoded.fragment);
    expect(decoded.ir_version).toBe("1.1");
    expect(decoded.id).toBe(docV11.id);
  });
});
