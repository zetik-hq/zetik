import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  DEFAULT_INCO_INGREDIENTS,
  INCO_LANGUAGES,
  buildIncoLabelDocument,
  highlightIncoAllergens,
  runIncoMultiDpiPreview,
} from "./inco-scenario.js";

describe("Scenario 1 — EU INCO 1169/2011 allergen highlighting & multi-DPI preview", () => {
  it("highlights EU INCO 14 allergens across all 6 supported languages while preserving exact text", () => {
    const cases = [
      {
        lang: "fr" as const,
        input: "Eau, farine de blé, crème fraîche, œufs (12%), beurre de cacao, moutarde.",
        expectedAllergens: ["farine de blé", "crème", "œufs", "moutarde"],
        excluded: ["Eau", "beurre de cacao"],
      },
      {
        lang: "en" as const,
        input: "Water, wheat flour, milk powder, roasted peanuts, cocoa butter, sesame seeds.",
        expectedAllergens: ["wheat", "milk", "peanuts", "sesame"],
        excluded: ["Water", "cocoa butter"],
      },
      {
        lang: "de" as const,
        input: "Wasser, Weizenmehl, Vollmilchpulver, Senfsaat, Kakaobutter.",
        expectedAllergens: ["Weizenmehl", "Vollmilchpulver", "Senfsaat"],
        excluded: ["Wasser", "Kakaobutter"],
      },
      {
        lang: "es" as const,
        input: "Agua, harina de trigo, leche entera, huevo, manteca de cacao, soja.",
        expectedAllergens: ["trigo", "leche", "huevo", "soja"],
        excluded: ["Agua", "manteca de cacao"],
      },
      {
        lang: "it" as const,
        input: "Acqua, farina di grano, latte intero, uova, burro di cacao, nocciole.",
        expectedAllergens: ["grano", "latte", "uova", "nocciole"],
        excluded: ["Acqua", "burro di cacao"],
      },
      {
        lang: "nl" as const,
        input: "Water, tarwebloem, melkpoeder, pinda, cacaoboter, selderij.",
        expectedAllergens: ["tarwebloem", "melkpoeder", "pinda", "selderij"],
        excluded: ["Water", "cacaoboter"],
      },
    ];

    for (const testCase of cases) {
      const result = highlightIncoAllergens(testCase.input, testCase.lang);
      const reconstructed = result.spans.map((span) => span.text).join("");
      expect(reconstructed).toBe(testCase.input);

      const highlightedTexts = result.spans
        .filter((span) => span.isAllergen)
        .map((span) => span.text.toLowerCase());

      for (const allergen of testCase.expectedAllergens) {
        expect(
          highlightedTexts.some((text) => text.includes(allergen.toLowerCase())),
          `Expected "${allergen}" to be highlighted in ${testCase.lang}: got [${highlightedTexts.join(", ")}]`,
        ).toBe(true);
      }

      for (const nonAllergen of testCase.excluded) {
        expect(
          highlightedTexts.some((text) => text.includes(nonAllergen.toLowerCase())),
          `Expected "${nonAllergen}" NOT to be highlighted in ${testCase.lang}`,
        ).toBe(false);
      }

      expect(result.detectedAllergens.length).toBeGreaterThanOrEqual(
        testCase.expectedAllergens.length,
      );
    }
  });

  it("provides default sample ingredients for all 6 EU INCO languages with detected allergens", () => {
    expect(INCO_LANGUAGES).toEqual(["fr", "en", "de", "es", "it", "nl"]);
    for (const lang of INCO_LANGUAGES) {
      const sample = DEFAULT_INCO_INGREDIENTS[lang];
      expect(sample.length).toBeGreaterThan(20);
      const highlighted = highlightIncoAllergens(sample, lang);
      expect(highlighted.detectedAllergens.length).toBeGreaterThanOrEqual(3);
    }
  });

  it("builds a valid INCO LabelDocument and renders both 203 DPI and 600 DPI snapshots without cancellation", async () => {
    const client = createFakeWasmClient();
    const doc = buildIncoLabelDocument("fr", "bold_underline");

    const incoLayer = doc.layers.find(
      (layer) => layer.type === "rich_text" && layer.inco_formatter !== undefined,
    );
    expect(incoLayer).toBeDefined();
    if (incoLayer && incoLayer.type === "rich_text") {
      expect(incoLayer.inco_formatter).toEqual({
        language: "fr",
        emphasis: "bold_underline",
      });
      expect(incoLayer.font_size_um).toBeGreaterThanOrEqual(1_200);
    }

    const result = await runIncoMultiDpiPreview(
      client,
      {
        productName: "Brioche Feuilletée Beurre & Noisettes",
        ingredients: DEFAULT_INCO_INGREDIENTS.fr,
        language: "fr",
        emphasis: "bold_underline",
        lot: "AGRO-2026-041",
        bestBefore: "261115",
      },
      "2026-04-01",
    );

    expect(result.snapshots).toHaveLength(2);
    expect(result.snapshots[0]?.dpi).toBe(203);
    expect(result.snapshots[1]?.dpi).toBe(600);
    expect(result.snapshots[0]?.preview?.widthDots).toBeGreaterThan(0);
    expect(result.snapshots[1]?.preview?.widthDots).toBeGreaterThan(
      result.snapshots[0]?.preview?.widthDots ?? 0,
    );
    expect(result.snapshots[0]?.audit.iso_grade).toBe("A");
    expect(result.snapshots[1]?.audit.iso_grade).toBe("A");
    expect(result.snapshots[0]?.audit.dot_pitch_nm).toBe(125_000);
    expect(result.snapshots[1]?.audit.dot_pitch_nm).toBe(42_333);
    expect(result.incoCompliant).toBe(true);

    client.dispose();
  });
});
