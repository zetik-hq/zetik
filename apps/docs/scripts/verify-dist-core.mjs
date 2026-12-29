import fs from "node:fs";
import path from "node:path";
import {
  PORTAL_RELEASES_ORIGIN,
  buildDocsArchiveUrl,
  isValidDocsArchiveUrl,
  readDocsPackageVersion,
} from "./docs-archive.mjs";
import { verifyPortalUrls } from "./portal-urls.mjs";
import {
  STUDIO_BASE_URL,
  TEMPLATE_QUERY_PARAM,
  isValidTemplateIdFormat,
  loadCanonicalTemplateIds,
} from "./template-catalog.mjs";

const REQUIRED_ECOSYSTEM_URLS = [
  PORTAL_RELEASES_ORIGIN,
  STUDIO_BASE_URL,
  "https://github.com/zetik-hq/zetik",
];

// `&amp;` goes last: decoded first, it would turn `&amp;lt;` into `&lt;` and then into `<`.
function decodeHtmlAttrEntities(value) {
  return value
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

function validateStudioHref(rawHref, relHtml, allowedTemplateIds, errors, strictTocCard) {
  const decoded = decodeHtmlAttrEntities(rawHref.trim());
  let parsed;
  try {
    parsed = new URL(decoded);
  } catch {
    return false;
  }
  if (parsed.origin !== STUDIO_BASE_URL) {
    return false;
  }
  const templateValues = parsed.searchParams.getAll(TEMPLATE_QUERY_PARAM);
  if (parsed.hash.startsWith("#ir=") && templateValues.length === 0) {
    return false;
  }
  if (strictTocCard) {
    if (decoded === STUDIO_BASE_URL) {
      return false;
    }
    const keys = Array.from(parsed.searchParams.keys());
    if (keys.length === 0 || keys.some((key) => key !== TEMPLATE_QUERY_PARAM)) {
      errors.push(`unexpected TOC Studio link in ${relHtml}: ${decoded}`);
      return false;
    }
  } else if (templateValues.length === 0) {
    return false;
  }

  if (templateValues.length !== 1) {
    errors.push(`duplicate template query parameter in ${relHtml}: ${decoded}`);
    return false;
  }

  const templateId = templateValues[0];
  if (!isValidTemplateIdFormat(templateId)) {
    errors.push(`invalid Studio template query parameter in ${relHtml}: ${decoded}`);
    return false;
  }
  if (allowedTemplateIds !== null && !allowedTemplateIds.has(templateId)) {
    errors.push(`unknown Studio templateId in ${relHtml}: ${decoded}`);
    return false;
  }
  return true;
}

function collectFiles(rootDir, predicate) {
  const results = [];
  if (!fs.existsSync(rootDir)) return results;
  const stack = [rootDir];
  while (stack.length > 0) {
    const cur = stack.pop();
    for (const entry of fs.readdirSync(cur, { withFileTypes: true })) {
      const full = path.join(cur, entry.name);
      if (entry.isDirectory()) {
        stack.push(full);
      } else if (entry.isFile() && predicate(full)) {
        results.push(full);
      }
    }
  }
  return results.sort();
}

function listMarkdownSlugs(dirPath, filterRegex = /\.md$/) {
  if (!fs.existsSync(dirPath)) return [];
  return fs
    .readdirSync(dirPath)
    .filter((f) => filterRegex.test(f))
    .sort()
    .map((f) => f.slice(0, -3));
}

function internalTargetExists(distDir, hrefPath) {
  const decoded = decodeURIComponent(hrefPath);
  const clean = decoded.replace(/^\/+/, "");
  if (!clean) {
    return fs.existsSync(path.join(distDir, "index.html"));
  }
  const direct = path.join(distDir, clean);
  if (fs.existsSync(direct) && fs.statSync(direct).isFile()) {
    return true;
  }
  const asIndex = path.join(distDir, clean, "index.html");
  if (fs.existsSync(asIndex) && fs.statSync(asIndex).isFile()) {
    return true;
  }
  return false;
}

function extractTestIdHrefs(html, testId) {
  const results = [];
  const anchorRe = /<a\b[^>]*>/gi;
  const hrefRe = /\bhref=["']([^"']+)["']/i;
  const testIdRe = new RegExp(`\\bdata-testid=["']${testId}["']`, "i");
  let match;
  while ((match = anchorRe.exec(html)) !== null) {
    const tag = match[0];
    if (!testIdRe.test(tag)) {
      continue;
    }
    const hrefMatch = hrefRe.exec(tag);
    if (hrefMatch) {
      results.push(decodeHtmlAttrEntities(hrefMatch[1].trim()));
    }
  }
  return results;
}

function validateDocsArchiveHref(rawHref, relHtml, expectedVersion, expectedUrl, errors) {
  const decoded = decodeHtmlAttrEntities(rawHref.trim());
  if (!isValidDocsArchiveUrl(decoded, expectedVersion)) {
    errors.push(
      `invalid or stale offline docs archive URL in ${relHtml}: ${decoded} (expected ${expectedUrl})`,
    );
    return false;
  }
  return true;
}

/**
 * Verify the built `apps/docs/dist` static site:
 * - EN (`/`) and FR (`/fr/`) landing pages exist and link back to zetik.io, studio.zetik.io, and GitHub.
 * - Offline Pagefind search index assets exist.
 * - Synced `docs/migrate/*.md` pages are built as non-redirect pages for EN and FR, and zero rendered ADR or internal runbook pages remain under `ops/`, `fr/ops/`, `adr/`, or `fr/adr/`.
 * - Zero broken internal `<a href="/...">` and `<link href="/...">` targets across all built HTML files.
 * - Valid Studio `?template=<id>` links against `templates-catalog/manifest.json` (and bare `https://studio.zetik.io` when absent in TOC cards).
 * - Version-pinned canonical offline documentation archive URL exposed on EN/FR home pages and footer.
 * - Every URL in the committed snapshot fixture (`apps/docs/src/fixtures/portal-urls.json`) resolves directly or via redirect.
 */
export function verifyDist({ distDir, repoRoot }) {
  const errors = [];

  if (!fs.existsSync(distDir)) {
    return {
      htmlFileCount: 0,
      checkedInternalLinks: 0,
      checkedTemplateLinks: 0,
      checkedArchiveLinks: 0,
      checkedPortalUrls: 0,
      errors: [`dist directory missing: ${distDir}`],
    };
  }

  let allowedTemplateIds = null;
  try {
    allowedTemplateIds = loadCanonicalTemplateIds(repoRoot);
  } catch (err) {
    errors.push(err instanceof Error ? err.message : String(err));
  }

  let expectedDocsVersion = null;
  let expectedArchiveUrl = null;
  try {
    expectedDocsVersion = readDocsPackageVersion(path.join(repoRoot, "apps/docs"));
    expectedArchiveUrl = buildDocsArchiveUrl(expectedDocsVersion);
  } catch (err) {
    errors.push(err instanceof Error ? err.message : String(err));
  }

  let checkedArchiveLinks = 0;

  for (const landingRel of ["index.html", "fr/index.html"]) {
    const full = path.join(distDir, landingRel);
    if (!fs.existsSync(full)) {
      errors.push(`missing required landing page: ${landingRel}`);
    } else {
      const html = fs.readFileSync(full, "utf-8");
      for (const url of REQUIRED_ECOSYSTEM_URLS) {
        if (!html.includes(url)) {
          errors.push(`${landingRel} is missing ecosystem link: ${url}`);
        }
      }
      if (expectedArchiveUrl !== null && expectedDocsVersion !== null) {
        const homeArchiveHrefs = extractTestIdHrefs(html, "home-offline-docs-link");
        if (homeArchiveHrefs.length === 0) {
          errors.push(`${landingRel} is missing home-offline-docs-link anchor`);
        }
        for (const href of homeArchiveHrefs) {
          if (
            validateDocsArchiveHref(
              href,
              landingRel,
              expectedDocsVersion,
              expectedArchiveUrl,
              errors,
            )
          ) {
            checkedArchiveLinks += 1;
          }
        }
        const footerArchiveHrefs = extractTestIdHrefs(html, "footer-offline-docs-link");
        if (footerArchiveHrefs.length === 0) {
          errors.push(`${landingRel} is missing footer-offline-docs-link anchor`);
        }
      }
    }
  }

  for (const pfRel of ["pagefind/pagefind.js", "pagefind/pagefind-entry.json"]) {
    if (!fs.existsSync(path.join(distDir, pfRel))) {
      errors.push(`missing offline Pagefind asset: ${pfRel}`);
    }
  }

  const migrateSlugs = listMarkdownSlugs(path.join(repoRoot, "docs/migrate"));
  for (const slug of migrateSlugs) {
    for (const rel of [
      `migrate/${slug}/index.html`,
      `fr/migrate/${slug}/index.html`,
    ]) {
      const fullPath = path.join(distDir, rel);
      if (!fs.existsSync(fullPath)) {
        errors.push(`missing synced migrate page: ${rel}`);
      } else {
        const migHtml = fs.readFileSync(fullPath, "utf-8");
        if (/http-equiv=["']refresh["']/i.test(migHtml)) {
          errors.push(`synced migrate page must not be a redirect stub: ${rel}`);
        }
      }
    }
  }

  for (const removedDir of ["ops", "fr/ops", "adr", "fr/adr"]) {
    const removedHtmlFiles = collectFiles(
      path.join(distDir, removedDir),
      (f) => f.endsWith(".html"),
    );
    for (const htmlFile of removedHtmlFiles) {
      const rel = path.relative(distDir, htmlFile).replace(/\\/g, "/");
      const html = fs.readFileSync(htmlFile, "utf-8");
      if (!/http-equiv=["']refresh["']/i.test(html)) {
        errors.push(`disallowed rendered ADR or runbook page in dist: ${rel}`);
      }
    }
  }

  const htmlFiles = collectFiles(distDir, (f) => f.endsWith(".html"));
  let checkedInternalLinks = 0;
  let checkedTemplateLinks = 0;
  const hrefRe = /<(?:a|link)\b[^>]*\bhref=["']([^"']+)["']/gi;
  const tocCardRe = /<aside\b[^>]*\bdata-testid=["']toc-open-in-studio["'][^>]*>([\s\S]*?)<\/aside>/gi;
  const anchorHrefRe = /<a\b[^>]*\bhref=["']([^"']+)["']/gi;

  for (const htmlFile of htmlFiles) {
    const relHtml = path.relative(distDir, htmlFile).replace(/\\/g, "/");
    const html = fs.readFileSync(htmlFile, "utf-8");

    const isRedirectStub = /http-equiv=["']refresh["']/i.test(html);
    if (!isRedirectStub) {
      const footerCount = (html.match(/<footer\b/gi) ?? []).length;
      if (footerCount !== 1) {
        errors.push(`expected exactly 1 <footer> landmark in ${relHtml}, found ${footerCount}`);
      }
      const mainCount = (html.match(/<main\b/gi) ?? []).length;
      if (mainCount !== 1) {
        errors.push(`expected exactly 1 <main> landmark in ${relHtml}, found ${mainCount}`);
      }
      const h1Count = (html.match(/<h1\b/gi) ?? []).length;
      if (h1Count !== 1) {
        errors.push(`expected exactly 1 <h1> heading in ${relHtml}, found ${h1Count}`);
      }
      const footerHrefs = extractTestIdHrefs(html, "footer-offline-docs-link");
      if (expectedArchiveUrl !== null && expectedDocsVersion !== null) {
        for (const href of footerHrefs) {
          if (
            validateDocsArchiveHref(
              href,
              relHtml,
              expectedDocsVersion,
              expectedArchiveUrl,
              errors,
            )
          ) {
            checkedArchiveLinks += 1;
          }
        }
      }
    }

    const checkedTocHrefs = new Set();
    let tocMatch;
    while ((tocMatch = tocCardRe.exec(html)) !== null) {
      const cardInner = tocMatch[1];
      let aMatch;
      anchorHrefRe.lastIndex = 0;
      while ((aMatch = anchorHrefRe.exec(cardInner)) !== null) {
        const rawHref = aMatch[1].trim();
        checkedTocHrefs.add(rawHref);
        if (validateStudioHref(rawHref, relHtml, allowedTemplateIds, errors, true)) {
          checkedTemplateLinks += 1;
        }
      }
    }

    let match;
    while ((match = hrefRe.exec(html)) !== null) {
      const rawHref = match[1].trim();
      if (!rawHref.startsWith("/") || rawHref.startsWith("//")) {
        const decodedHref = decodeHtmlAttrEntities(rawHref);
        let parsedHref = null;
        try {
          parsedHref = new URL(decodedHref);
        } catch {
          parsedHref = null;
        }
        if (
          parsedHref !== null &&
          parsedHref.origin === STUDIO_BASE_URL &&
          !checkedTocHrefs.has(rawHref) &&
          validateStudioHref(rawHref, relHtml, allowedTemplateIds, errors, false)
        ) {
          checkedTemplateLinks += 1;
        } else if (
          parsedHref !== null &&
          expectedArchiveUrl !== null &&
          expectedDocsVersion !== null &&
          parsedHref.origin === PORTAL_RELEASES_ORIGIN &&
          parsedHref.pathname.startsWith("/releases/") &&
          decodedHref.includes("zetik-docs-")
        ) {
          validateDocsArchiveHref(
            rawHref,
            relHtml,
            expectedDocsVersion,
            expectedArchiveUrl,
            errors,
          );
        }
        continue;
      }
      checkedInternalLinks += 1;
      const withoutQueryOrHash = rawHref.split(/[?#]/, 1)[0];
      if (!internalTargetExists(distDir, withoutQueryOrHash)) {
        errors.push(`broken internal link in ${relHtml}: ${rawHref}`);
      }
    }
  }

  const portalUrlsResult = verifyPortalUrls({ distDir, repoRoot });
  errors.push(...portalUrlsResult.errors);

  return {
    htmlFileCount: htmlFiles.length,
    checkedInternalLinks,
    checkedTemplateLinks,
    checkedArchiveLinks,
    checkedPortalUrls: portalUrlsResult.checkedUrls,
    errors,
  };
}
