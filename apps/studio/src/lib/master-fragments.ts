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
  width_um: number;
  height_um: number;
  layers: LabelLayer[];
}

export interface CreateMasterFragmentInput {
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

/**
 * Deterministic 128-char lowercase hex digest (SHA-512 width) for synchronous
 * browser-local Master Fragment pinning (`<id>@<commitId>`).
 */
export function computeFragmentCommitId(payload: string): string {
  // 16 independent 32-bit FNV-1a lanes -> 64 bytes -> 128 lowercase hex chars.
  let hex = "";
  for (let lane = 0; lane < 16; lane += 1) {
    let hash = (0x811c9dc5 ^ (lane * 0x9e3779b1)) >>> 0;
    for (let i = 0; i < payload.length; i += 1) {
      hash ^= payload.charCodeAt(i) + lane;
      hash = Math.imul(hash, 0x01000193) >>> 0;
    }
    hex += hash.toString(16).padStart(8, "0");
  }
  return hex;
}

function sanitizeAlias(raw: string): string {
  const cleaned = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return cleaned.length > 0 ? cleaned : "fragment";
}

function deterministicUuidFromSeed(seed: string): string {
  const hex = computeFragmentCommitId(seed);
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-7${hex.slice(13, 16)}-8${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

function buildFragmentRecord(input: {
  id: string;
  name: string;
  alias: string;
  category: MasterFragmentCategory;
  locked: boolean;
  width_um: number;
  height_um: number;
  layers: LabelLayer[];
}): MasterFragmentRecord {
  const canonicalPayload = JSON.stringify({
    ir_version: "1.0",
    id: input.id,
    width_um: input.width_um,
    height_um: input.height_um,
    layers: input.layers,
  });
  return {
    ...input,
    commitId: computeFragmentCommitId(canonicalPayload),
  };
}

/** Pre-configured industrial Master Fragments available out of the box. */
export const DEFAULT_MASTER_FRAGMENTS: readonly MasterFragmentRecord[] = [
  buildFragmentRecord({
    id: "0195f2c0-7a1b-7000-8000-00000000f001",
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
  }),
  buildFragmentRecord({
    id: "0195f2c0-7a1b-7000-8000-00000000f002",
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
  }),
  buildFragmentRecord({
    id: "0195f2c0-7a1b-7000-8000-00000000f003",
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
  }),
];

/** Authors a new reusable Master Fragment with integer-micrometer geometry and commit digest. */
export function createMasterFragment(input: CreateMasterFragmentInput): MasterFragmentRecord {
  const widthUm = Math.max(4_000, mmToUm(input.widthMm));
  const heightUm = Math.max(4_000, mmToUm(input.heightMm));
  const alias = sanitizeAlias(input.alias || input.name);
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

  const id = deterministicUuidFromSeed(`${alias}:${widthUm}:${heightUm}:${escapedText}`);
  return buildFragmentRecord({
    id,
    name: input.name.trim() || alias,
    alias,
    category: input.category ?? "custom",
    locked: input.locked ?? false,
    width_um: widthUm,
    height_um: heightUm,
    layers,
  });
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
