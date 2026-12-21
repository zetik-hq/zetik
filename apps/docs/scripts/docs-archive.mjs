import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const PORTAL_RELEASES_ORIGIN = "https://zetik.io";
export const DOCS_ARCHIVE_PREFIX = "zetik-docs-";
export const DOCS_ARCHIVE_EXT = ".tar.gz";

// Matches the strict tag/version contract enforced by deploy/cloudflare/web-portal/worker.mjs.
export const DOCS_SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;

const DEFAULT_DOCS_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

/**
 * Returns whether `value` is a strict SemVer string without a leading `v` or build metadata.
 */
export function isValidDocsSemver(value) {
  return typeof value === "string" && DOCS_SEMVER_RE.test(value);
}

/**
 * Read and validate the docs package version from `<docsRoot>/package.json`.
 * Fails closed on missing file, invalid JSON, or invalid SemVer.
 */
export function readDocsPackageVersion(docsRoot = DEFAULT_DOCS_ROOT) {
  const pkgPath = path.join(docsRoot, "package.json");
  let raw;
  try {
    raw = fs.readFileSync(pkgPath, "utf-8");
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Failed to read docs package.json at ${pkgPath}: ${message}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Invalid JSON in docs package.json at ${pkgPath}: ${message}`);
  }

  const version = parsed?.version;
  if (!isValidDocsSemver(version)) {
    throw new Error(`Invalid SemVer version ${JSON.stringify(version)} in ${pkgPath}`);
  }
  return version;
}

/**
 * Return the canonical offline documentation archive filename for `version`.
 */
export function buildDocsArchiveFilename(version) {
  if (!isValidDocsSemver(version)) {
    throw new Error(`Invalid docs archive SemVer version: ${JSON.stringify(version)}`);
  }
  return `${DOCS_ARCHIVE_PREFIX}${version}${DOCS_ARCHIVE_EXT}`;
}

/**
 * Return the version-pinned canonical offline documentation archive URL.
 */
export function buildDocsArchiveUrl(version) {
  const fileName = buildDocsArchiveFilename(version);
  return `${PORTAL_RELEASES_ORIGIN}/releases/v${version}/${fileName}`;
}

/**
 * Strictly validate an offline documentation archive URL against the canonical contract.
 * When `expectedVersion` is provided, both the tag and filename must match it.
 */
export function isValidDocsArchiveUrl(rawUrl, expectedVersion) {
  if (typeof rawUrl !== "string" || !rawUrl) {
    return false;
  }
  let parsed;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (
    parsed.origin !== PORTAL_RELEASES_ORIGIN ||
    parsed.search !== "" ||
    parsed.hash !== "" ||
    parsed.username !== "" ||
    parsed.password !== ""
  ) {
    return false;
  }
  const match = /^\/releases\/v([^/]+)\/zetik-docs-([^/]+)\.tar\.gz$/.exec(
    parsed.pathname,
  );
  if (!match) {
    return false;
  }
  const [, tagVersion, fileVersion] = match;
  if (!isValidDocsSemver(tagVersion) || tagVersion !== fileVersion) {
    return false;
  }
  if (expectedVersion !== undefined && tagVersion !== expectedVersion) {
    return false;
  }
  return true;
}
