import { trimChars } from "@zetik/ui";
import type { FragmentInclusion, LabelDocument, LabelLayer } from "@zetik/wasm-client";
import { mmToUm, snapUm, translateLayer } from "./geometry.js";

export type MasterFragmentCategory = "legal" | "compliance" | "handling" | "custom";

export interface MasterFragmentRecord {
  id: string;
  commitId: string;
  name: string;
  alias: string;
  category: MasterFragmentCategory;
  locked: boolean;
  description?: string;
  width_um: number;
  height_um: number;
  layers: LabelLayer[];
  updatedAt?: number;
}

export interface CreateMasterFragmentInput {
  id?: string;
  name: string;
  alias: string;
  widthMm: number;
  heightMm: number;
  text: string;
  locked?: boolean;
  category?: MasterFragmentCategory;
  layers?: LabelLayer[];
}

export interface InsertFragmentResult {
  nextDocument: LabelDocument;
  inclusion: FragmentInclusion;
  insertedLayerIds: string[];
}

/** Builds the canonical JSON payload hashed by SHA-512 for Master Fragment commit pinning. */
export function buildCanonicalFragmentPayload(input: {
  id: string;
  width_um: number;
  height_um: number;
  layers: LabelLayer[];
}): string {
  return JSON.stringify({
    ir_version: "1.0",
    id: input.id,
    width_um: input.width_um,
    height_um: input.height_um,
    layers: input.layers,
  });
}

/**
 * Computes a real SHA-512 lowercase hex digest (128 hex chars) via Web Crypto SubtleCrypto
 * for Master Fragment commit pinning (`<id>@<commitId>`).
 */
