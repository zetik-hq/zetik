import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  PORTAL_URLS_FIXTURE_REL,
  collectBuiltPortalUrls,
  loadPortalUrlsFixture,
  verifyPortalUrls,
} from "../scripts/portal-urls.mjs";
import { redirects } from "./redirects.mjs";

const DOCS_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const REPO_ROOT = path.resolve(DOCS_ROOT, "../..");

function writeFile(filePath: string, content: string): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, "utf-8");
}

function writeFixture(repoRoot: string, urls: string[]): void {
  writeFile(path.join(repoRoot, PORTAL_URLS_FIXTURE_REL), `${JSON.stringify(urls, null, 2)}\n`);
}

describe("portal-urls snapshot and redirect verification", () => {
  it("collects sorted EN and FR route URLs from built HTML while excluding 404.html", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-collect-"));
    try {
      writeFile(path.join(tmp, "index.html"), "<html></html>");
      writeFile(path.join(tmp, "404.html"), "<html></html>");
      writeFile(path.join(tmp, "fr/index.html"), "<html></html>");
      writeFile(path.join(tmp, "tutorials/studio-quickstart/index.html"), "<html></html>");
      writeFile(path.join(tmp, "fr/tutorials/studio-quickstart/index.html"), "<html></html>");
      writeFile(path.join(tmp, "pagefind/pagefind.js"), "// ignore");

      expect(collectBuiltPortalUrls(tmp)).toEqual([
        "/",
        "/fr/",
        "/fr/tutorials/studio-quickstart/",
        "/tutorials/studio-quickstart/",
      ]);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails and names every fixture URL that neither exists nor redirects", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-missing-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeFixture(repoRoot, ["/", "/fr/", "/tutorials/removed-page/"]);
      writeFile(path.join(distDir, "index.html"), "<html><body>Home</body></html>");
      writeFile(path.join(distDir, "fr/index.html"), "<html><body>Accueil</body></html>");

      const result = verifyPortalUrls({ distDir, repoRoot });
      expect(result.checkedUrls).toBe(3);
      expect(result.directCount).toBe(2);
      expect(result.redirectCount).toBe(0);
      expect(result.errors).toHaveLength(1);
      expect(result.errors[0]).toContain("/tutorials/removed-page/");
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("follows valid static meta-refresh redirects including chains and fragments, and rejects broken redirects", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-redirects-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeFixture(repoRoot, [
        "/old-single/",
        "/old-chain/",
        "/old-hash/",
        "/old-attrs/",
        "/old-external/",
        "/old-broken-target/",
        "/old-malformed/",
        "/old-loop-a/",
        "/old-too-deep/",
        "/old-js/",
      ]);

      const pageHtml = "<html><body>Target</body></html>";
      writeFile(path.join(distDir, "target/index.html"), pageHtml);
      writeFile(
        path.join(distDir, "old-single/index.html"),
        '<!doctype html><meta http-equiv="refresh" content="0;url=/target/">',
      );
      writeFile(
        path.join(distDir, "old-chain/index.html"),
        '<meta http-equiv="refresh" content="0;url=/mid/">',
      );
      writeFile(
        path.join(distDir, "mid/index.html"),
        '<meta http-equiv="refresh" content="0;url=../target/">',
      );
      writeFile(
        path.join(distDir, "old-hash/index.html"),
        '<meta http-equiv="refresh" content="0;url=/target/?ref=1#section">',
      );
      writeFile(
        path.join(distDir, "old-attrs/index.html"),
        "<meta content='2; url=/target/' http-equiv='REFRESH'>",
      );
      writeFile(
        path.join(distDir, "old-external/index.html"),
        '<meta http-equiv="refresh" content="0;url=https://github.com/zetik-hq/zetik">',
      );
      writeFile(
        path.join(distDir, "old-broken-target/index.html"),
        '<meta http-equiv="refresh" content="0;url=/missing-dest/">',
      );
      writeFile(
        path.join(distDir, "old-malformed/index.html"),
        '<meta http-equiv="refresh" content="0">',
      );
      writeFile(
        path.join(distDir, "old-loop-a/index.html"),
        '<meta http-equiv="refresh" content="0;url=/old-loop-b/">',
      );
      writeFile(
        path.join(distDir, "old-loop-b/index.html"),
        '<meta http-equiv="refresh" content="0;url=/old-loop-a/">',
      );
      writeFile(
        path.join(distDir, "old-too-deep/index.html"),
        '<meta http-equiv="refresh" content="0;url=/hop-1/">',
      );
      for (let i = 1; i <= 11; i += 1) {
        writeFile(
          path.join(distDir, `hop-${i}/index.html`),
          `<meta http-equiv="refresh" content="0;url=/hop-${i + 1}/">`,
        );
      }
      writeFile(path.join(distDir, "hop-12/index.html"), pageHtml);
      writeFile(
        path.join(distDir, "old-js/index.html"),
        '<meta http-equiv="refresh" content="0;url=javascript:alert(1)">',
      );

      const result = verifyPortalUrls({ distDir, repoRoot });
      expect(result.checkedUrls).toBe(10);
      expect(result.directCount).toBe(0);
      expect(result.redirectCount).toBe(5);
      expect(result.errors).toHaveLength(5);
      expect(result.errors.some((e) => e.includes("/old-broken-target/") && e.includes("/missing-dest/"))).toBe(true);
      expect(result.errors.some((e) => e.includes("/old-malformed/"))).toBe(true);
      expect(result.errors.some((e) => e.includes("/old-loop-a/") && e.includes("cycle"))).toBe(true);
      expect(result.errors.some((e) => e.includes("/old-too-deep/") && e.includes("10 hops"))).toBe(true);
      expect(result.errors.some((e) => e.includes("/old-js/") && e.includes("disallowed redirect scheme"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("decodes the entities of a redirect target only once", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-entities-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      writeFixture(repoRoot, ["/old-entity/"]);
      writeFile(
        path.join(distDir, "old-entity/index.html"),
        '<meta http-equiv="refresh" content="0;url=/a&amp;lt;b/">',
      );
      writeFile(path.join(distDir, "a&lt;b/index.html"), "<html><body>Target</body></html>");

      const result = verifyPortalUrls({ distDir, repoRoot });
      expect(result.errors).toEqual([]);
      expect(result.redirectCount).toBe(1);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails closed when the fixture is missing, malformed, empty, duplicated, or contains invalid entries", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-fixture-"));
    try {
      const missingRepo = path.join(tmp, "missing");
      expect(() => loadPortalUrlsFixture(missingRepo)).toThrow(/portal URL snapshot fixture/i);

      for (const [name, content] of [
        ["bad-json", "{not json"],
        ["empty", "[]"],
        ["duplicate", JSON.stringify(["/", "/"])],
        ["no-slash", JSON.stringify(["guides/a/"])],
        ["protocol-relative", JSON.stringify(["//example.com/"])],
        ["query", JSON.stringify(["/guides/a/?x=1"])],
        ["hash", JSON.stringify(["/guides/a/#top"])],
        ["not-found", JSON.stringify(["/404.html"])],
      ] as const) {
        const repoRoot = path.join(tmp, name);
        writeFile(path.join(repoRoot, PORTAL_URLS_FIXTURE_REL), content);
        expect(() => loadPortalUrlsFixture(repoRoot), `expected ${name} to fail`).toThrow();
      }
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("commits a valid sorted bilingual portal URL fixture and wires the single redirect map into astro.config.mjs", () => {
    const urls = loadPortalUrlsFixture(REPO_ROOT);
    const sorted = [...urls].sort();
    expect(urls).toEqual(sorted);
    expect(urls).toContain("/");
    expect(urls).toContain("/fr/");
    expect(urls.some((u) => !u.startsWith("/fr/"))).toBe(true);
    expect(urls.some((u) => u.startsWith("/fr/"))).toBe(true);
    expect(urls).not.toContain("/404.html");

    const astroConfig = fs.readFileSync(path.join(DOCS_ROOT, "astro.config.mjs"), "utf-8");
    expect(astroConfig).toContain('import { redirects } from "./src/redirects.mjs";');
    expect(astroConfig).toContain("redirects,");
    expect(redirects).toBeTypeOf("object");
    expect(redirects).not.toBeNull();
  });

  it("redirects every removed /adr/ and /ops/ fixture URL to internal /contribute/ routes", () => {
    const urls = loadPortalUrlsFixture(REPO_ROOT);
    const removed = urls.filter((u) => /^\/(?:fr\/)?(?:adr|ops)\//.test(u));
    expect(removed.length).toBe(52);

    const map = redirects as Record<string, string | { destination: string }>;
    for (const url of removed) {
      const entry = map[url];
      expect(entry, `missing redirect for ${url}`).toBeDefined();
      const target = typeof entry === "string" ? entry : entry?.destination;
      const expected = url.startsWith("/fr/") ? "/fr/contribute/" : "/contribute/";
      expect(target, `expected ${url} to redirect internally to ${expected}`).toBe(expected);
    }
  });

  it("rejects symlinks escaping distDir and broken symlinks", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-portal-urls-symlink-"));
    try {
      const repoRoot = path.join(tmp, "repo");
      const distDir = path.join(tmp, "dist");
      const outsideFile = path.join(tmp, "outside.html");
      writeFile(outsideFile, "<html><body>Secret</body></html>");
      writeFile(path.join(distDir, "ok/index.html"), "<html><body>OK</body></html>");
      fs.mkdirSync(path.join(distDir, "escape"), { recursive: true });
      fs.symlinkSync(outsideFile, path.join(distDir, "escape/index.html"));
      fs.mkdirSync(path.join(distDir, "broken"), { recursive: true });
      fs.symlinkSync(path.join(tmp, "nonexistent.html"), path.join(distDir, "broken/index.html"));
      writeFixture(repoRoot, ["/ok/", "/escape/", "/broken/"]);

      const result = verifyPortalUrls({ distDir, repoRoot });
      expect(result.checkedUrls).toBe(3);
      expect(result.directCount).toBe(1);
      expect(result.errors).toHaveLength(2);
      expect(result.errors.some((e) => e.includes("/escape/"))).toBe(true);
      expect(result.errors.some((e) => e.includes("/broken/"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
