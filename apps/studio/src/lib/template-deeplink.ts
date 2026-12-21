import { getTemplatesCatalog, type LoadedCatalogTemplate } from "./templates-catalog.js";

/** URL query parameter selecting a bundled pre-certified Studio template. */
export const TEMPLATE_QUERY_PARAM = "template";

/** Upper bound on accepted `?template=` length before pattern and allowlist checks. */
export const TEMPLATE_ID_MAX_LENGTH = 128;

const TEMPLATE_ID_PATTERN = /^[a-z0-9-]+$/;

export type TemplateDeepLinkInvalidReason = "unknown" | "malformed";

export type TemplateDeepLinkResult =
  | { status: "none" }
  | { status: "found"; template: LoadedCatalogTemplate }
  | { status: "invalid"; reason: TemplateDeepLinkInvalidReason };

let cachedTemplatesById: ReadonlyMap<string, LoadedCatalogTemplate> | null = null;
let cachedAllowedIds: ReadonlySet<string> | null = null;

function getBundledTemplatesById(): ReadonlyMap<string, LoadedCatalogTemplate> {
  if (cachedTemplatesById) {
    return cachedTemplatesById;
  }
  const map = new Map<string, LoadedCatalogTemplate>();
  for (const entry of getTemplatesCatalog().templates) {
    map.set(entry.id, entry);
  }
  cachedTemplatesById = map;
  cachedAllowedIds = new Set(map.keys());
  return map;
}

/** Returns a defensive copy of the allowlist of bundled template IDs from the 25-template catalog. */
export function getAllowedTemplateIds(): ReadonlySet<string> {
  getBundledTemplatesById();
  return new Set(cachedAllowedIds as ReadonlySet<string>);
}

/**
 * Resolves `?template=<id>` strictly client-side against the bundled catalog allowlist.
 * Zero network calls are made and raw query values are never echoed or interpolated.
 */
export function resolveTemplateDeepLink(search: string): TemplateDeepLinkResult {
  const params = new URLSearchParams(search);
  const values = params.getAll(TEMPLATE_QUERY_PARAM);
  if (values.length === 0) {
    return { status: "none" };
  }
  if (values.length > 1) {
    return { status: "invalid", reason: "malformed" };
  }

  const rawId = values[0] ?? "";
  if (
    rawId.length === 0 ||
    rawId.length > TEMPLATE_ID_MAX_LENGTH ||
    !TEMPLATE_ID_PATTERN.test(rawId)
  ) {
    return { status: "invalid", reason: "malformed" };
  }

  const template = getBundledTemplatesById().get(rawId);
  if (!template) {
    return { status: "invalid", reason: "unknown" };
  }
  return { status: "found", template };
}

/**
 * Removes only the `template` query parameter from `search`, preserving unrelated params.
 * Used when `#ir=` takes precedence so a later refresh restores the handed-off draft.
 */
export function stripTemplateQueryParam(search: string): string {
  const params = new URLSearchParams(search);
  if (!params.has(TEMPLATE_QUERY_PARAM)) {
    return search;
  }
  params.delete(TEMPLATE_QUERY_PARAM);
  const next = params.toString();
  return next.length > 0 ? `?${next}` : "";
}
