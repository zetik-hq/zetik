import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const PORTAL_URLS_FIXTURE_REL = "apps/docs/src/fixtures/portal-urls.json";

const DEFAULT_REPO_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);

const MAX_REDIRECT_HOPS = 10;
const INTERNAL_ORIGIN = "https://docs.invalid";

function collectHtmlFiles(rootDir) {
  const results = [];
  const stack = [rootDir];
  while (stack.length > 0) {
    const cur = stack.pop();
    for (const entry of fs.readdirSync(cur, { withFileTypes: true })) {
      const full = path.join(cur, entry.name);
      if (entry.isDirectory()) {
        stack.push(full);
      } else if (entry.isFile() && entry.name.endsWith(".html")) {
        results.push(full);
      }
    }
  }
  return results.sort();
}

// `&amp;` goes last: decoded first, it would turn `&amp;lt;` into `&lt;` and then into `<`.
function decodeHtmlAttrEntities(value) {
  return value
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

function readAttr(tag, attrName) {
  const re = new RegExp(`\\s${attrName}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, "i");
  const match = re.exec(tag);
  if (!match) {
    return null;
  }
  const raw = match[1] ?? match[2] ?? match[3] ?? "";
  return decodeHtmlAttrEntities(raw.trim());
}

/**
 * Inspect HTML for a `<meta http-equiv="refresh" content="...">` redirect tag.
 */
function parseMetaRefresh(html) {
  const metaRe = /<meta\b[^>]*>/gi;
  let match;
  while ((match = metaRe.exec(html)) !== null) {
    const tag = match[0];
    const httpEquiv = readAttr(tag, "http-equiv");
    if (httpEquiv === null || httpEquiv.toLowerCase() !== "refresh") {
      continue;
    }
    const content = readAttr(tag, "content");
    if (content === null) {
      return { isRefresh: true, target: null };
    }
    const urlMatch = /^\d+(?:\.\d+)?\s*;\s*url\s*=\s*(.+)$/i.exec(content);
    if (!urlMatch) {
      return { isRefresh: true, target: null };
    }
    const rawTarget = urlMatch[1].trim().replace(/^(['"])(.*)\1$/, "$2").trim();
    return { isRefresh: true, target: rawTarget || null };
  }
  return { isRefresh: false, target: null };
}

function isFileInside(realDistDir, candidate) {
  if (!candidate.startsWith(realDistDir + path.sep)) {
    return false;
  }
  let realCandidate;
  try {
    realCandidate = fs.realpathSync(candidate);
  } catch {
    return false;
  }
  if (!realCandidate.startsWith(realDistDir + path.sep)) {
    return false;
  }
  try {
    return fs.statSync(realCandidate).isFile();
  } catch {
    return false;
  }
}

function resolveDistHtmlFile(resolvedDistDir, urlPath) {
  let decoded;
  try {
    decoded = decodeURIComponent(urlPath);
  } catch {
    return null;
  }
  if (!decoded.startsWith("/") || decoded.includes("\0")) {
    return null;
  }
  const rel = decoded.replace(/^\/+/, "");
  if (!rel) {
    const rootIndex = path.resolve(resolvedDistDir, "index.html");
    return isFileInside(resolvedDistDir, rootIndex) ? rootIndex : null;
  }
  if (rel.endsWith("/")) {
    const asIndex = path.resolve(resolvedDistDir, rel, "index.html");
    return isFileInside(resolvedDistDir, asIndex) ? asIndex : null;
  }
  const direct = path.resolve(resolvedDistDir, rel);
  if (isFileInside(resolvedDistDir, direct)) {
    return direct;
  }
  const asIndex = path.resolve(resolvedDistDir, rel, "index.html");
  return isFileInside(resolvedDistDir, asIndex) ? asIndex : null;
}

/**
 * Walk a built `apps/docs/dist` directory and return every served route URL
 * (root-relative, trailing slash for directory index pages, excluding `404.html`).
 */
export function collectBuiltPortalUrls(distDir) {
  if (!fs.existsSync(distDir) || !fs.statSync(distDir).isDirectory()) {
    throw new Error(`Built docs dist directory missing: ${distDir}`);
  }
  const urls = [];
  for (const htmlFile of collectHtmlFiles(distDir)) {
    const rel = path.relative(distDir, htmlFile).replace(/\\/g, "/");
    if (rel === "404.html") {
      continue;
    }
    if (rel === "index.html") {
      urls.push("/");
    } else if (rel.endsWith("/index.html")) {
      urls.push(`/${rel.slice(0, -"index.html".length)}`);
    } else {
      urls.push(`/${rel}`);
    }
  }
  return urls.sort();
}

/**
 * Load and strictly validate the committed portal URL snapshot fixture.
 * Fails closed on missing file, invalid JSON, empty/non-array payload,
 * invalid paths, duplicates, query/hash suffixes, or `404.html`.
 */
export function loadPortalUrlsFixture(repoRoot = DEFAULT_REPO_ROOT) {
  const fixturePath = path.join(repoRoot, PORTAL_URLS_FIXTURE_REL);
  let raw;
  try {
    raw = fs.readFileSync(fixturePath, "utf-8");
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Failed to read portal URL snapshot fixture at ${fixturePath}: ${message}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Invalid JSON in portal URL snapshot fixture at ${fixturePath}: ${message}`);
  }

  if (!Array.isArray(parsed) || parsed.length === 0) {
    throw new Error(`Portal URL snapshot fixture at ${fixturePath} must be a non-empty array.`);
  }

  const seen = new Set();
  for (const entry of parsed) {
    if (
      typeof entry !== "string" ||
      !entry.startsWith("/") ||
      entry.startsWith("//") ||
      entry.includes("?") ||
      entry.includes("#") ||
      entry.includes("\0") ||
      entry === "/404.html"
    ) {
      throw new Error(`Invalid portal URL entry ${JSON.stringify(entry)} in ${fixturePath}.`);
    }
    if (seen.has(entry)) {
      throw new Error(`Duplicate portal URL entry "${entry}" in ${fixturePath}.`);
    }
    seen.add(entry);
  }

  return parsed;
}

