/**
 * Replaces non-WinAnsi characters so `pdf-lib` StandardFonts never throw.
 */
export function toWinAnsiSafe(text: string): string {
  return text
    .replace(/\u20ac/g, "EUR")
    .replace(/\u2014|\u2013/g, "-")
    .replace(/\u00d7/g, "x")
    .replace(/\u00b5|\u03bc/g, "u")
    .replace(/[^\x20-\x7e\xa0-\xff]/g, "?");
}

/**
 * Sanitizes text for WinAnsi standard fonts and truncates with `...` when longer than `maxChars`.
 */
export function truncateLine(text: string, maxChars = 92): string {
  const safe = toWinAnsiSafe(text);
  return safe.length > maxChars ? `${safe.slice(0, maxChars - 3)}...` : safe;
}
