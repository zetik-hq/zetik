import { describe, expect, it } from "vitest";
import {
  filterTemplates,
  getTemplateById,
  getTemplatesCatalog,
} from "./templates-catalog.js";

describe("templates-catalog (25 pre-certified templates)", () => {
  it("loads all 25 templates and 4 industrial families locally without network fetches", () => {
    const catalog = getTemplatesCatalog();

    expect(catalog.catalogId).toBe("zetik-industrial-25");
    expect(catalog.families).toHaveLength(4);
    expect(catalog.families.map((f) => f.id)).toEqual([
      "logistics",
      "agrifood",
      "manufacturing",
      "chemicals-healthcare",
    ]);
    expect(catalog.templates).toHaveLength(25);

    for (const entry of catalog.templates) {
      // GHS/CLP bicolor templates carry IR 1.1 polygon pictograms.
      const expectedVersion =
        entry.document.canvas.media_type === "die_cut_bicolor_ghs" ? "1.1" : "1.0";
      expect(entry.document.ir_version).toBe(expectedVersion);
      expect(entry.document.canvas.width_um).toBe(entry.width_mm * 1_000);
      expect(entry.document.canvas.height_um).toBe(entry.height_mm * 1_000);
      expect(entry.document.layers.length).toBeGreaterThan(0);
      expect(Object.keys(entry.sample_data).length).toBeGreaterThan(0);
    }
  });

  it("filters templates by industrial family and search term across EN/FR metadata and tags", () => {
    const { templates } = getTemplatesCatalog();

    const logistics = filterTemplates(templates, { family: "logistics", query: "", locale: "en" });
    expect(logistics.length).toBe(7);
    expect(logistics.every((t) => t.family === "logistics")).toBe(true);

    const agrifood = filterTemplates(templates, { family: "agrifood", query: "", locale: "en" });
    expect(agrifood.length).toBe(6);

    const manufacturing = filterTemplates(templates, {
      family: "manufacturing",
      query: "",
      locale: "en",
    });
    expect(manufacturing.length).toBe(6);

    const chemicals = filterTemplates(templates, {
      family: "chemicals-healthcare",
      query: "",
      locale: "en",
    });
    expect(chemicals.length).toBe(6);

    const batteryMatches = filterTemplates(templates, {
      family: "all",
      query: "battery",
      locale: "en",
    });
    expect(batteryMatches.map((t) => t.id)).toContain("manufacturing-eu-battery-dpp-2027");
    expect(batteryMatches.map((t) => t.id)).toContain("manufacturing-ev-battery-module-dpp");

    const frenchMatch = filterTemplates(templates, {
      family: "agrifood",
      query: "traiteur",
      locale: "fr",
    });
    expect(frenchMatch.map((t) => t.id)).toContain("agrifood-fresh-weight-price-60x80");
  });

  it("resolves a template by id", () => {
    const pallet = getTemplateById("logistics-gs1-a5-pallet");
    expect(pallet).toBeDefined();
    expect(pallet?.width_mm).toBe(148);
    expect(pallet?.height_mm).toBe(210);
    expect(pallet?.target_dpi).toBe(300);
  });
});
