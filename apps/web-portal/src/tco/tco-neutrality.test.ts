import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { PORTAL_SEO_ROUTES } from "../seo-routes.js";
import { digestsFor, findBrandNames } from "./brand-guard.test-helper.js";

describe("TCO neutrality", () => {
  it("detects a listed name in any case and next to punctuation", () => {
    const digests = digestsFor("Acmelabel");
    expect(findBrandNames("Legacy (ACMELABEL/other) suite", digests)).toEqual(["acmelabel"]);
    expect(findBrandNames("?acmelabel=1", digests)).toEqual(["acmelabel"]);
    expect(findBrandNames("Legacy labeling suite", digests)).toEqual([]);
  });

  it("names no third-party labeling product in any TCO source, test or page", () => {
    const files = [
      ...readdirSync(import.meta.dirname)
        .filter((name) => /\.tsx?$/.test(name))
        .map((name) => path.join(import.meta.dirname, name)),
      path.resolve(import.meta.dirname, "../pages/TcoPage.tsx"),
      path.resolve(import.meta.dirname, "../B2bConversionRoutes.test.tsx"),
    ];
    expect(files.length).toBeGreaterThan(9);
    const found = files.flatMap((file) =>
      findBrandNames(readFileSync(file, "utf8")).map((name) => `${path.basename(file)}: ${name}`),
    );
    expect(found).toEqual([]);
  });

  it("names no third-party labeling product in the TCO route metadata", () => {
    expect(findBrandNames(JSON.stringify(PORTAL_SEO_ROUTES.tco))).toEqual([]);
  });
});
