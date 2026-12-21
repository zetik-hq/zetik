import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const STUDIO_BASE_URL = "https://studio.zetik.io";
export const TEMPLATE_QUERY_PARAM = "template";
export const TEMPLATE_ID_MAX_LENGTH = 128;
export const TEMPLATE_ID_PATTERN = /^[a-z0-9-]+$/;

const DEFAULT_REPO_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);

/**
 * Returns whether `value` matches the strict Studio template ID contract
 * (`[a-z0-9-]+`, 1..=128 characters).
 */
export function isValidTemplateIdFormat(value) {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    value.length <= TEMPLATE_ID_MAX_LENGTH &&
    TEMPLATE_ID_PATTERN.test(value)
  );
}

/**
 * Load canonical bundled template IDs from `<repoRoot>/templates-catalog/manifest.json`.
 * Fails closed if the manifest is missing, unreadable, malformed, empty, or contains
 * invalid or duplicate template IDs.
 */
export function loadCanonicalTemplateIds(repoRoot = DEFAULT_REPO_ROOT) {
  const manifestPath = path.join(repoRoot, "templates-catalog/manifest.json");
  let raw;
  try {
    raw = fs.readFileSync(manifestPath, "utf-8");
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Failed to read canonical template manifest at ${manifestPath}: ${message}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Invalid JSON in canonical template manifest at ${manifestPath}: ${message}`);
  }

  const templates = parsed?.templates;
  if (!Array.isArray(templates) || templates.length === 0) {
    throw new Error(
      `Canonical template manifest at ${manifestPath} must contain a non-empty "templates" array.`,
    );
  }

  const ids = new Set();
  for (const entry of templates) {
    const id = entry?.id;
    if (!isValidTemplateIdFormat(id)) {
      throw new Error(
        `Invalid template ID ${JSON.stringify(id)} in ${manifestPath}.`,
      );
    }
    if (ids.has(id)) {
      throw new Error(
        `Duplicate template ID "${id}" in ${manifestPath}.`,
      );
    }
    ids.add(id);
  }

  return ids;
}

/**
 * Build the "Open in Studio" href for a docs page.
 * Returns bare `https://studio.zetik.io` when `templateId` is absent, or
 * `https://studio.zetik.io/?template=<id>` when valid (and present in `allowedIds` if provided).
 */
export function buildStudioTemplateHref(templateId, allowedIds) {
  if (templateId === undefined) {
    return STUDIO_BASE_URL;
  }
  if (!isValidTemplateIdFormat(templateId)) {
    throw new Error(`Invalid Studio templateId: ${JSON.stringify(templateId)}`);
  }
  if (allowedIds !== undefined && !allowedIds.has(templateId)) {
    throw new Error(`Unknown Studio templateId not in canonical catalog: "${templateId}"`);
  }
  return `${STUDIO_BASE_URL}/?${TEMPLATE_QUERY_PARAM}=${encodeURIComponent(templateId)}`;
}
