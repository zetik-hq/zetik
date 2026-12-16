import type {
  AnyLabelLayer,
  LabelDocument,
  StructuralDiffEntry,
  StructuralDiffKind,
  StructuralDiffSection,
} from "@zetik/wasm-client";

/** Axis-aligned box in integer micrometers, in label coordinates. */
export interface BoundingBoxUm {
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
}

/** Regulatory meaning of one structural change (zetik-compliance `ChangeCategory`). */
export type ChangeCategory =
  | "geometry"
  | "text"
  | "formula"
  | "allergen_emphasis"
  | "gs1_binding"
  | "barcode"
  | "rfid"
  | "translation"
  | "variable"
  | "master_fragment"
  | "canvas"
  | "document"
  | "layer_structure"
  | "style";

/**
 * One classified change between two label revisions. Mirrors the Rust
 * `ComplianceChange` so the Hub REST diff and the local Studio diff render
 * through the same component.
 */
export interface ComplianceChange {
  category: ChangeCategory;
  section: StructuralDiffSection;
  kind: StructuralDiffKind;
  path: string;
  layer_id?: string;
  before?: string;
  after?: string;
  bounding_box?: BoundingBoxUm;
}

/** Returns the declared layout box of `layer`, before rotation. */
export function layerBoundingBox(layer: AnyLabelLayer): BoundingBoxUm {
  if (layer.type === "line" || layer.type === "polygon") {
    const points =
      layer.type === "line"
        ? [
            { x_um: layer.x1_um, y_um: layer.y1_um },
            { x_um: layer.x2_um, y_um: layer.y2_um },
          ]
        : layer.points;
    const pad = Math.floor((Math.max(layer.stroke_um, 0) + 1) / 2);
    const xs = points.map((p) => p.x_um);
    const ys = points.map((p) => p.y_um);
    const left = (xs.length > 0 ? Math.min(...xs) : 0) - pad;
    const top = (ys.length > 0 ? Math.min(...ys) : 0) - pad;
    const right = (xs.length > 0 ? Math.max(...xs) : 0) + pad;
    const bottom = (ys.length > 0 ? Math.max(...ys) : 0) + pad;
    return { x_um: left, y_um: top, width_um: right - left, height_um: bottom - top };
  }
  return { x_um: layer.x_um, y_um: layer.y_um, width_um: layer.width_um, height_um: layer.height_um };
}

/** Returns the smallest box enclosing both `a` and `b`. */
export function unionBoundingBox(a: BoundingBoxUm, b: BoundingBoxUm): BoundingBoxUm {
  const left = Math.min(a.x_um, b.x_um);
  const top = Math.min(a.y_um, b.y_um);
  const right = Math.max(a.x_um + a.width_um, b.x_um + b.width_um);
  const bottom = Math.max(a.y_um + a.height_um, b.y_um + b.height_um);
  return { x_um: left, y_um: top, width_um: right - left, height_um: bottom - top };
}

function keyMatches(rest: string, key: string): boolean {
  if (!rest.startsWith(key)) {
    return false;
  }
  const tail = rest.slice(key.length);
  return tail === "" || tail.startsWith(".");
}

/** Finds the layer whose id is the longest key prefix of `rest`. */
function findLayer(doc: LabelDocument, rest: string): AnyLabelLayer | undefined {
  const layers: AnyLabelLayer[] = doc.layers;
  let best: AnyLabelLayer | undefined;
  for (const layer of layers) {
    if (keyMatches(rest, layer.layer_id) && (!best || layer.layer_id.length > best.layer_id.length)) {
      best = layer;
    }
  }
  return best;
}

function layerFieldCategory(kind: StructuralDiffKind, field: string): ChangeCategory {
  if (field === "" || field === "index" || kind === "reordered") {
    return "layer_structure";
  }
  const segments = field.split(".");
  const first = segments[0] ?? field;
  const last = segments[segments.length - 1] ?? field;
  switch (first) {
    case "inco_formatter":
      return "allergen_emphasis";
    case "gs1_elements":
    case "digital_link_domain":
      return "gs1_binding";
    case "text_expr":
      return "text";
    case "data_expr":
    case "symbology":
    case "quiet_zone_modules":
    case "show_human_readable":
      return "barcode";
  }
  if (first === "columns" && last === "header") {
    return "text";
  }
  if (last.endsWith("_um") || last === "rotation") {
    return "geometry";
  }
  return "style";
}

