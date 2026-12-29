import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { PORTAL_URLS_FIXTURE_REL } from "../scripts/portal-urls.mjs";
import { verifyDist } from "../scripts/verify-dist-core.mjs";

function writeFile(filePath: string, content: string): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, "utf-8");
}

function writeManifest(repoRoot: string, ids: string[]): void {
  writeFile(
    path.join(repoRoot, "templates-catalog/manifest.json"),
    JSON.stringify({
      templates: ids.map((id) => ({ id })),
    }),
  );
}

function writeDocsPkg(repoRoot: string, version = "1.2.0"): void {
  writeFile(
    path.join(repoRoot, "apps/docs/package.json"),
    JSON.stringify({ name: "@zetik/docs", version }),
  );
}

function writePortalUrls(repoRoot: string, urls: string[]): void {
  writeFile(
    path.join(repoRoot, PORTAL_URLS_FIXTURE_REL),
    `${JSON.stringify(urls, null, 2)}\n`,
  );
}

describe("verify-dist-core", () => {
  it("reports missing required routes, missing Pagefind assets, and broken internal links", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-bad-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet", "logistics-case-gs1-128"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writePortalUrls(repoRoot, ["/", "/fr/"]);
      writeFile(path.join(repoRoot, "docs/ops/runbook.md"), "# Runbook\n");
      writeFile(path.join(repoRoot, "docs/migrate/mat.md"), "# Matrix\n");
      writeFile(
        path.join(repoRoot, "docs/adr/0001-test.md"),
        "---\nstatus: accepted\n---\n# Test\n",
      );

      writeFile(
        path.join(distDir, "index.html"),
        '<html><head><link rel="icon" href="/favicon.svg"/></head><body><a href="/does-not-exist/">Broken</a></body></html>',
      );

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.length).toBeGreaterThan(0);
      expect(res.errors.some((e) => e.includes("fr/index.html"))).toBe(true);
      expect(res.errors.some((e) => e.includes("pagefind"))).toBe(true);
      expect(res.errors.some((e) => e.includes("/does-not-exist/"))).toBe(true);
      expect(res.errors.some((e) => e.includes("/favicon.svg"))).toBe(true);
      expect(res.errors.some((e) => e.includes("<footer>"))).toBe(true);
      expect(res.errors.some((e) => e.includes("<main>"))).toBe(true);
      expect(res.errors.some((e) => e.includes("<h1>"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("passes cleanly when EN/FR landing pages, Pagefind, synced routes, and links are valid", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-ok-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet", "logistics-case-gs1-128"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writeFile(path.join(repoRoot, "docs/ops/runbook.md"), "# Runbook\n");
      writeFile(path.join(repoRoot, "docs/migrate/mat.md"), "# Matrix\n");
      writeFile(
        path.join(repoRoot, "docs/adr/0001-test.md"),
        "---\nstatus: accepted\n---\n# Test\n",
      );

      const landingHtml = [
        '<html><head><link rel="icon" href="/favicon.svg"/></head><body>',
        "<main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        '<a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="home-offline-docs-link">Archive</a>',
        '<a href="/contribute/">Contribute</a>',
        '<a href="/migrate/mat/">Migration</a>',
        '</main><footer><a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="footer-offline-docs-link">Offline docs</a></footer></body></html>',
      ].join("");
      const pageHtml = "<html><body><main><h1>Page</h1></main><footer>Footer</footer></body></html>";
      const redirectToContribute =
        '<html><head><meta http-equiv="refresh" content="0;url=/contribute/"/></head></html>';
      const redirectToFrContribute =
        '<html><head><meta http-equiv="refresh" content="0;url=/fr/contribute/"/></head></html>';
      const guideWithTemplateHtml = [
        "<html><body><main><h1>Guide</h1>",
        '<aside data-testid="toc-open-in-studio"><a href="https://studio.zetik.io/?template=logistics-gs1-a5-pallet">Open in Studio</a></aside>',
        '<aside data-testid="toc-open-in-studio"><a href="https://studio.zetik.io">Open in Studio</a></aside>',
        "</main><footer>Footer</footer></body></html>",
      ].join("");

      writeFile(path.join(distDir, "favicon.svg"), "<svg></svg>");
      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "contribute/index.html"), pageHtml);
      writeFile(path.join(distDir, "fr/contribute/index.html"), pageHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "ops/runbook/index.html"), redirectToContribute);
      writeFile(path.join(distDir, "fr/ops/runbook/index.html"), redirectToFrContribute);
      writeFile(path.join(distDir, "migrate/mat/index.html"), pageHtml);
      writeFile(path.join(distDir, "fr/migrate/mat/index.html"), pageHtml);
      writeFile(path.join(distDir, "adr/index.html"), redirectToContribute);
      writeFile(path.join(distDir, "fr/adr/index.html"), redirectToFrContribute);
      writeFile(path.join(distDir, "adr/0001-test/index.html"), redirectToContribute);
      writeFile(path.join(distDir, "fr/adr/0001-test/index.html"), redirectToFrContribute);
      writeFile(path.join(distDir, "tutorials/demo/index.html"), guideWithTemplateHtml);
      writeFile(
        path.join(distDir, "old/index.html"),
        '<html><head><meta http-equiv="refresh" content="0;url=/contribute/"/></head></html>',
      );
      writePortalUrls(repoRoot, ["/", "/fr/", "/ops/runbook/", "/adr/", "/old/"]);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors).toEqual([]);
      expect(res.htmlFileCount).toBe(14);
      expect(res.checkedInternalLinks).toBeGreaterThanOrEqual(4);
      expect(res.checkedTemplateLinks).toBe(1);
      expect(res.checkedArchiveLinks).toBe(4);
      expect(res.checkedPortalUrls).toBe(5);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("flags duplicate footer landmarks on generated pages", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-footer-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writePortalUrls(repoRoot, ["/", "/fr/"]);
      const landingHtml = [
        '<html><body><main><h1>Docs</h1>',
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        "</main><footer>One</footer><footer>Two</footer></body></html>",
      ].join("");

      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "adr/index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/adr/index.html"), landingHtml);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("expected exactly 1 <footer> landmark in index.html, found 2"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("rejects invalid, empty, duplicate, or unknown ?template= Studio links and extra TOC query params", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-tpl-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet", "logistics-case-gs1-128"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writePortalUrls(repoRoot, ["/", "/fr/"]);

      const landingHtml = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        '<a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="home-offline-docs-link">Archive</a>',
        '</main><footer><a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="footer-offline-docs-link">Offline docs</a></footer></body></html>',
      ].join("");

      const badLinksHtml = [
        "<html><body><main><h1>Bad Links</h1>",
        '<a href="https://studio.zetik.io/?template=does-not-exist">Unknown</a>',
        '<a href="https://studio.zetik.io/?template=">Empty</a>',
        '<a href="https://studio.zetik.io/?template=LOGISTICS-GS1-A5-PALLET">Uppercase</a>',
        '<a href="https://studio.zetik.io/?template=logistics-gs1-a5-pallet&amp;template=logistics-case-gs1-128">Dup</a>',
        '<a href="HTTPS://STUDIO.ZETIK.IO:443/?template=unknown-upper-host">UpperHost</a>',
        '<a href="https://studio.zetik.io/?template=bad-with-ir#ir=abc">TemplateWithIr</a>',
        '<a href="https://studio.zetik.io/#ir=abc">IrOnly</a>',
        '<a href="https://studio.zetik.io/?template=double-escaped&amp;lt;id">DoubleEscaped</a>',
        '<aside data-testid="toc-open-in-studio"><a href="https://studio.zetik.io/?template=logistics-gs1-a5-pallet&amp;extra=1">Extra</a></aside>',
        '<aside data-testid="toc-open-in-studio"><a href="https://studio.zetik.io/?foo=bar">OtherParam</a></aside>',
        '<aside data-testid="toc-open-in-studio"><a href="https://studio.zetik.io/">TrailingSlash</a></aside>',
        "</main><footer>Footer</footer></body></html>",
      ].join("");

      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "adr/index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/adr/index.html"), landingHtml);
      writeFile(path.join(distDir, "guides/bad/index.html"), badLinksHtml);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("does-not-exist"))).toBe(true);
      expect(res.errors.some((e) => e.includes("?template="))).toBe(true);
      expect(res.errors.some((e) => e.includes("LOGISTICS-GS1-A5-PALLET"))).toBe(true);
      expect(res.errors.some((e) => e.includes("duplicate template"))).toBe(true);
      expect(res.errors.some((e) => e.includes("unknown-upper-host"))).toBe(true);
      expect(res.errors.some((e) => e.includes("bad-with-ir"))).toBe(true);
      expect(res.errors.some((e) => e.endsWith("?template=double-escaped&lt;id"))).toBe(true);
      expect(res.errors.some((e) => e.includes("#ir=abc") && !e.includes("bad-with-ir"))).toBe(false);
      expect(res.errors.some((e) => e.includes("extra=1"))).toBe(true);
      expect(res.errors.some((e) => e.includes("foo=bar"))).toBe(true);
      expect(res.errors.some((e) => e.includes("https://studio.zetik.io/"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails closed when templates-catalog/manifest.json is missing", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-nomanifest-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writePortalUrls(repoRoot, ["/", "/fr/"]);
      const landingHtml = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        "</main><footer>Footer</footer></body></html>",
      ].join("");

      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "adr/index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/adr/index.html"), landingHtml);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("manifest.json"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("rejects missing, stale-version, or non-canonical offline docs archive links", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-arch-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writePortalUrls(repoRoot, ["/", "/fr/"]);

      const missingHomeLink = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        "</main><footer>Footer</footer></body></html>",
      ].join("");
      const staleFrHtml = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        '<a href="https://zetik.io/releases/v1.1.0/zetik-docs-1.1.0.tar.gz" data-testid="home-offline-docs-link">Archive</a>',
        '</main><footer><a href="https://cdn.example.com/zetik-docs-1.2.0.tar.gz" data-testid="footer-offline-docs-link">Bad</a></footer></body></html>',
      ].join("");
      const mismatchedPageHtml = [
        "<html><body><main><h1>Page</h1>",
        '<a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.1.0.tar.gz">Mismatch</a>',
        '<a href="HTTPS://ZETIK.IO:443/releases/v1.1.0/zetik-docs-1.1.0.tar.gz">UpperArchive</a>',
        "</main><footer>Footer</footer></body></html>",
      ].join("");

      writeFile(path.join(distDir, "index.html"), missingHomeLink);
      writeFile(path.join(distDir, "fr/index.html"), staleFrHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "adr/index.html"), mismatchedPageHtml);
      writeFile(path.join(distDir, "fr/adr/index.html"), mismatchedPageHtml);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("index.html is missing home-offline-docs-link"))).toBe(true);
      expect(res.errors.some((e) => e.includes("index.html is missing footer-offline-docs-link"))).toBe(true);
      expect(res.errors.some((e) => e.includes("zetik-docs-1.1.0.tar.gz"))).toBe(true);
      expect(res.errors.some((e) => e.includes("cdn.example.com"))).toBe(true);
      expect(res.errors.some((e) => e.includes("v1.2.0/zetik-docs-1.1.0.tar.gz"))).toBe(true);
      expect(res.errors.some((e) => e.includes("HTTPS://ZETIK.IO:443/releases/v1.1.0/zetik-docs-1.1.0.tar.gz"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails when a URL in the committed portal URL fixture is missing and names it", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-missing-url-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writePortalUrls(repoRoot, ["/", "/fr/", "/fr/guides/dropped-page/"]);

      const landingHtml = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        '<a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="home-offline-docs-link">Archive</a>',
        '</main><footer><a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="footer-offline-docs-link">Offline docs</a></footer></body></html>',
      ].join("");

      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "adr/index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/adr/index.html"), landingHtml);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("/fr/guides/dropped-page/"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("rejects rendered (non-redirect) ADR and ops pages while requiring non-redirect migrate pages", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-verify-dist-no-adr-ops-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeManifest(repoRoot, ["logistics-gs1-a5-pallet"]);
      writeDocsPkg(repoRoot, "1.2.0");
      writeFile(path.join(repoRoot, "docs/migrate/mat.md"), "# Matrix\n");
      writePortalUrls(repoRoot, ["/", "/fr/"]);

      const landingHtml = [
        "<html><body><main><h1>Docs</h1>",
        '<a href="https://zetik.io">Web</a>',
        '<a href="https://studio.zetik.io">Studio</a>',
        '<a href="https://github.com/zetik-hq/zetik">GitHub</a>',
        '<a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="home-offline-docs-link">Archive</a>',
        '</main><footer><a href="https://zetik.io/releases/v1.2.0/zetik-docs-1.2.0.tar.gz" data-testid="footer-offline-docs-link">Offline docs</a></footer></body></html>',
      ].join("");
      const renderedPage = "<html><body><main><h1>Rendered</h1></main><footer>Footer</footer></body></html>";
      const redirectPage = '<html><head><meta http-equiv="refresh" content="0;url=/contribute/"/></head></html>';

      writeFile(path.join(distDir, "index.html"), landingHtml);
      writeFile(path.join(distDir, "fr/index.html"), landingHtml);
      writeFile(path.join(distDir, "pagefind/pagefind.js"), "// pagefind");
      writeFile(path.join(distDir, "pagefind/pagefind-entry.json"), "{}");
      writeFile(path.join(distDir, "ops/cold-root-ceremony/index.html"), renderedPage);
      writeFile(path.join(distDir, "fr/adr/0001-test/index.html"), renderedPage);
      writeFile(path.join(distDir, "migrate/mat/index.html"), redirectPage);
      writeFile(path.join(distDir, "fr/migrate/mat/index.html"), renderedPage);

      const res = verifyDist({ distDir, repoRoot });
      expect(res.errors.some((e) => e.includes("ops/cold-root-ceremony/index.html"))).toBe(true);
      expect(res.errors.some((e) => e.includes("fr/adr/0001-test/index.html"))).toBe(true);
      expect(res.errors.some((e) => e.includes("migrate/mat/index.html"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
