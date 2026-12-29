import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import vm from "node:vm";
import { describe, expect, it } from "vitest";
import { THEME_STORAGE_KEY } from "@zetik/ui";
import {
  PORTAL_ROUTE_IDS,
  buildPortalPath,
  parsePlaygroundScenario,
  parsePortalLocation,
} from "./router.js";
import {
  PORTAL_OG_IMAGE_HEIGHT,
  PORTAL_OG_IMAGE_PATH,
  PORTAL_OG_IMAGE_WIDTH,
  PORTAL_SEO_ROUTES,
  normalizeSiteOrigin,
  renderPrerenderedRouteHtml,
  renderRobotsTxt,
  renderSitemapXml,
  resolvePrerenderedHtmlFile,
} from "./seo-routes.js";
import { PORTAL_DICTIONARY } from "./portal-i18n.js";
import { CHECKER_DICTIONARY } from "./checker/i18n.js";
import { DOWNLOADS_DICTIONARY } from "./downloads/i18n.js";
import { PLAYGROUND_DICTIONARY } from "./playground/i18n.js";
import { PRICING_DICTIONARY, PRICING_MATRIX_ROWS } from "./pricing/pricing-data.js";
import { LEGAL_DOCUMENTS } from "./legal/legal-content.js";
import { TCO_DICTIONARY } from "./tco/i18n.js";
import { writePrerenderedPortalFiles } from "./prerender.js";

