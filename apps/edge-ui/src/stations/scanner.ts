export {
  normalizeHidScanPayload,
  type HidScanNormalizationResult,
} from "@zetik/ui";
import { MAX_STATION_PHOTO_BYTES } from "./constants.js";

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