/** One red outline to draw: the change it explains and its label region. */
export interface ChangeHighlight {
  change: ComplianceChange;
  box: BoundingBoxUm;
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** True when any `*_expr` string inside `value` reads the identifier `name`. */
function readsIdentifier(value: unknown, pattern: RegExp, key = ""): boolean {
  if (typeof value === "string") {
    return key.endsWith("_expr") && pattern.test(value);
  }
  if (Array.isArray(value)) {
    return value.some((item) => readsIdentifier(item, pattern, key));
  }
  if (value !== null && typeof value === "object") {
    return Object.entries(value).some(([k, v]) => readsIdentifier(v, pattern, k));
  }
  return false;
}

/**
 * Returns the label region to outline for each change. A layer or canvas
 * change keeps its classified box. A formula or variable change has no box of
 * its own, so it is outlined on every layer whose expressions read that name.
 * Changes that print nothing (document metadata, translations) are skipped and
 * stay listed in the delta panel only.
 */
export function highlightBoxesUm(
  changes: readonly ComplianceChange[],
  oldDoc: LabelDocument,
  newDoc: LabelDocument,
): ChangeHighlight[] {
  const highlights: ChangeHighlight[] = [];
  for (const change of changes) {
    if (change.bounding_box) {
      highlights.push({ change, box: change.bounding_box });
      continue;
    }
    if (change.section !== "computed" && change.section !== "variables") {
      continue;
    }
    const name = change.path.slice(change.section.length + 1).split(".")[0] ?? "";
    if (name === "") {
      continue;
    }
    const pattern = new RegExp(`(^|[^A-Za-z0-9_])${escapeRegExp(name)}($|[^A-Za-z0-9_])`);
    const seen = new Set<string>();
    const layers: AnyLabelLayer[] = [...newDoc.layers, ...oldDoc.layers];
    for (const layer of layers) {
      if (seen.has(layer.layer_id) || !readsIdentifier(layer, pattern)) {
        continue;
      }
      seen.add(layer.layer_id);
      highlights.push({ change, box: layerBoundingBox(layer) });
    }
  }
  return highlights;
}

const SECTION_CATEGORY:Record<Exclude<StructuralDiffSection, "layers">, ChangeCategory> = {
  fragments: "master_fragment",
  canvas: "canvas",
  computed: "formula",
  variables: "variable",
  rfid: "rfid",
  translations: "translation",
  document: "document",
};

/**
 * Classifies raw structural diff entries the way zetik-compliance
 * `compliance_diff` does: a regulatory category, the touched `layer_id` and
 * the union of the old and new layer boxes. Fragments are not resolved here,
 * so a fragment change carries no box.
 */
export function classifyStructuralDiff(
  entries: readonly StructuralDiffEntry[],
  oldDoc: LabelDocument,
  newDoc: LabelDocument,
): ComplianceChange[] {
  return entries.map((entry) => {
    const change: ComplianceChange = {
      category: "layer_structure",
      section: entry.section,
      kind: entry.kind,
      path: entry.path,
    };
    if (entry.before !== undefined) {
      change.before = entry.before;
    }
    if (entry.after !== undefined) {
      change.after = entry.after;
    }
    if (entry.section !== "layers") {
      change.category = SECTION_CATEGORY[entry.section];
      if (entry.section === "canvas") {
        change.bounding_box = unionBoundingBox(
          { x_um: 0, y_um: 0, width_um: oldDoc.canvas.width_um, height_um: oldDoc.canvas.height_um },
          { x_um: 0, y_um: 0, width_um: newDoc.canvas.width_um, height_um: newDoc.canvas.height_um },
        );
      }
      return change;
    }
    const rest = entry.path.startsWith("layers.") ? entry.path.slice("layers.".length) : entry.path;
    const oldLayer = findLayer(oldDoc, rest);
    const newLayer = findLayer(newDoc, rest);
    const layer = oldLayer ?? newLayer;
    if (!layer) {
      return change;
    }
    const field = rest.slice(layer.layer_id.length).replace(/^\./, "");
    change.category = layerFieldCategory(entry.kind, field);
    change.layer_id = layer.layer_id;
    const boxes = [oldLayer, newLayer]
      .filter((l): l is AnyLabelLayer => l !== undefined)
      .map(layerBoundingBox);
    const [firstBox, ...others] = boxes;
    if (firstBox) {
      change.bounding_box = others.reduce(unionBoundingBox, firstBox);
    }
    return change;
  });
}
