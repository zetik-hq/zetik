import { describe, expect, it } from "vitest";
import type { LabelDocument, StructuralDiffEntry } from "@zetik/wasm-client";
import { classifyStructuralDiff, highlightBoxesUm } from "./classify.js";

const canvas = {
  width_um: 50_000,
  height_um: 30_000,
  corner_radius_um: 0,
  gap_um: 3_000,
  media_type: "direct_thermal",
  orientation: 0,
} as const;

function doc(layers: unknown[], width_um = 50_000): LabelDocument {
  return {
    ir_version: "1.1",
    id: "0195f2c0-7a1b-7000-8000-000000000135",
    canvas: { ...canvas, width_um },
    layers,
  } as LabelDocument;
}

const title = {
  type: "rich_text",
  layer_id: "title",
  x_um: 1_000,
  y_um: 2_000,
  width_um: 20_000,
  height_um: 4_000,
  font_family: "Inter",
  font_size_um: 2_000,
  text_expr: '"Milk"',
};

describe("classifyStructuralDiff", () => {
  it("classifies a 100 um shift as geometry boxed by the union of both positions", () => {
    const entry: StructuralDiffEntry = {
      section: "layers",
      path: "layers.title.x_um",
      kind: "modified",
      before: "1000",
      after: "1100",
    };
    const [change] = classifyStructuralDiff([entry], doc([title]), doc([{ ...title, x_um: 1_100 }]));
    expect(change).toEqual({
      category: "geometry",
      section: "layers",
      kind: "modified",
      path: "layers.title.x_um",
      layer_id: "title",
      before: "1000",
      after: "1100",
      bounding_box: { x_um: 1_000, y_um: 2_000, width_um: 20_100, height_um: 4_000 },
    });
  });

  it("maps text, allergen emphasis, GS1, barcode, style and reorders like the Rust classifier", () => {
    const barcode = {
      type: "barcode_1d",
      layer_id: "batch/lot",
      x_um: 0,
      y_um: 10_000,
      width_um: 30_000,
      height_um: 8_000,
      symbology: "gs1_128",
      target_module_um: 330,
      quiet_zone_modules: 10,
    };
    const both = doc([title, barcode]);
    const cases: [string, string, StructuralDiffEntry["kind"]][] = [
      ["layers.title.text_expr", "text", "modified"],
      ["layers.title.inco_formatter.emphasis", "allergen_emphasis", "modified"],
      ["layers.title.font_family", "style", "modified"],
      ["layers.title.rotation", "geometry", "modified"],
      ["layers.title.index", "layer_structure", "reordered"],
      ["layers.title", "layer_structure", "added"],
      ["layers.batch/lot.gs1_elements.0.ai", "gs1_binding", "modified"],
      ["layers.batch/lot.symbology", "barcode", "modified"],
      ["layers.batch/lot.quiet_zone_modules", "barcode", "modified"],
    ];
    const changes = classifyStructuralDiff(
      cases.map(([path, , kind]) => ({ section: "layers", path, kind })),
      both,
      both,
    );
    expect(changes.map((c) => [c.path, c.category, c.layer_id])).toEqual(
      cases.map(([path, category]) => [path, category, path.startsWith("layers.title") ? "title" : "batch/lot"]),
    );
  });

  it("classifies non-layer sections and boxes canvas changes by the larger canvas", () => {
    const changes = classifyStructuralDiff(
      [
        { section: "computed", path: "computed.best_before", kind: "modified", before: "a", after: "b" },
        { section: "variables", path: "variables.lot", kind: "added", after: "{}" },
        { section: "translations", path: "translations.fr.milk", kind: "modified" },
        { section: "rfid", path: "rfid.scheme", kind: "modified" },
        { section: "document", path: "document.ir_version", kind: "modified" },
        { section: "fragments", path: "fragments.hdr.x_um", kind: "modified" },
        { section: "canvas", path: "canvas.width_um", kind: "modified", before: "50000", after: "60000" },
      ],
      doc([]),
      doc([], 60_000),
    );
    expect(changes.map((c) => c.category)).toEqual([
      "formula",
      "variable",
      "translation",
      "rfid",
      "document",
      "master_fragment",
      "canvas",
    ]);
    expect(changes[0]?.bounding_box).toBeUndefined();
    expect(changes[6]?.bounding_box).toEqual({ x_um: 0, y_um: 0, width_um: 60_000, height_um: 30_000 });
  });

  it("boxes lines and polygons by their points padded by half the stroke, rounded up", () => {
    const line = { type: "line", layer_id: "rule", x1_um: 1_000, y1_um: 5_000, x2_um: 9_000, y2_um: 5_000, stroke_um: 301 };
    const diamond = {
      type: "polygon",
      layer_id: "ghs",
      points: [
        { x_um: 5_000, y_um: 0 },
        { x_um: 10_000, y_um: 5_000 },
        { x_um: 5_000, y_um: 10_000 },
        { x_um: 0, y_um: 5_000 },
      ],
      stroke_um: 400,
      ink_channel: "spot_red",
    };
    const changes = classifyStructuralDiff(
      [
        { section: "layers", path: "layers.rule.stroke_um", kind: "modified" },
        { section: "layers", path: "layers.ghs", kind: "removed" },
      ],
      doc([line, diamond]),
      doc([line]),
    );
    expect(changes[0]?.bounding_box).toEqual({ x_um: 849, y_um: 4_849, width_um: 8_302, height_um: 302 });
    expect(changes[1]).toMatchObject({
      category: "layer_structure",
      layer_id: "ghs",
      bounding_box: { x_um: -200, y_um: -200, width_um: 10_400, height_um: 10_400 },
    });
  });
});

describe("highlightBoxesUm", () => {
  it("boxes a formula change on every layer whose expression reads the formula", () => {
    const dlc = { ...title, layer_id: "dlc_text", text_expr: 'format_date(dlc, "DD/MM/YYYY")' };
    const lot = { ...title, layer_id: "lot_text", y_um: 9_000, text_expr: "batch_no" };
    const before = { ...doc([dlc, lot]), computed: { dlc: "add_days(prod_date, 14)" } };
    const after = { ...doc([dlc, lot]), computed: { dlc: "add_days(prod_date, 15)" } };
    const changes = classifyStructuralDiff(
      [{ section: "computed", path: "computed.dlc", kind: "modified" }],
      before,
      after,
    );
    expect(highlightBoxesUm(changes, before, after)).toEqual([
      { change: changes[0], box: { x_um: 1_000, y_um: 2_000, width_um: 20_000, height_um: 4_000 } },
    ]);
  });

  it("keeps the classified box of a layer change and skips changes nothing prints", () => {
    const before = doc([title]);
    const after = doc([{ ...title, x_um: 1_100 }]);
    const changes = classifyStructuralDiff(
      [
        { section: "layers", path: "layers.title.x_um", kind: "modified" },
        { section: "document", path: "document.ir_version", kind: "modified" },
      ],
      before,
      after,
    );
    expect(highlightBoxesUm(changes, before, after)).toEqual([
      { change: changes[0], box: { x_um: 1_000, y_um: 2_000, width_um: 20_100, height_um: 4_000 } },
    ]);
  });
});
