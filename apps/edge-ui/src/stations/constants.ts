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

/** Builds the one-click Zetik Station kiosk URL with its station selector pre-filled. */
export function buildStationKioskUrl(stationId: string): string {
  return `/station/?station=${encodeURIComponent(stationId)}`;
}
