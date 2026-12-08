/** Maximum local Air-Gap product reference photo size (512 KiB). */
export const MAX_STATION_PHOTO_BYTES = 512 * 1024;

export const ALLOWED_PRODUCT_PHOTO_MIMES = ["image/webp", "image/png"] as const;

export const DEFAULT_REPRINT_REASONS = [
  "DAMAGED_LABEL",
  "ROLL_CHANGE",
  "PRINT_DEFECT",
  "PEEL_ERROR",
  "OTHER",
] as const;

export interface HidScanNormalizationResult {
  raw: string;
  normalized: string;
  symbologyPrefix: string | null;
  driftDetected: boolean;
  driftHints: string[];
}

/**
 * Maps French AZERTY characters produced when a US-QWERTY USB HID barcode scanner
 * types digits/punctuation into an AZERTY OS keyboard layout.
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

const AZERTY_UNAMBIGUOUS_TRIGGERS = new Set([
  "&",
  "é",
  '"',
  "'",
  "(",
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

const SYMBOLOGY_PREFIX_RE = /^(\][A-Za-z][0-9])/;

/**
 * Inspects a raw USB HID keyboard-wedge scan payload, strips trailing CR/LF and
 * optional AIM/GS1 symbology prefixes (e.g. `]C1`, `]d2`), and detects/normalizes
 * AZERTY/QWERTY keyboard-wedge drift.
 */
export function normalizeHidScanPayload(rawInput: string): HidScanNormalizationResult {
  const raw = rawInput.replace(/[\r\n]+$/g, "");
  let body = raw;
  let symbologyPrefix: string | null = null;

  const prefixMatch = SYMBOLOGY_PREFIX_RE.exec(body);
  if (prefixMatch?.[1]) {
    symbologyPrefix = prefixMatch[1];
    body = body.slice(symbologyPrefix.length);
  }

  // Strip ASCII GS (0x1D) control separator to printable FNC1 marker when inspecting
  const hasAzertyTrigger = Array.from(body).some((ch) =>
    AZERTY_UNAMBIGUOUS_TRIGGERS.has(ch),
  );

  const driftHints: string[] = [];
  let normalizedChars: string[];

  if (hasAzertyTrigger) {
    let digitDriftCount = 0;
    let punctDriftCount = 0;
    normalizedChars = Array.from(body).map((ch, idx) => {
      if (ch in AZERTY_EXTRA_PUNCTUATION) {
        punctDriftCount += 1;
        return AZERTY_EXTRA_PUNCTUATION[ch] ?? ch;
      }
      if (ch in AZERTY_TO_QWERTY_DIGIT_ROW) {
        // Keep literal hyphens/underscores when surrounded by uppercase letters (e.g. `OF-2026`).
        if (ch === "-" || ch === "_") {
          const prev = body[idx - 1] ?? "";
          const next = body[idx + 1] ?? "";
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
    normalizedChars = Array.from(body);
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

export interface PhotoValidationResult {
  valid: boolean;
  error: string | null;
}

/**
 * Validates a product reference photo against Air-Gap constraints:
 * MIME must be `image/webp` or `image/png` and size must be `1..=512 KiB`.
 */
export function validateProductPhoto(file: {
  name: string;
  type: string;
  size: number;
}): PhotoValidationResult {
  const mime = file.type.trim().toLowerCase();
  if (mime !== "image/webp" && mime !== "image/png") {
    return {
      valid: false,
      error: `Unsupported image type "${file.type || "unknown"}". Use WebP or PNG.`,
    };
  }
  if (file.size <= 0) {
    return {
      valid: false,
      error: "Reference photo file is empty.",
    };
  }
  if (file.size > MAX_STATION_PHOTO_BYTES) {
    const sizeKb = Math.ceil(file.size / 1024);
    return {
      valid: false,
      error: `Reference photo is ${sizeKb} KB, exceeding the 512 KB Air-Gap limit.`,
    };
  }
  return { valid: true, error: null };
}

/**
 * Formats integer milligrams into a human-readable mass string using exact integer
 * arithmetic (zero float division drift).
 */
export function formatMilligrams(mg: number): string {
  const truncated = Math.trunc(mg);
  if (truncated === 0) {
    return "0 g";
  }
  const sign = truncated < 0 ? "-" : "";
  const abs = Math.abs(truncated);

  if (abs >= 1_000_000) {
    const kg = Math.trunc(abs / 1_000_000);
    const remMg = abs % 1_000_000;
    const frac = String(remMg).padStart(6, "0").replace(/0+$/, "");
    const displayFrac = frac.length >= 3 ? frac : frac.padEnd(3, "0");
    return `${sign}${kg}.${displayFrac} kg`;
  }

  const grams = Math.trunc(abs / 1_000);
  const remMg = abs % 1_000;
  const frac = String(remMg).padStart(3, "0").replace(/0+$/, "");
  const displayFrac = frac.length >= 1 ? frac : "0";
  return `${sign}${grams}.${displayFrac} g`;
}

/** Builds the one-click Zetik Station kiosk URL with its station selector pre-filled. */
export function buildStationKioskUrl(stationId: string): string {
  return `/station/?station=${encodeURIComponent(stationId)}`;
}
