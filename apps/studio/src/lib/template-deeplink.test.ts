import { describe, expect, it, vi } from "vitest";
import { getTemplatesCatalog } from "./templates-catalog.js";
import {
  TEMPLATE_ID_MAX_LENGTH,
  getAllowedTemplateIds,
  resolveTemplateDeepLink,
  stripTemplateQueryParam,
} from "./template-deeplink.js";

describe("template-deeplink (?template=<id> allowlist resolver)", () => {
  it("exposes an allowlist matching all 25 bundled catalog template IDs", () => {
    const allowed = getAllowedTemplateIds();
    const expectedIds = getTemplatesCatalog().templates.map((entry) => entry.id);

    expect(expectedIds).toHaveLength(25);
    expect(allowed.size).toBe(25);
    for (const id of expectedIds) {
      expect(allowed.has(id)).toBe(true);
    }

    // Mutating the returned set must not affect the shared allowlist cache.
    const firstId = expectedIds[0] ?? "";
    expect(firstId.length).toBeGreaterThan(0);
    (allowed as Set<string>).delete(firstId);
    expect(getAllowedTemplateIds().size).toBe(25);
    expect(getAllowedTemplateIds().has(firstId)).toBe(true);
  });

  it("returns status 'none' when the template query parameter is absent", () => {
    expect(resolveTemplateDeepLink("")).toEqual({ status: "none" });
    expect(resolveTemplateDeepLink("?")).toEqual({ status: "none" });
    expect(resolveTemplateDeepLink("?lang=fr&foo=bar")).toEqual({ status: "none" });
  });

  it("resolves every valid bundled template ID strictly client-side with zero network calls", () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    try {
      const catalog = getTemplatesCatalog();
      for (const expected of catalog.templates) {
        const result = resolveTemplateDeepLink(`?template=${expected.id}`);
        expect(result.status).toBe("found");
        if (result.status === "found") {
          expect(result.template.id).toBe(expected.id);
          expect(result.template.document.id).toBe(expected.document.id);
          expect(result.template.target_dpi).toBe(expected.target_dpi);
        }
      }
      expect(fetchSpy).not.toHaveBeenCalled();
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("classifies unknown well-formed IDs and lowercase prototype keys as 'unknown'", () => {
    for (const candidate of [
      "does-not-exist",
      "legacy-template-2024",
      "logistics-gs1-a5-pallet-v2",
      "constructor",
    ]) {
      const result = resolveTemplateDeepLink(`?template=${candidate}`);
      expect(result).toEqual({
        status: "invalid",
        reason: "unknown",
      });
    }
  });

  it("rejects empty, duplicate, uppercase, whitespace, URL, path-traversal, markup, and oversized values as 'malformed' with zero fetches", () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const malformedQueries = [
      "?template=",
      "?template=%20%20",
      "?template=logistics-gs1-a5-pallet&template=agrifood-fresh-weight-price-60x80",
      "?template=LOGISTICS-GS1-A5-PALLET",
      "?template=toString", // uppercase S fails TEMPLATE_ID_PATTERN
      "?template=%20logistics-gs1-a5-pallet%20",
      "?template=https://evil.example/label.zetik.json",
      "?template=../../templates-catalog/manifest.json",
      "?template=<script>alert(1)</script>",
      "?template=%E0%A4%A",
      `?template=${"a".repeat(TEMPLATE_ID_MAX_LENGTH + 1)}`,
      "?template=__proto__",
    ];

    try {
      for (const query of malformedQueries) {
        expect(resolveTemplateDeepLink(query), `query=${query}`).toEqual({
          status: "invalid",
          reason: "malformed",
        });
      }
      expect(fetchSpy).not.toHaveBeenCalled();
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("strips only the template query parameter while preserving unrelated params", () => {
    expect(stripTemplateQueryParam("")).toBe("");
    expect(stripTemplateQueryParam("?template=logistics-gs1-a5-pallet")).toBe("");
    expect(stripTemplateQueryParam("?foo=1&template=logistics-gs1-a5-pallet&bar=2")).toBe(
      "?foo=1&bar=2",
    );
    expect(stripTemplateQueryParam("?foo=1&bar=2")).toBe("?foo=1&bar=2");
  });
});
