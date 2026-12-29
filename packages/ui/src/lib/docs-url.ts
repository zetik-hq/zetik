import type { Locale } from "../i18n/index.js";
import { trimEndChars } from "./trim-chars.js";

/**
 * Builds a locale-aware external documentation URL from an optional `VITE_DOCS_URL`
 * origin/base string (`<base>/` in EN, `<base>/fr/` in FR), or returns `null` when
 * unset, blank, or using a non-HTTP(S) scheme.
 */
export function buildLocalizedDocsUrl(
  docsUrl: string | undefined,
  locale: Locale,
): string | null {
  const trimmed = (docsUrl ?? "").trim();
  if (!trimmed) {
    return null;
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }

  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return null;
  }

  const base = trimEndChars(`${parsed.origin}${parsed.pathname}`, "/");
  return locale === "fr" ? `${base}/fr/` : `${base}/`;
}