export async function computeFragmentCommitId(payload: string): Promise<string> {
  const bytes = new TextEncoder().encode(payload);
  const digestBuffer = await globalThis.crypto.subtle.digest("SHA-512", bytes);
  return Array.from(new Uint8Array(digestBuffer), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

export function sanitizeFragmentAlias(raw: string): string {
  const cleaned = trimChars(raw.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "_"), "_");
  return cleaned.length > 0 ? cleaned : "fragment";
}

async function deterministicUuidFromSeed(seed: string): Promise<string> {
  const hex = await computeFragmentCommitId(seed);
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-7${hex.slice(13, 16)}-8${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

/** Pre-configured industrial Master Fragments available out of the box with real SHA-512 digests. */
export const DEFAULT_MASTER_FRAGMENTS: readonly MasterFragmentRecord[] = [
  {
    id: "0195f2c0-7a1b-7000-8000-00000000f001",
    commitId:
      "4b8f4afd29b39034705e173669c5120f214795960b27a8e61fbdebeda1b6808258328eb2b372655648091d50f39b94a4e0e2f9047b1948a13c92d1940a4dc936",
    name: "Legal Address Block",
    alias: "legal_address",
    category: "legal",
    locked: true,
    width_um: 60_000,
    height_um: 14_000,
    layers: [
      {
        type: "shape_box",
        layer_id: "frame",
        x_um: 0,
        y_um: 0,
        width_um: 60_000,
        height_um: 14_000,
        stroke_um: 300,
        corner_radius_um: 0,
        filled: false,
      },
      {
        type: "rich_text",
        layer_id: "address",
        x_um: 2_000,
        y_um: 2_000,
        width_um: 56_000,
        height_um: 10_000,
        font_family: "Inter",
        font_size_um: 1_800,
        text_expr: "\"ZETIK EUROPE SAS - 69007 LYON, FRANCE\"",
        align: "left",
        rotation: 0,
      },
    ],
  },
  {
    id: "0195f2c0-7a1b-7000-8000-00000000f002",
    commitId:
      "70566ecb80b05fb5daa1a280ca5124355efc0c2ee849129948cbd932b6d2cf4d7a6ddeb63d0e5ade616f0e7d1c1ce4d370ce8d692169fbe6aa2377eb930625f3",
    name: "CE / Bio / Triman Mark",
    alias: "ce_triman",
    category: "compliance",
    locked: true,
    width_um: 28_000,
    height_um: 12_000,
    layers: [
      {
        type: "shape_box",
        layer_id: "badge_box",
        x_um: 0,
        y_um: 0,
        width_um: 28_000,
        height_um: 12_000,
        stroke_um: 350,
        corner_radius_um: 1_000,
        filled: false,
      },
      {
        type: "rich_text",
        layer_id: "mark_text",
        x_um: 2_000,
        y_um: 3_000,
        width_um: 24_000,
        height_um: 6_000,
        font_family: "JetBrains Mono",
        font_size_um: 2_000,
        text_expr: "\"CE  |  TRIMAN\"",
        align: "center",
        rotation: 0,
      },
    ],
  },
  {
    id: "0195f2c0-7a1b-7000-8000-00000000f003",
    commitId:
      "ef40c3b44ceb2047b425d5c7e4b7d48e39c418f6f37e3b418bb8e8e170342be5f784c8e84bb607e3d66764d88bf9a4bad19b648b2ca344ba3b69b8bae81a5a45",
    name: "Cold-Chain Handling Block",
    alias: "handling_block",
    category: "handling",
    locked: false,
    width_um: 44_000,
    height_um: 12_000,
    layers: [
      {
        type: "shape_box",
        layer_id: "outline",
        x_um: 0,
        y_um: 0,
        width_um: 44_000,
        height_um: 12_000,
        stroke_um: 350,
        corner_radius_um: 0,
        filled: false,
      },
      {
        type: "rich_text",
        layer_id: "instruction",
        x_um: 2_000,
        y_um: 3_000,
        width_um: 40_000,
        height_um: 6_000,
        font_family: "Inter",
        font_size_um: 1_800,
        text_expr: "\"KEEP REFRIGERATED +2C / +4C\"",
        align: "center",
        rotation: 0,
      },
    ],
  },
];

/** Authors a new reusable Master Fragment with integer-micrometer geometry and real SHA-512 commit digest. */
export async function createMasterFragment(
  input: CreateMasterFragmentInput,
): Promise<MasterFragmentRecord> {
  const widthUm = Math.max(4_000, mmToUm(input.widthMm));
  const heightUm = Math.max(4_000, mmToUm(input.heightMm));
  const alias = sanitizeFragmentAlias(input.alias || input.name);
  const escapedText = JSON.stringify(input.text.trim() || input.name.trim() || "FRAGMENT");
  const layers: LabelLayer[] =
    input.layers && input.layers.length > 0
      ? structuredClone(input.layers)
      : [
          {
            type: "shape_box",
            layer_id: "frame",
            x_um: 0,
            y_um: 0,
            width_um: widthUm,
            height_um: heightUm,
            stroke_um: 300,
            corner_radius_um: 0,
            filled: false,
          },
          {
            type: "rich_text",
            layer_id: "label",
            x_um: 2_000,
            y_um: 2_000,
            width_um: Math.max(2_000, widthUm - 4_000),
            height_um: Math.max(2_000, heightUm - 4_000),
            font_family: "Inter",
            font_size_um: 1_800,
            text_expr: escapedText,
            align: "left",
            rotation: 0,
          },
        ];

  const id =
    input.id ??
    (await deterministicUuidFromSeed(`${alias}:${widthUm}:${heightUm}:${escapedText}`));
  const canonicalPayload = buildCanonicalFragmentPayload({
    id,
    width_um: widthUm,
    height_um: heightUm,
    layers,
  });
  const commitId = await computeFragmentCommitId(canonicalPayload);

  return {
    id,
    commitId,
    name: input.name.trim() || alias,
    alias,
    category: input.category ?? "custom",
    locked: input.locked ?? false,
    width_um: widthUm,
    height_um: heightUm,
    layers,
    updatedAt: Date.now(),
  };
}

function nextUniqueAlias(baseAlias: string, existingAliases: ReadonlySet<string>): string {
  if (!existingAliases.has(baseAlias)) {
    return baseAlias;
  }
  let suffix = 2;
  while (existingAliases.has(`${baseAlias}_${suffix}`)) {
    suffix += 1;
  }
  return `${baseAlias}_${suffix}`;
}

/**
 * Inserts a Master Fragment into a LabelDocument preserving Zetik IR `FragmentInclusion`
 * and materializing `<alias>/<layer_id>` layers at relative integer-micrometer offsets.
 */
export function insertFragmentIntoDocument(
  document: LabelDocument,
  fragment: MasterFragmentRecord,
  positionUm?: { x_um: number; y_um: number },
): InsertFragmentResult {
  const existingFragments = document.fragments ?? [];
  const existingAliases = new Set(existingFragments.map((f) => f.alias));
  const alias = nextUniqueAlias(fragment.alias, existingAliases);

  const maxX = Math.max(0, document.canvas.width_um - fragment.width_um);
  const maxY = Math.max(0, document.canvas.height_um - fragment.height_um);
  const rawX = positionUm ? positionUm.x_um : 4_000 + existingFragments.length * 2_000;
  const rawY = positionUm ? positionUm.y_um : 4_000 + existingFragments.length * 2_000;
  const xUm = Math.max(0, Math.min(maxX, snapUm(rawX, 1_000)));
  const yUm = Math.max(0, Math.min(maxY, snapUm(rawY, 1_000)));

  const inclusion: FragmentInclusion = {
    fragment: `${fragment.id}@${fragment.commitId}`,
    alias,
    x_um: xUm,
    y_um: yUm,
  };

  const materializedLayers: LabelLayer[] = fragment.layers.map((layer) => {
    const translated = translateLayer(structuredClone(layer), xUm, yUm);
    translated.layer_id = `${alias}/${layer.layer_id}`;
    return translated;
  });

  const nextDocument: LabelDocument = {
    ...structuredClone(document),
    fragments: [...structuredClone(existingFragments), inclusion],
    layers: [...structuredClone(document.layers), ...materializedLayers],
  };

  return {
    nextDocument,
    inclusion,
    insertedLayerIds: materializedLayers.map((l) => l.layer_id),
  };
}
