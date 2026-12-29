import { trimEndChars } from "./lib/trim-chars.js";

export interface HidScanNormalizationResult {
  raw: string;
  normalized: string;
  symbologyPrefix: string | null;
  driftDetected: boolean;
  driftHints: string[];
}

export interface NormalizeHidScanOptions {
  /** Force AZERTY top-row digit recovery even when no accented artifact is present. */
  forceAzertyDigits?: boolean;
  /** Normalize printable GS1 FNC1 group separators (`<GS>`, `~1`) to ASCII `0x1D`. */
  normalizeGs1Separators?: boolean;
  /** Strip embedded CR/LF and trim outer whitespace before normalization. */
  trim?: boolean;
}

/**
 * Maps French AZERTY unshifted top-row characters produced when a US-QWERTY USB
 * HID barcode scanner types digits `1234567890` into an AZERTY OS keyboard layout.
 */
const AZERTY_TO_QWERTY_DIGIT_ROW: Readonly<Record<string, string>> = {
  "&": "1",
  "é": "2",
  '"': "3",
  "'": "4",
  "(": "5",
  "-": "6",
  "è": "7",
  "_": "8",
  "ç": "9",
  "à": "0",
};

/** Non-parenthesis characters that unambiguously indicate French AZERTY drift. */
const AZERTY_STRONG_TRIGGERS = new Set([
  "&",
  "é",
  '"',
  "'",
  "è",
  "ç",
  "à",
  "°",
  "§",
  "µ",
  "£",
  "¨",
  "²",
]);

const AZERTY_EXTRA_PUNCTUATION: Readonly<Record<string, string>> = {
  "°": ")",
  "§": "!",
  "µ": "*",
  "£": "$",
  "¨": "^",
  "²": "`",
};

/** ISO/IEC 15424 symbology identifier prefixes emitted by industrial scanners (e.g. `]C1`, `]d2`). */
const SYMBOLOGY_PREFIX_RE = /^(\][A-Za-z][0-9])/;

/**
 * Inspects a raw USB HID keyboard-wedge scan payload, strips CR/LF and optional
 * ISO/IEC 15424 symbology prefixes (e.g. `]C1`, `]d2`), optionally normalizes
 * GS1 FNC1 group separators, and detects/repairs US-QWERTY-to-French-AZERTY
 * top-row digit and punctuation drift without corrupting clean parenthesized
 * GS1 payloads such as `(01)03760123456789(10)LOT-26-441A`.
 */
export function normalizeHidScanPayload(
  rawInput: string,
  options?: NormalizeHidScanOptions,
): HidScanNormalizationResult {
  const raw = options?.trim
    ? rawInput.replace(/\r|\n/g, "").trim()
    : trimEndChars(rawInput, "\r\n");

  if (!raw) {
    return {
      raw: "",
      normalized: "",
      symbologyPrefix: null,
      driftDetected: false,
      driftHints: [],
    };
  }

  let body = raw;
  let symbologyPrefix: string | null = null;

  const prefixMatch = SYMBOLOGY_PREFIX_RE.exec(body);
  if (prefixMatch?.[1]) {
    symbologyPrefix = prefixMatch[1];
    body = body.slice(symbologyPrefix.length);
  }

  if (options?.normalizeGs1Separators) {
    body = body.replace(/<GS>/g, "\x1d").replace(/~1/g, "\x1d");
  }

  const chars = Array.from(body);
  const hasStrongAzertyTrigger = chars.some((ch) => AZERTY_STRONG_TRIGGERS.has(ch));
  const hasParenTrigger = !body.startsWith("(") && body.includes("(");
  const hasAzertyTrigger =
    options?.forceAzertyDigits === true || hasStrongAzertyTrigger || hasParenTrigger;

  const driftHints: string[] = [];
  let normalizedChars: string[];

  if (hasAzertyTrigger) {
    let digitDriftCount = 0;
    let punctDriftCount = 0;
    normalizedChars = chars.map((ch, idx) => {
      if (ch in AZERTY_EXTRA_PUNCTUATION) {
        punctDriftCount += 1;
        return AZERTY_EXTRA_PUNCTUATION[ch] ?? ch;
      }
      if (ch in AZERTY_TO_QWERTY_DIGIT_ROW) {
        // Keep literal hyphens/underscores when surrounded by ASCII letters (e.g. `OF-2026`).
        if (ch === "-" || ch === "_") {
          const prev = chars[idx - 1] ?? "";
          const next = chars[idx + 1] ?? "";
          if (/[A-Za-z]/.test(prev) && /[A-Za-z0-9]/.test(next)) {
            return ch;
          }
        }
        digitDriftCount += 1;
        return AZERTY_TO_QWERTY_DIGIT_ROW[ch] ?? ch;
      }
      return ch;
    });

    if (digitDriftCount > 0) {
      driftHints.push(
        `Detected ${digitDriftCount} French AZERTY top-row character(s) mapped to ASCII digits (scanner likely set to US-QWERTY HID layout on an AZERTY host).`,
      );
    }
    if (punctDriftCount > 0) {
      driftHints.push(
        `Detected ${punctDriftCount} AZERTY punctuation drift character(s) (°/§/µ/£) normalized to ASCII.`,
      );
    }
  } else {
    normalizedChars = chars;
  }

  const normalized = normalizedChars.join("");
  const driftDetected = driftHints.length > 0;

  return {
    raw,
    normalized,
    symbologyPrefix,
    driftDetected,
    driftHints,
  };
}

/**
 * Convenience wrapper returning the normalized string payload with GS1 FNC1
 * group separator normalization (`<GS>`, `~1` -> ASCII `0x1D`) and trimming.
 */
export function normalizeKeyboardWedgePayload(
  raw: string,
  options?: Pick<NormalizeHidScanOptions, "forceAzertyDigits">,
): string {
  return normalizeHidScanPayload(raw, {
    ...(options?.forceAzertyDigits !== undefined
      ? { forceAzertyDigits: options.forceAzertyDigits }
      : {}),
    normalizeGs1Separators: true,
    trim: true,
  }).normalized;
}
