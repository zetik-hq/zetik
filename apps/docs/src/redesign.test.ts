import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { isNotFoundRoute, toEnPath, toFrPath } from "./components/overrides/locale.js";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const docsRoot = path.resolve(srcDir, "..");

const EXPECTED_LOGO_PATHS = [
  "M4 5H28L23 10.5H4V5Z",
  "M21 12.25H28L11 19.75H4L21 12.25Z",
  "M9 21.5H28V27H4L9 21.5Z",
] as const;

function read(rel: string): string {
  return fs.readFileSync(path.join(docsRoot, rel), "utf-8");
}

describe("Ticket #283 — Starlight graphite redesign, 3 overrides, and EN/FR home pages", () => {
  it("aligns docs logo and favicon SVG geometry with @zetik/ui ZETIK_LOGO_PATHS", () => {
    for (const svgPath of ["src/assets/zetik-logo.svg", "public/favicon.svg"]) {
      const svg = read(svgPath);
      expect(svg, `${svgPath} viewBox mismatch`).toContain('viewBox="0 0 32 32"');
      for (const d of EXPECTED_LOGO_PATHS) {
        expect(svg, `${svgPath} missing path ${d}`).toContain(d);
      }
      expect(svg, `${svgPath} should use thermal orange slash`).toContain("#f97316");
    }
  });

  it("limits Starlight component overrides strictly to Header, Footer, and TableOfContents", () => {
    const config = read("astro.config.mjs");
    const blockMatch = config.match(/components:\s*\{([\s\S]*?)\}/);
    expect(blockMatch, "astro.config.mjs must declare components overrides").not.toBeNull();
    const block = blockMatch?.[1] ?? "";
    const keys = Array.from(block.matchAll(/^\s*([A-Za-z]+)\s*:/gm)).map((m) => m[1]);
    expect(keys.sort()).toEqual(["Footer", "Header", "TableOfContents"]);
    expect(config).toContain("pagefind: true");
    expect(config).toContain("sidebar,");
  });

  it("defines matte graphite dark default, warm technical-paper light mode, and hero-only grid rules", () => {
    const css = read("src/styles/zetik-starlight.css");
    for (const token of [
      "#0c0d0e",
      "#141517",
      "#1b1d20",
      "#f97316",
      "#0b0c0d",
      "#f6f6f4",
      "#ffffff",
      "#efefec",
    ]) {
      expect(css.toLowerCase(), `missing token ${token}`).toContain(token);
    }
    expect(css).toContain("prefers-reduced-motion: reduce");
    expect(css).toContain("data-has-hero");
    expect(css).toContain("PRÊT AIR-GAP");
    // Ensure drafting grid/rulers are never attached to generic prose containers.
    expect(css).not.toMatch(/\.sl-markdown-content\s*\{[^}]*linear-gradient/);
  });

  it("keeps Header version synced with package.json, Footer aligned to 4 portal columns, and TOC Studio card direct", () => {
    const config = read("astro.config.mjs");
    expect(config).toContain("head:");
    expect(config).toContain("starlight-theme");
    expect(config).not.toContain("localStorage.setItem");

    const header = read("src/components/overrides/Header.astro");
    expect(header).toContain("DOCS");
    expect(header).toContain("package.json");
    expect(header).toContain("import.meta.url");
    expect(header).not.toContain("process.cwd()");
    expect(header).not.toContain("<script is:inline>");
    expect(header, "Header must not hard-code a version").not.toMatch(/\bv\d+\.\d+/);
    expect(header).toContain("zetik.io/fr/");
    expect(header).toContain("Search");
    expect(header).toContain("github.com/zetik-hq/zetik");
    expect(header).toContain("starlight-theme");

    const footer = read("src/components/overrides/Footer.astro");
    expect(footer).not.toContain("@astrojs/starlight/components/Footer.astro");
    expect(footer).toContain('!select.value.startsWith("//")');
    expect((footer.match(/<footer\b/g) ?? []).length).toBe(1);
    for (const col of ["Products", "Produits", "Compliance", "Conformité", "Resources", "Ressources", "Security", "Sécurité"]) {
      expect(footer, `Footer missing column label ${col}`).toContain(col);
    }
    expect(footer).toContain("buildDocsArchiveUrl");
    expect(footer).toContain("package.json");
    expect(footer).toContain('data-testid="footer-offline-docs-link"');
    expect(footer).not.toContain("?template=");

    const toc = read("src/components/overrides/TableOfContents.astro");
    expect(toc).toContain("buildStudioTemplateHref");
    expect(toc).toContain("entry.data.templateId");
    expect(toc).toContain("design-a-label");
    expect(toc).toContain("print");
    expect(toc).toContain("supervise");
    expect(toc).toContain("move-from-your-old-labels");
    expect(toc).toContain("use-cases");
  });

  it("structures EN and FR home pages with EditionBadge markers, real appliance formats, and zero dead links", () => {
    const enHome = read("src/content/docs/index.mdx");
    const frHome = read("src/content/docs/fr/index.mdx");
    const { version } = JSON.parse(read("package.json")) as { version: string };

    for (const [label, mdx] of [
      ["EN", enHome],
      ["FR", frHome],
    ] as const) {
      expect(mdx, `${label} home missing community badge`).toContain('edition="community"');
      expect(mdx, `${label} home missing pro badge`).toContain('edition="pro"');
      expect(mdx, `${label} home missing enterprise badge`).toContain('edition="enterprise"');
      expect(mdx, `${label} home missing OfflineDocsLink component`).toContain("<OfflineDocsLink");
      expect(mdx, `${label} home missing home-offline-docs-link testId`).toContain('testId="home-offline-docs-link"');
      expect(mdx, `${label} home must not advertise ?template= deep link`).not.toContain("?template=");
      expect(mdx, `${label} home must not advertise .xva`).not.toContain(".xva");
      expect(mdx, `${label} home must not advertise .vhdx`).not.toContain(".vhdx");
      expect(mdx, `${label} home must mention real .ova format`).toContain(".ova");
      expect(mdx, `${label} home must mention real .qcow2 format`).toContain(".qcow2");
      expect(mdx, `${label} home must mention real .img.zst format`).toContain(".img.zst");
      expect(new Set(mdx.match(/\bv\d+\.\d+(?:\.\d+)?/g)), `${label} home must name the current version only`).toEqual(
        new Set([`v${version}`]),
      );
      expect(mdx, `${label} home missing featured quickstart grid`).toContain("zetik-featured-grid");
      expect(mdx, `${label} home missing 3x2 pillar grid`).toContain("zetik-pillar-grid");
      expect(mdx, `${label} home missing resource strip`).toContain("zetik-resource-strip");
    }

    const frBadgeCount = (frHome.match(/<EditionBadge\b/g) ?? []).length;
    const frLocalizedBadgeCount = (frHome.match(/<EditionBadge\b[^>]*locale="fr"/g) ?? []).length;
    expect(frLocalizedBadgeCount).toBe(frBadgeCount);
    expect(frHome).not.toMatch(/\b(Conformite|Deploiement|Telechargement|Securite|Demarrage|Reference)\b/);
  });

  it("converts EN and FR docs paths consistently through the shared locale helper", () => {
    expect(isNotFoundRoute("404", "/404/")).toBe(true);
    expect(isNotFoundRoute("guides/gs1", "/guides/gs1/")).toBe(false);
    expect(toEnPath("/fr/guides/gs1/", false)).toBe("/guides/gs1/");
    expect(toEnPath("/fr", false)).toBe("/");
    expect(toEnPath("/fr/missing/", true)).toBe("/");
    expect(toFrPath("/", false)).toBe("/fr/");
    expect(toFrPath("/guides/gs1/", false)).toBe("/fr/guides/gs1/");
    expect(toFrPath("/fr/guides/gs1", false)).toBe("/fr/guides/gs1/");
    expect(toFrPath("/missing/", true)).toBe("/fr/");
  });
});
