import type { PDFFont } from "pdf-lib";

/**
 * Replaces non-WinAnsi characters so `pdf-lib` StandardFonts never throw.
 */
export function toWinAnsiSafe(text: string): string {
  return text
    .replace(/\u20ac/g, "EUR")
    .replace(/\u2014|\u2013/g, "-")
    .replace(/\u2026/g, "...")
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

/** Splits text on spaces so that each line fits `maxWidth`. Amounts and French punctuation stay whole. */
export function wrapText(text: string, font: PDFFont, size: number, maxWidth: number): string[] {
  const glued = toWinAnsiSafe(text)
    .replace(/(\d) (?=\d{3}(?!\d))/g, "$1\u00a0")
    .replace(/ (?=(?:[:;!%]|EUR\b))/g, "\u00a0")
    .replace(/\bEUR (?=\d)/g, "EUR\u00a0");
  const lines: string[] = [];
  let line = "";
  for (const word of glued.split(" ")) {
    const candidate = line ? `${line} ${word}` : word;
    if (line && font.widthOfTextAtSize(candidate.replace(/\u00a0/g, " "), size) > maxWidth) {
      lines.push(line);
      line = word;
    } else {
      line = candidate;
    }
  }
  lines.push(line);
  return lines.map((wrapped) => wrapped.replace(/\u00a0/g, " "));
}
