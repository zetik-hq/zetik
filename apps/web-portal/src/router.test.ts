import { describe, expect, it } from "vitest";
import {
  PORTAL_ROUTE_IDS,
  buildPortalPath,
  parsePlaygroundScenario,
  parsePortalLocation,
} from "./router.js";
import { PORTAL_SEO_ROUTES, renderPrerenderedRouteHtml } from "./seo-routes.js";

describe("Portal History API router", () => {
  it("parses all 6 English canonical routes and their 6 French mirrors", () => {
    expect(parsePortalLocation("/")).toEqual({ route: "home", locale: "en", search: "" });
    expect(parsePortalLocation("/checker")).toEqual({
      route: "checker",
      locale: "en",
      search: "",
    });
    expect(parsePortalLocation("/checker/")).toEqual({
      route: "checker",
      locale: "en",
      search: "",
    });
    expect(parsePortalLocation("/playground", "?scenario=2")).toEqual({
      route: "playground",
      locale: "en",
      search: "?scenario=2",
    });
    expect(parsePortalLocation("/tco")).toEqual({ route: "tco", locale: "en", search: "" });
    expect(parsePortalLocation("/pricing")).toEqual({
      route: "pricing",
      locale: "en",
      search: "",
    });
    expect(parsePortalLocation("/downloads")).toEqual({
      route: "downloads",
      locale: "en",
      search: "",
    });

    expect(parsePortalLocation("/fr")).toEqual({ route: "home", locale: "fr", search: "" });
    expect(parsePortalLocation("/fr/")).toEqual({ route: "home", locale: "fr", search: "" });
    expect(parsePortalLocation("/fr/checker/")).toEqual({
      route: "checker",
      locale: "fr",
      search: "",
    });
    expect(parsePortalLocation("/fr/playground/", "?scenario=4")).toEqual({
      route: "playground",
      locale: "fr",
      search: "?scenario=4",
    });
    expect(parsePortalLocation("/fr/tco")).toEqual({ route: "tco", locale: "fr", search: "" });
    expect(parsePortalLocation("/fr/pricing")).toEqual({
      route: "pricing",
      locale: "fr",
      search: "",
    });
    expect(parsePortalLocation("/fr/downloads/")).toEqual({
      route: "downloads",
      locale: "fr",
      search: "",
    });
  });

  it("falls back to home with the detected locale for unknown paths", () => {
    expect(parsePortalLocation("/unknown-page")).toEqual({
      route: "home",
      locale: "en",
      search: "",
    });
    expect(parsePortalLocation("/fr/unknown-page")).toEqual({
      route: "home",
      locale: "fr",
      search: "",
    });
  });

  it("builds localized paths with optional query strings", () => {
    expect(buildPortalPath("home", "en")).toBe("/");
    expect(buildPortalPath("home", "fr")).toBe("/fr/");
    expect(buildPortalPath("checker", "en")).toBe("/checker");
    expect(buildPortalPath("checker", "fr")).toBe("/fr/checker");
    expect(buildPortalPath("playground", "en", "?scenario=2")).toBe("/playground?scenario=2");
    expect(buildPortalPath("playground", "fr", "scenario=3")).toBe("/fr/playground?scenario=3");
    expect(buildPortalPath("downloads", "en")).toBe("/downloads");
    expect(buildPortalPath("downloads", "fr")).toBe("/fr/downloads");
  });

  it("parses and clamps playground scenario query parameters", () => {
    expect(parsePlaygroundScenario("")).toBe(1);
    expect(parsePlaygroundScenario("?scenario=1")).toBe(1);
    expect(parsePlaygroundScenario("?scenario=2")).toBe(2);
    expect(parsePlaygroundScenario("?scenario=3")).toBe(3);
    expect(parsePlaygroundScenario("?scenario=4")).toBe(4);
    expect(parsePlaygroundScenario("?scenario=99")).toBe(1);
    expect(parsePlaygroundScenario("?scenario=abc")).toBe(1);
  });
});

describe("Per-route static SEO prerendering metadata", () => {
  const BASE_TEMPLATE = [
    "<!doctype html>",
    '<html lang="en">',
    "  <head>",
    '    <meta charset="UTF-8" />',
    "    <title>Default</title>",
    '    <meta name="description" content="Default" />',
    '    <meta property="og:title" content="Default" />',
    '    <meta property="og:description" content="Default" />',
    '    <script type="module" src="/assets/index.js"></script>',
    "  </head>",
    '  <body><div id="root"></div></body>',
    "</html>",
  ].join("\n");

  it("defines distinct EN and FR titles, descriptions, OG metadata, and hreflang links for all 6 routes", () => {
    const titles = new Set<string>();
    const descriptions = new Set<string>();

    for (const route of PORTAL_ROUTE_IDS) {
      const meta = PORTAL_SEO_ROUTES[route];
      expect(meta).toBeDefined();

      for (const locale of ["en", "fr"] as const) {
        const localized = meta[locale];
        expect(localized.title.length).toBeGreaterThan(10);
        expect(localized.description.length).toBeGreaterThan(20);
        expect(localized.ogTitle.length).toBeGreaterThan(10);
        expect(localized.ogDescription.length).toBeGreaterThan(20);
        titles.add(localized.title);
        descriptions.add(localized.description);

        const html = renderPrerenderedRouteHtml(BASE_TEMPLATE, route, locale);
        expect(html).toContain(`<html lang="${locale}">`);
        expect(html).toContain(`<title>${localized.title}</title>`);
        expect(html).toContain(`name="description" content="${localized.description}"`);
        expect(html).toContain(`property="og:title" content="${localized.ogTitle}"`);
        expect(html).toContain(`property="og:description" content="${localized.ogDescription}"`);
        expect(html).toContain(`rel="alternate" hreflang="en" href="${meta.enPath}"`);
        expect(html).toContain(`rel="alternate" hreflang="fr" href="${meta.frPath}"`);
        expect(html).toContain(`rel="alternate" hreflang="x-default" href="${meta.enPath}"`);
        expect(html).toContain(`data-prerendered="${locale}"`);
        expect(html).toContain(`data-route="${route}"`);
        expect(html).toContain('src="/assets/index.js"');
        expect(html).not.toMatch(/<(script|link)[^>]+(src|href)=["']https?:\/\//i);
      }
    }

    expect(titles.size).toBe(PORTAL_ROUTE_IDS.length * 2);
    expect(descriptions.size).toBe(PORTAL_ROUTE_IDS.length * 2);
  });
});