/**
 * Verify every URL in the committed portal URL snapshot resolves in `distDir`,
 * either directly as an HTML page or by following static meta-refresh redirects.
 */
export function verifyPortalUrls({ distDir, repoRoot }) {
  const errors = [];
  if (!fs.existsSync(distDir) || !fs.statSync(distDir).isDirectory()) {
    return {
      checkedUrls: 0,
      directCount: 0,
      redirectCount: 0,
      errors: [`dist directory missing: ${distDir}`],
    };
  }

  let expectedUrls;
  try {
    expectedUrls = loadPortalUrlsFixture(repoRoot);
  } catch (err) {
    return {
      checkedUrls: 0,
      directCount: 0,
      redirectCount: 0,
      errors: [err instanceof Error ? err.message : String(err)],
    };
  }

  let resolvedDistDir;
  try {
    resolvedDistDir = fs.realpathSync(distDir);
  } catch (err) {
    return {
      checkedUrls: 0,
      directCount: 0,
      redirectCount: 0,
      errors: [`failed to resolve dist directory ${distDir}: ${err instanceof Error ? err.message : String(err)}`],
    };
  }
  let directCount = 0;
  let redirectCount = 0;

  for (const startUrl of expectedUrls) {
    let currentUrl = startUrl;
    const visited = new Set([currentUrl]);
    let hops = 0;
    let resolved = false;

    while (!resolved) {
      const htmlPath = resolveDistHtmlFile(resolvedDistDir, currentUrl);
      if (htmlPath === null) {
        if (hops === 0) {
          errors.push(`broken portal URL (missing page or redirect): ${startUrl}`);
        } else {
          errors.push(`broken portal URL ${startUrl} redirects to missing target: ${currentUrl}`);
        }
        break;
      }

      const html = fs.readFileSync(htmlPath, "utf-8");
      const refresh = parseMetaRefresh(html);
      if (!refresh.isRefresh) {
        if (hops === 0) {
          directCount += 1;
        } else {
          redirectCount += 1;
        }
        resolved = true;
        break;
      }

      if (refresh.target === null) {
        errors.push(`broken portal URL ${startUrl}: malformed meta-refresh redirect at ${currentUrl}`);
        break;
      }

      let nextParsed;
      try {
        nextParsed = new URL(refresh.target, `${INTERNAL_ORIGIN}${currentUrl}`);
      } catch {
        errors.push(`broken portal URL ${startUrl}: invalid redirect target ${JSON.stringify(refresh.target)}`);
        break;
      }

      if (nextParsed.origin !== INTERNAL_ORIGIN) {
        if (nextParsed.protocol === "http:" || nextParsed.protocol === "https:") {
          redirectCount += 1;
          resolved = true;
          break;
        }
        errors.push(`broken portal URL ${startUrl}: disallowed redirect scheme in ${refresh.target}`);
        break;
      }

      hops += 1;
      if (hops > MAX_REDIRECT_HOPS) {
        errors.push(`broken portal URL ${startUrl}: redirect exceeded ${MAX_REDIRECT_HOPS} hops`);
        break;
      }

      const nextPath = nextParsed.pathname;
      if (visited.has(nextPath)) {
        errors.push(`broken portal URL ${startUrl}: redirect cycle detected at ${nextPath}`);
        break;
      }
      visited.add(nextPath);
      currentUrl = nextPath;
    }
  }

  return {
    checkedUrls: expectedUrls.length,
    directCount,
    redirectCount,
    errors,
  };
}
