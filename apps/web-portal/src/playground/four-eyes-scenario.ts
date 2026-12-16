import type {
  DemoApprovalSeal,
  DemoApprovalVerification,
  DemoApprovalVerifyRequest,
  DemoSignatureMeaning,
  LabelDocument,
  WasmClient,
} from "@zetik/wasm-client";

export const DEMO_SIGNATURE_MEANINGS: readonly DemoSignatureMeaning[] = [
  "APPROVED_FOR_PRODUCTION",
  "REJECTED_QA",
  "RETIRED_OBSOLETE",
];

/**
 * Byte offsets in the canonical `Ed25519+ML-DSA-65` composite signature wire format:
 * - byte `0`: suite_id (`0x01`)
 * - bytes `1..65`: classical Ed25519 signature (64 bytes)
 * - bytes `65..3374`: post-quantum ML-DSA-65 signature (3309 bytes)
 */
export const COMPOSITE_SIG_ED25519_OFFSET = 1;
export const COMPOSITE_SIG_ML_DSA_65_OFFSET = 65;

export type TamperCheckTarget = "intact" | "ed25519" | "ml_dsa_65" | "payload";

export interface PharmaApprovalFormInput {
  revisedDocJson: string;
  reviewerId: string;
  signatureMeaning: DemoSignatureMeaning;
  regulatoryReason: string;
  signedAtIso: string;
  seedHex?: string;
}

export interface SignedPharmaApproval {
  seal: DemoApprovalSeal;
  revisionSha512: string;
  publicKeyFingerprint: string;
}

export interface PharmaTamperCheckResult {
  target: TamperCheckTarget;
  verification: DemoApprovalVerification;
}

export const DEFAULT_PHARMA_REVIEWER_ID = "qa-lead.claire.moreau@pharma.example";
export const DEFAULT_PHARMA_REGULATORY_REASON =
  "CAPA-2026-0412: Updated cold-chain storage ceiling (2-8 C) and enlarged GS1 DataMatrix module for hospital optical scanners.";

/**
 * Sample ERP batch data rendered into both baseline (Rev 1.0) and revised (Rev 1.1)
 * pharmaceutical carton labels inside `FourEyesComparator`.
 */
export const PHARMA_SAMPLE_DATA: Readonly<Record<string, string>> = {
  drug_name: "CEFTRIAXONE 1g IV // STERILE POWDER",
  dosage_line: "RX ONLY · IV/IM USE · RECONSTITUTE BEFORE USE",
  storage_baseline: "STORE BELOW 25 C · PROTECT FROM LIGHT",
  storage_revised: "COLD CHAIN 2-8 C · DO NOT FREEZE · PROTECT FROM LIGHT",
  cold_chain_alert: "COLD CHAIN REQUIRED (2-8 C) // CAPA-2026-0412",
  gtin: "03456789012340",
  lot: "PH2604A",
  expiry: "280331",
  serial: "SN98421044",
};

/**
 * Baseline approved pharmaceutical carton label (Revision 1.0 — 80x50 mm).
 */
export const PHARMA_BASELINE_DOCUMENT: LabelDocument = {
  ir_version: "1.0",
  id: "0195f2c0-7a1b-7000-8000-000000000401",
  canvas: {
    width_um: 80_000,
    height_um: 50_000,
    corner_radius_um: 1_500,
    gap_um: 3_000,
    media_type: "thermal_transfer",
    orientation: 0,
  },
  variables: {
    drug_name: { type: "string", max_length: 80 },
    dosage_line: { type: "string", max_length: 100 },
    storage_baseline: { type: "string", max_length: 100 },
    storage_revised: { type: "string", max_length: 100 },
    cold_chain_alert: { type: "string", max_length: 100 },
    gtin: { type: "gs1_gtin14" },
    lot: { type: "string", max_length: 20 },
    expiry: { type: "string", max_length: 6 },
    serial: { type: "string", max_length: 20 },
  },
  computed: {},
  fragments: [],
  translations: {},
  layers: [
    {
      type: "shape_box",
      layer_id: "pharma_frame",
      x_um: 2_000,
      y_um: 2_000,
      width_um: 76_000,
      height_um: 46_000,
      stroke_um: 300,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "drug_title",
      x_um: 4_500,
      y_um: 4_000,
      width_um: 48_000,
      height_um: 8_000,
      font_family: "Inter",
      font_size_um: 2_400,
      auto_shrink_min_um: 1_600,
      text_expr: "drug_name",
      align: "left",
      rotation: 0,
    },
    {
      type: "rich_text",
      layer_id: "dosage_instructions",
      x_um: 4_500,
      y_um: 13_000,
      width_um: 48_000,
      height_um: 7_000,
      font_family: "Inter",
      font_size_um: 1_800,
      auto_shrink_min_um: 1_400,
      text_expr: "dosage_line",
      align: "left",
      rotation: 0,
    },
    {
      type: "rich_text",
      layer_id: "storage_warning",
      x_um: 4_500,
      y_um: 23_000,
      width_um: 48_000,
      height_um: 10_000,
      font_family: "Inter",
      font_size_um: 1_800,
      auto_shrink_min_um: 1_400,
      text_expr: "storage_baseline",
      align: "left",
      rotation: 0,
    },
    {
      type: "barcode_2d",
      layer_id: "fmd_datamatrix",
      x_um: 55_000,
      y_um: 6_000,
      width_um: 20_000,
      height_um: 20_000,
      symbology: "gs1_datamatrix",
      target_module_um: 300,
      quiet_zone_modules: 2,
      gs1_elements: [
        { ai: "01", expr: "gtin" },
        { ai: "10", expr: "lot" },
        { ai: "17", expr: "expiry" },
        { ai: "21", expr: "serial" },
      ],
      rotation: 0,
    },
  ],
};