describe("Portal History API router", () => {
  it("parses the English canonical routes and their French mirrors", () => {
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

  // A quadratic trim needs far more than the test timeout for this input.
  it("parses a path with a long run of slashes in the middle in linear time", () => {
    expect(parsePortalLocation(`/fr/checker${"/".repeat(300_000)}x`)).toEqual({
      route: "checker",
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

  it("replaces the metadata of the committed index.html, with its multi-line tags and html attributes", () => {
    const template = fs.readFileSync(path.resolve(import.meta.dirname, "../index.html"), "utf8");
    const localized = PORTAL_SEO_ROUTES.checker.fr;

    const html = renderPrerenderedRouteHtml(template, "checker", "fr");

    expect(html).toContain('<html lang="fr" class="dark" data-theme="dark">');
    expect(html.match(/<title>/g)).toHaveLength(1);
    expect(html).toContain(`<title>${localized.title}</title>`);
    expect(html.match(/name="description"/g)).toHaveLength(1);
    expect(html).toContain(`<meta name="description" content="${localized.description}" />`);
    expect(html.match(/property="og:title"/g)).toHaveLength(1);
    expect(html).toContain(`<meta property="og:title" content="${localized.ogTitle}" />`);
    expect(html.match(/property="og:description"/g)).toHaveLength(1);
    expect(html).toContain(`<meta property="og:description" content="${localized.ogDescription}" />`);
  });

  it("defines distinct EN and FR titles, descriptions, OG metadata, and hreflang links for every route", () => {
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

  it("prerenders the full privacy policy and terms of service without JavaScript", () => {
    for (const id of ["privacy", "terms"] as const) {
      for (const locale of ["en", "fr"] as const) {
        const html = renderPrerenderedRouteHtml(BASE_TEMPLATE, id, locale);
        const rendered = new DOMParser().parseFromString(html, "text/html");
        const doc = LEGAL_DOCUMENTS[id][locale];
        expect(rendered.querySelector("h1")?.textContent).toBe(doc.title);
        const text = rendered.querySelector("main")?.textContent ?? "";
        expect(text).toContain(doc.updated);
        expect(text).toContain("Mathieu Piton");
        expect(text).toContain("2 impasse du Printemps, 17130 Montendre, France");
        expect(text).toContain(locale === "en" ? "+33 5 86 91 00 22" : "05 86 91 00 22");
        expect(text).toContain("835 134 487");
        expect(text).toContain(
          locale === "en"
            ? "Publication director: Mathieu Piton"
            : "Directeur de la publication : Mathieu Piton",
        );
        expect(text).toContain("Cloudflare, Inc., 101 Townsend St, San Francisco, CA 94107");
        expect(text).toContain("+1 (650) 319-8930");
        if (id === "privacy") {
          expect(text).toContain("Cloudflare Web Analytics");
          expect(text).toContain(
            locale === "en" ? "three years after our last exchange" : "trois ans après notre dernier échange",
          );
        }
        for (const section of doc.sections) {
          for (const line of [section.heading, ...section.paragraphs, ...(section.items ?? [])]) {
            expect(text).toContain(line);
          }
        }
      }
      expect(LEGAL_DOCUMENTS[id].fr.sections).toHaveLength(LEGAL_DOCUMENTS[id].en.sections.length);
    }
  });

  it("normalizes VITE_SITE_ORIGIN and rejects invalid non-HTTP(S) origins", () => {
    expect(normalizeSiteOrigin(undefined)).toBeNull();
    expect(normalizeSiteOrigin("")).toBeNull();
    expect(normalizeSiteOrigin("   ")).toBeNull();
    expect(normalizeSiteOrigin("https://zetik.io")).toBe("https://zetik.io");
    expect(normalizeSiteOrigin("https://zetik.io/")).toBe("https://zetik.io");
    expect(normalizeSiteOrigin("  https://zetik.io///  ")).toBe("https://zetik.io");
    expect(normalizeSiteOrigin("http://127.0.0.1:4173/")).toBe("http://127.0.0.1:4173");
    expect(() => normalizeSiteOrigin("javascript:alert(1)")).toThrow();
    expect(() => normalizeSiteOrigin("not-a-url")).toThrow();
  });

  it("emits absolute hreflang, canonical, og:url, and bundled og:image for every EN/FR page when siteOrigin is set", () => {
    const origin = "https://zetik.io";

    for (const route of PORTAL_ROUTE_IDS) {
      const meta = PORTAL_SEO_ROUTES[route];
      for (const locale of ["en", "fr"] as const) {
        const expectedCanonical = `${origin}${locale === "en" ? meta.enPath : meta.frPath}`;
        const expectedEn = `${origin}${meta.enPath}`;
        const expectedFr = `${origin}${meta.frPath}`;

        const html = renderPrerenderedRouteHtml(BASE_TEMPLATE, route, locale, {
          siteOrigin: `${origin}/`,
        });

        expect(html).toContain(`<link rel="canonical" href="${expectedCanonical}" />`);
        expect(html).toContain(`<link rel="alternate" hreflang="en" href="${expectedEn}" />`);
        expect(html).toContain(`<link rel="alternate" hreflang="fr" href="${expectedFr}" />`);
        expect(html).toContain(`<link rel="alternate" hreflang="x-default" href="${expectedEn}" />`);
        expect(html).toContain(`<meta property="og:url" content="${expectedCanonical}" />`);
        expect(html).toContain(
          `<meta property="og:image" content="${origin}${PORTAL_OG_IMAGE_PATH}" />`,
        );
        expect(html).toContain(
          `<meta property="og:image:width" content="${PORTAL_OG_IMAGE_WIDTH}" />`,
        );
        expect(html).toContain(
          `<meta property="og:image:height" content="${PORTAL_OG_IMAGE_HEIGHT}" />`,
        );
        expect(html).toContain(
          `<meta property="og:locale" content="${locale === "fr" ? "fr_FR" : "en_US"}" />`,
        );
        expect(html).toContain('<meta name="twitter:card" content="summary_large_image" />');
        expect(html).toContain(
          `<meta name="twitter:image" content="${origin}${PORTAL_OG_IMAGE_PATH}" />`,
        );
        // Script assets remain root-relative even when siteOrigin is set.
        expect(html).toContain('src="/assets/index.js"');
      }
    }
  });

  it("generates valid robots.txt and bilingual sitemap.xml covering every EN/FR route", () => {
    const robots = renderRobotsTxt("https://zetik.io/");
    expect(robots).toContain("User-agent: *");
    expect(robots).toContain("Allow: /");
    expect(robots).toContain("Sitemap: https://zetik.io/sitemap.xml");

    const sitemap = renderSitemapXml("https://zetik.io/");
    expect(sitemap).toContain('<?xml version="1.0" encoding="UTF-8"?>');
    expect(sitemap).toContain('xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"');
    expect(sitemap).toContain('xmlns:xhtml="http://www.w3.org/1999/xhtml"');

    const locMatches = sitemap.match(/<loc>[^<]+<\/loc>/g) ?? [];
    expect(locMatches).toHaveLength(PORTAL_ROUTE_IDS.length * 2);

    for (const route of PORTAL_ROUTE_IDS) {
      const meta = PORTAL_SEO_ROUTES[route];
      expect(sitemap).toContain(`<loc>https://zetik.io${meta.enPath}</loc>`);
      expect(sitemap).toContain(`<loc>https://zetik.io${meta.frPath}</loc>`);
      expect(sitemap).toContain(
        `<xhtml:link rel="alternate" hreflang="en" href="https://zetik.io${meta.enPath}" />`,
      );
      expect(sitemap).toContain(
        `<xhtml:link rel="alternate" hreflang="fr" href="https://zetik.io${meta.frPath}" />`,
      );
      expect(sitemap).toContain(
        `<xhtml:link rel="alternate" hreflang="x-default" href="https://zetik.io${meta.enPath}" />`,
      );
    }
  });

  it("bundles a valid 1200x630 static PNG for og:image in public/", () => {
    const ogImageFile = path.resolve(import.meta.dirname, "../public", PORTAL_OG_IMAGE_PATH.slice(1));
    expect(fs.existsSync(ogImageFile)).toBe(true);
    const bytes = fs.readFileSync(ogImageFile);
    // PNG magic bytes: 89 50 4E 47 0D 0A 1A 0A
    expect(Array.from(bytes.subarray(0, 8))).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    // IHDR width and height (big-endian uint32 at offsets 16 and 20)
    expect(bytes.readUInt32BE(16)).toBe(PORTAL_OG_IMAGE_WIDTH);
    expect(bytes.readUInt32BE(20)).toBe(PORTAL_OG_IMAGE_HEIGHT);
  });

  it("maps trailing-slash routes to index.html and slashless routes to flat .html files for auto-trailing-slash hosting", () => {
    expect(resolvePrerenderedHtmlFile("/")).toBe("index.html");
    expect(resolvePrerenderedHtmlFile("/fr/")).toBe("fr/index.html");
    expect(resolvePrerenderedHtmlFile("/checker")).toBe("checker.html");
    expect(resolvePrerenderedHtmlFile("/fr/checker")).toBe("fr/checker.html");
    expect(resolvePrerenderedHtmlFile("/downloads")).toBe("downloads.html");
    expect(resolvePrerenderedHtmlFile("/fr/downloads")).toBe("fr/downloads.html");

    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-prerender-"));
    try {
      const distDir = path.join(tmpRoot, "dist");
      fs.mkdirSync(distDir, { recursive: true });
      fs.writeFileSync(path.join(distDir, "index.html"), BASE_TEMPLATE, "utf8");

      writePrerenderedPortalFiles(distDir, "https://zetik.io");

      for (const route of PORTAL_ROUTE_IDS) {
        const spec = PORTAL_SEO_ROUTES[route];
        for (const locale of ["en", "fr"] as const) {
          const canonicalPath = locale === "en" ? spec.enPath : spec.frPath;
          const expectedFile = path.join(distDir, resolvePrerenderedHtmlFile(canonicalPath));
          expect(fs.existsSync(expectedFile)).toBe(true);
          const contents = fs.readFileSync(expectedFile, "utf8");
          expect(contents).toContain(`data-prerendered="${locale}"`);
          expect(contents).toContain(`data-route="${route}"`);

          // Slashless routes must NOT emit <route>/index.html, which causes 307 redirects
          // under Cloudflare Workers Static Assets `html_handling: "auto-trailing-slash"`.
          if (!canonicalPath.endsWith("/")) {
            const forbiddenDirIndex = path.join(distDir, canonicalPath.replace(/^\/+/, ""), "index.html");
            expect(fs.existsSync(forbiddenDirIndex)).toBe(false);
          }
        }
      }

      expect(fs.existsSync(path.join(distDir, "robots.txt"))).toBe(true);
      expect(fs.existsSync(path.join(distDir, "sitemap.xml"))).toBe(true);
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  it("initializes dark mode before first paint via CSP-safe external theme-init.js and preserves dark attributes across prerendered routes", () => {
    const indexHtmlPath = path.resolve(import.meta.dirname, "../index.html");
    const indexHtml = fs.readFileSync(indexHtmlPath, "utf8");
    expect(indexHtml).toMatch(/<html\s+lang="en"\s+class="dark"\s+data-theme="dark">/);
    expect(indexHtml).toMatch(/<script\s+src="\/theme-init\.js"\s*><\/script>/);
    expect(indexHtml).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/i);

    for (const route of PORTAL_ROUTE_IDS) {
      for (const locale of ["en", "fr"] as const) {
        const html = renderPrerenderedRouteHtml(indexHtml, route, locale);
        expect(html).toContain(`<html lang="${locale}" class="dark" data-theme="dark">`);
        expect(html).toContain('<script src="/theme-init.js"></script>');
      }
    }

    const themeInitPath = path.resolve(import.meta.dirname, "../public/theme-init.js");
    expect(fs.existsSync(themeInitPath)).toBe(true);
    const themeInitSource = fs.readFileSync(themeInitPath, "utf8");
    expect(themeInitSource).toContain(THEME_STORAGE_KEY);

    const runThemeInit = (storedValue: string | null, throwOnRead = false) => {
      const classes = new Set<string>();
      const dataset: Record<string, string> = {};
      const sandbox = {
        window: {
          localStorage: {
            getItem(key: string) {
              if (throwOnRead) {
                throw new Error("Storage blocked");
              }
              return key === THEME_STORAGE_KEY ? storedValue : null;
            },
          },
        },
        document: {
          documentElement: {
            dataset,
            classList: {
              add: (name: string) => classes.add(name),
              remove: (name: string) => classes.delete(name),
              toggle: (name: string, force?: boolean) => {
                if (force === undefined) {
                  if (classes.has(name)) {
                    classes.delete(name);
                    return false;
                  }
                  classes.add(name);
                  return true;
                }
                if (force) {
                  classes.add(name);
                  return true;
                }
                classes.delete(name);
                return false;
              },
            },
          },
        },
      };
      vm.runInNewContext(themeInitSource, sandbox);
      return { theme: dataset["theme"], hasDarkClass: classes.has("dark") };
    };

    expect(runThemeInit(null)).toEqual({ theme: "dark", hasDarkClass: true });
    expect(runThemeInit("dark")).toEqual({ theme: "dark", hasDarkClass: true });
    expect(runThemeInit("light")).toEqual({ theme: "light", hasDarkClass: false });
    expect(runThemeInit("unexpected")).toEqual({ theme: "dark", hasDarkClass: true });
    expect(runThemeInit(null, true)).toEqual({ theme: "dark", hasDarkClass: true });
  });

  it("uses properly accented French in shared portal navigation, home copy, and SEO metadata", () => {
    const frPortalText = Object.values(PORTAL_DICTIONARY.fr).join("\n");
    expect(PORTAL_DICTIONARY.fr.navChecker).toBe("Vérificateur GS1");
    expect(PORTAL_DICTIONARY.fr.navDownloads).toBe("Téléchargements");
    expect(PORTAL_DICTIONARY.fr.brandTagline).toContain("Étiquetage");
    expect(PORTAL_DICTIONARY.fr.quietZoneFail).toBe("Échec");
    expect(PORTAL_DICTIONARY.fr.livePreviewTitle).toContain("Aperçu");
    expect(frPortalText).not.toMatch(
      /\b(Etiquetage|Verificateur|Telechargements|Telecharger|Resolution|Echec|Apercu|prechargee|tete|determine|deterministe|reel|telemetrie|compresse|depasse|sure|etiquette)\b/i,
    );

    const frSeoText = PORTAL_ROUTE_IDS.map((route) => {
      const fr = PORTAL_SEO_ROUTES[route].fr;
      return [fr.plainTitle, fr.title, fr.description, fr.ogTitle, fr.ogDescription, fr.bodyHtml].join(
        "\n",
      );
    }).join("\n");

    expect(PORTAL_SEO_ROUTES.home.fr.plainTitle).toContain("Étiquetage");
    expect(PORTAL_SEO_ROUTES.checker.fr.plainTitle).toContain("Vérificateur");
    expect(PORTAL_SEO_ROUTES.downloads.fr.plainTitle).toContain("téléchargement");
    expect(frSeoText).not.toMatch(
      /\b(Etiquetage|etiquetage|Verificateur|Telechargement|telechargement|etiquette|Etiquette|scenarios|cout|economies|illimites|illimitees|executent|execution|generation|verification|conformite|integrite|tracabilite|numerique|fev|coeur|donnees|editables|synthese|budgetaire|separateurs|selecteur|pre-controles|pre-controle|hypotheses|zero|certifies|disponibilite|regles|d'etiquetage|d'equivalence|reelles|a\s+100)\b/i,
    );
  });

  it("uses properly accented French across Checker, Playground, TCO, Pricing, and Downloads dictionaries", () => {
    const unaccentedFrPattern =
      /\b(Verificateur|Telecharger|Telechargement|Telechargements|Etiquette|etiquette|etiquettes|donnees|deposer|deposez|Deposez|chaines|chaine|parenthese|detecte|detectes|detectee|demarrage|decompilation|geometrique|complete|assuree|cles|separateur|separateurs|entree|Echec|superieur|Apercu|generer|Pre-controles|reglementaires|Numerique|fev|Verifie|numero|compatibilite|allergenes|legal|Generez|integres|differe|Pret|depasse|telechargee|Modele|face\s+a|illimites|illimitees|Scenarios|reference|deploiement|dediee|Qualite|duree|Edition|Selection|reduit|Hypotheses|avancees|Reinitialiser|composee|Surcout|Economie|estimee|detaille|cout|mises\s+a\s+jour|saisonnieres|Illimite|Synthese|Budgetaire|Generation|versionne|Acces|reseau|cle|Verifiez|apres|Demon|dependance|Depot|signe|metadonnees|verifiees|affichees|requete|Executez|hote|connecte|conformite|reglementaire|reponse|verifiable|Zero|edition|operateurs|surcout|Souverainete|heberge|deterministe|Recommande|supportee|ouvres|Ouvrees|maitres|Cameras|Odometre|tetes|Etat|Disponibilite|Siege|deconnectees|noeuds|certifiee|Communaute|Editeur|bientot|Deploiez|immediatement|equipe|detaillee|Capacite)\b/i;

    const checkerFr = Object.values(CHECKER_DICTIONARY.fr).join("\n");
    const playgroundFr = Object.values(PLAYGROUND_DICTIONARY.fr).join("\n");
    const tcoFr = Object.values(TCO_DICTIONARY.fr).join("\n");
    const downloadsFr = Object.values(DOWNLOADS_DICTIONARY.fr).join("\n");
    const pricingFr = [
      ...Object.values(PRICING_DICTIONARY.fr),
      ...PRICING_MATRIX_ROWS.flatMap((row) => [
        row.capabilityFr,
        row.communityFr,
        row.proFr,
        row.enterpriseFr,
      ]),
    ].join("\n");

    expect(checkerFr).not.toMatch(unaccentedFrPattern);
    expect(playgroundFr).not.toMatch(unaccentedFrPattern);
    expect(tcoFr).not.toMatch(unaccentedFrPattern);
    expect(downloadsFr).not.toMatch(unaccentedFrPattern);
    expect(pricingFr).not.toMatch(unaccentedFrPattern);
  });
});
