import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  DEMO_SIGNATURE_MEANINGS,
  PHARMA_BASELINE_DOCUMENT,
  PHARMA_REVISED_DOCUMENT,
  PHARMA_SAMPLE_DATA,
  computeSha512Hex,
  flipOneBitInHex,
  signPharmaApproval,
  tamperDemoApprovalSeal,
  verifyPharmaApproval,
} from "./four-eyes-scenario.js";

describe("Four-Eyes 21 CFR Part 11 pharma fixtures and PQC seal helpers", () => {
  it("provides distinct baseline and revised pharmaceutical LabelDocuments with real structural diffs", async () => {
    const client = createFakeWasmClient();
    const beforeJson = JSON.stringify(PHARMA_BASELINE_DOCUMENT);
    const afterJson = JSON.stringify(PHARMA_REVISED_DOCUMENT);

    expect(beforeJson).not.toBe(afterJson);
    const diff = await client.structuralDiff(beforeJson, afterJson);
    expect(diff.length).toBeGreaterThan(0);

    // Both revisions must render cleanly with the sample pharma ERP data.
    const dataJson = JSON.stringify(PHARMA_SAMPLE_DATA);
    const beforeFrame = await client.renderPreview(beforeJson, dataJson, { dpi: 300 });
    const afterFrame = await client.renderPreview(afterJson, dataJson, { dpi: 300 });
    expect(beforeFrame.widthDots).toBeGreaterThan(0);
    expect(afterFrame.widthDots).toBeGreaterThan(0);
    client.dispose();
  });

  it("computes standard NIST SHA-512 hex digest via Web Crypto API", async () => {
    // Known NIST FIPS 180-4 test vector for "abc"
    const abcDigest = await computeSha512Hex("abc");
    expect(abcDigest).toBe(
      "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a" +
        "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
    );
  });

  it("flips exactly 1 bit at the targeted byte index in a hex string", () => {
    const original = "0100ff10";
    const flippedByte1 = flipOneBitInHex(original, 1);
    expect(flippedByte1).toBe("0101ff10");
    expect(flippedByte1.length).toBe(original.length);

    const flippedByte2 = flipOneBitInHex(original, 2);
    expect(flippedByte2).toBe("0100fe10");
  });

  it("signs an ephemeral Ed25519 + ML-DSA-65 approval and proves intact pass vs 1-bit tamper rejection", async () => {
    const client = createFakeWasmClient();
    expect(DEMO_SIGNATURE_MEANINGS).toEqual([
      "APPROVED_FOR_PRODUCTION",
      "REJECTED_QA",
      "RETIRED_OBSOLETE",
    ]);

    const signed = await signPharmaApproval(client, {
      revisedDocJson: JSON.stringify(PHARMA_REVISED_DOCUMENT),
      reviewerId: "qa-lead.claire.moreau@pharma.example",
      signatureMeaning: "APPROVED_FOR_PRODUCTION",
      regulatoryReason: "CAPA-2026-0412: Updated cold-chain storage ceiling to 2-8 C",
      signedAtIso: "2026-04-01T14:30:00Z",
    });

    expect(signed.revisionSha512).toMatch(/^[0-9a-f]{128}$/);
    expect(signed.seal.suite).toBe("Ed25519+ML-DSA-65");
    expect(signed.seal.domain).toBe("zetik.v1.sig.template-approval");
    expect(signed.seal.ephemeral_demo).toBe(true);
    expect(signed.seal.composite_sig_bytes).toBe(3374);
    expect(signed.seal.signed_message_digest).toMatch(/^[0-9a-f]{128}$/);
    expect(signed.seal.verification_status).toBe(true);
    expect(signed.publicKeyFingerprint.length).toBeGreaterThan(16);

    // Intact signature verifies true.
    const intact = await verifyPharmaApproval(client, signed.seal, "intact");
    expect(intact.verification.valid).toBe(true);
    expect(intact.verification.ephemeral_demo).toBe(true);

    // 1-bit tamper in classical Ed25519 segment (byte 1) -> rejected.
    const tamperedEd = tamperDemoApprovalSeal(signed.seal, "ed25519");
    expect(tamperedEd.signature_hex).not.toBe(signed.seal.signature_hex);
    expect(tamperedEd.signature_hex.slice(0, 2)).toBe("01");
    const edCheck = await verifyPharmaApproval(client, signed.seal, "ed25519");
    expect(edCheck.verification.valid).toBe(false);

    // 1-bit tamper in post-quantum ML-DSA-65 segment (byte 65) -> rejected.
    const tamperedPq = tamperDemoApprovalSeal(signed.seal, "ml_dsa_65");
    expect(tamperedPq.signature_hex.slice(0, 130)).toBe(signed.seal.signature_hex.slice(0, 130));
    const pqCheck = await verifyPharmaApproval(client, signed.seal, "ml_dsa_65");
    expect(pqCheck.verification.valid).toBe(false);

    // Payload tamper -> rejected.
    const payloadCheck = await verifyPharmaApproval(client, signed.seal, "payload");
    expect(payloadCheck.verification.valid).toBe(false);

    client.dispose();
  });
});