/**
 * Revised pharmaceutical carton label submitted for Four-Eyes QA review (Revision 1.1 — 80x50 mm).
 * Introduces deliberate structural and pixel changes:
 * - Updated `storage_warning` text expression & larger font size (`2_200` um)
 * - Added boxed `cold_chain_banner` + `cold_chain_text` at bottom
 * - Upgraded `fmd_datamatrix` `target_module_um` from `300` to `375` um
 */
export const PHARMA_REVISED_DOCUMENT: LabelDocument = {
  ...PHARMA_BASELINE_DOCUMENT,
  id: "0195f2c0-7a1b-7000-8000-000000000402",
  layers: [
    {
      type: "shape_box",
      layer_id: "pharma_frame",
      x_um: 2_000,
      y_um: 2_000,
      width_um: 76_000,
      height_um: 46_000,
      stroke_um: 300,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "drug_title",
      x_um: 4_500,
      y_um: 4_000,
      width_um: 48_000,
      height_um: 8_000,
      font_family: "Inter",
      font_size_um: 2_400,
      auto_shrink_min_um: 1_600,
      text_expr: "drug_name",
      align: "left",
      rotation: 0,
    },
    {
      type: "rich_text",
      layer_id: "dosage_instructions",
      x_um: 4_500,
      y_um: 13_000,
      width_um: 48_000,
      height_um: 7_000,
      font_family: "Inter",
      font_size_um: 1_800,
      auto_shrink_min_um: 1_400,
      text_expr: "dosage_line",
      align: "left",
      rotation: 0,
    },
    {
      type: "rich_text",
      layer_id: "storage_warning",
      x_um: 4_500,
      y_um: 21_500,
      width_um: 48_000,
      height_um: 11_000,
      font_family: "Inter",
      font_size_um: 2_200,
      auto_shrink_min_um: 1_600,
      text_expr: "storage_revised",
      align: "left",
      rotation: 0,
    },
    {
      type: "barcode_2d",
      layer_id: "fmd_datamatrix",
      x_um: 54_000,
      y_um: 5_000,
      width_um: 22_000,
      height_um: 22_000,
      symbology: "gs1_datamatrix",
      target_module_um: 375,
      quiet_zone_modules: 2,
      gs1_elements: [
        { ai: "01", expr: "gtin" },
        { ai: "10", expr: "lot" },
        { ai: "17", expr: "expiry" },
        { ai: "21", expr: "serial" },
      ],
      rotation: 0,
    },
    {
      type: "shape_box",
      layer_id: "cold_chain_banner",
      x_um: 4_500,
      y_um: 35_000,
      width_um: 71_000,
      height_um: 10_000,
      stroke_um: 450,
      corner_radius_um: 0,
      filled: false,
    },
    {
      type: "rich_text",
      layer_id: "cold_chain_text",
      x_um: 6_500,
      y_um: 37_000,
      width_um: 67_000,
      height_um: 6_500,
      font_family: "Inter",
      font_size_um: 2_000,
      auto_shrink_min_um: 1_400,
      text_expr: "cold_chain_alert",
      align: "center",
      rotation: 0,
    },
  ],
};

/** Computes a lowercase 128-char SHA-512 hex digest using the browser Web Crypto API. */
export async function computeSha512Hex(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  const digestBuffer = await globalThis.crypto.subtle.digest("SHA-512", bytes);
  return Array.from(new Uint8Array(digestBuffer), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Formats a readable SHA-512 fingerprint (first 16 bytes, uppercase colon-grouped) of a hex public key. */
export async function formatPublicKeyFingerprint(publicKeyHex: string): Promise<string> {
  const digestHex = await computeSha512Hex(publicKeyHex.trim().toLowerCase());
  const groups = digestHex.slice(0, 32).toUpperCase().match(/.{1,4}/g);
  return `SHA512:${groups ? groups.join(":") : digestHex.slice(0, 32).toUpperCase()}`;
}

/**
 * Flips exactly 1 bit (XOR `bitMask`, default `0x01`) at `byteIndex` in an even-length hex string.
 */
export function flipOneBitInHex(hex: string, byteIndex: number, bitMask = 0x01): string {
  const normalized = hex.trim().toLowerCase();
  const offset = byteIndex * 2;
  if (offset < 0 || offset + 2 > normalized.length) {
    throw new RangeError(`byteIndex ${byteIndex} out of bounds for hex length ${normalized.length}`);
  }
  const currentByte = Number.parseInt(normalized.slice(offset, offset + 2), 16);
  const flippedHex = (currentByte ^ bitMask).toString(16).padStart(2, "0");
  return `${normalized.slice(0, offset)}${flippedHex}${normalized.slice(offset + 2)}`;
}

/**
 * Constructs a `DemoApprovalVerifyRequest` for either the intact seal or a targeted 1-bit tamper
 * against the classical Ed25519 bytes, the post-quantum ML-DSA-65 bytes, or the canonical payload.
 */
export function tamperDemoApprovalSeal(
  seal: DemoApprovalSeal,
  target: TamperCheckTarget,
): DemoApprovalVerifyRequest {
  switch (target) {
    case "intact":
      return {
        public_key_hex: seal.public_key_hex,
        canonical_payload: seal.canonical_payload,
        signature_hex: seal.signature_hex,
      };
    case "ed25519":
      return {
        public_key_hex: seal.public_key_hex,
        canonical_payload: seal.canonical_payload,
        signature_hex: flipOneBitInHex(seal.signature_hex, COMPOSITE_SIG_ED25519_OFFSET),
      };
    case "ml_dsa_65":
      return {
        public_key_hex: seal.public_key_hex,
        canonical_payload: seal.canonical_payload,
        signature_hex: flipOneBitInHex(seal.signature_hex, COMPOSITE_SIG_ML_DSA_65_OFFSET),
      };
    case "payload": {
      const hash = seal.payload.revision_sha512;
      const tamperedHash = flipOneBitInHex(hash, 0);
      return {
        public_key_hex: seal.public_key_hex,
        canonical_payload: seal.canonical_payload.replace(hash, tamperedHash),
        signature_hex: seal.signature_hex,
      };
    }
  }
}

/**
 * Computes the Web Crypto SHA-512 revision hash, signs the canonical 21 CFR Part 11 approval
 * payload via `WasmClient.signDemoApproval`, and derives the public key fingerprint.
 */
export async function signPharmaApproval(
  wasmClient: WasmClient,
  input: PharmaApprovalFormInput,
): Promise<SignedPharmaApproval> {
  const revisionSha512 = await computeSha512Hex(input.revisedDocJson);
  const seal = await wasmClient.signDemoApproval({
    revision_sha512: revisionSha512,
    reviewer_id: input.reviewerId.trim(),
    signature_meaning: input.signatureMeaning,
    regulatory_reason: input.regulatoryReason.trim(),
    signed_at_iso: input.signedAtIso.trim(),
    ...(input.seedHex !== undefined ? { seed_hex: input.seedHex } : {}),
  });
  const publicKeyFingerprint = await formatPublicKeyFingerprint(seal.public_key_hex);
  return {
    seal,
    revisionSha512,
    publicKeyFingerprint,
  };
}

/**
 * Verifies either the intact composite signature or a targeted 1-bit tampered copy via `WasmClient.verifyDemoApproval`.
 */
export async function verifyPharmaApproval(
  wasmClient: WasmClient,
  seal: DemoApprovalSeal,
  target: TamperCheckTarget,
): Promise<PharmaTamperCheckResult> {
  const request = tamperDemoApprovalSeal(seal, target);
  const verification = await wasmClient.verifyDemoApproval(request);
  return { target, verification };
}
