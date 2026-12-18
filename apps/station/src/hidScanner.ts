import {
  normalizeKeyboardWedgePayload,
  type NormalizeHidScanOptions,
} from "@zetik/ui";
import { useLayoutEffect, useRef } from "react";

export { normalizeKeyboardWedgePayload };
export type NormalizeWedgeOptions = Pick<NormalizeHidScanOptions, "forceAzertyDigits">;

export interface UseGlobalHidScannerOptions {
  /** Whether global keyboard-wedge capture is active. */
  enabled: boolean;
  /** Callback invoked with the normalized scanned barcode payload. */
  onScan: (payload: string) => void;
  /** Maximum inter-keystroke interval (ms) considered part of one HID burst. */
  maxInterKeyMs?: number;
  /** Minimum payload length required to emit a scan event. */
  minLength?: number;
  /** Injectable monotonic clock in milliseconds for deterministic tests. */
  now?: () => number;
}

/** Prefix of a license Fountain Code frame (`ZTKF1:<crc>:<seq>/<k>:<len>:<base45>`). */
export const FOUNTAIN_FRAME_PREFIX = "ZTKF1:";

/**
 * Normalizes a wedge burst, except Fountain Code frames: their Base45 payload may end
 * with a significant space, and AZERTY/GS1 repairs would corrupt it.
 */
function normalizeBurst(buffer: string): string {
  if (buffer.startsWith(FOUNTAIN_FRAME_PREFIX)) {
    return buffer.replace(/[\r\n]/g, "");
  }
  return normalizeKeyboardWedgePayload(buffer);
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    target.isContentEditable
  );
}

/**
 * Registers a global, focus-free USB HID keyboard-wedge barcode listener on `window`.
 *
 * Uses fast keystroke-timing framing (`maxInterKeyMs`) and terminator detection
 * (`Enter` / `Tab`) so operators can scan totes or cartons without tapping an input box,
 * while ignoring slow human typing and active form inputs.
 */
export function useGlobalHidScanner({
  enabled,
  onScan,
  maxInterKeyMs = 80,
  minLength = 4,
  now = () => performance.now(),
}: UseGlobalHidScannerOptions): void {
  const onScanRef = useRef(onScan);
  onScanRef.current = onScan;

  const nowRef = useRef(now);
  nowRef.current = now;

  // Attach synchronously during commit so rapid keyboard-wedge bursts after a modal
  // or lock overlay closes never race ahead of a passive effect.
  useLayoutEffect(() => {
    if (!enabled) {
      return;
    }

    let buffer = "";
    let lastKeyTime = 0;

    const handleKeyDown = (event: KeyboardEvent) => {
      if (isEditableElement(event.target)) {
        return;
      }

      const timestamp = nowRef.current();

      // GS1 FNC1 group separator sent by scanners as Ctrl+] or F8
      if ((event.ctrlKey && event.key === "]") || event.key === "F8") {
        if (lastKeyTime !== 0 && timestamp - lastKeyTime > maxInterKeyMs) {
          buffer = "";
        }
        buffer += "\x1d";
        lastKeyTime = timestamp;
        return;
      }

      if (event.ctrlKey || event.altKey || event.metaKey) {
        return;
      }

      if (event.key === "Enter" || event.key === "Tab") {
        const withinBurst = lastKeyTime !== 0 && timestamp - lastKeyTime <= maxInterKeyMs * 2;
        if (withinBurst && buffer.length >= minLength) {
          const normalized = normalizeBurst(buffer);
          buffer = "";
          lastKeyTime = 0;
          if (normalized.length >= minLength) {
            event.preventDefault();
            onScanRef.current(normalized);
          }
        } else {
          buffer = "";
          lastKeyTime = 0;
        }
        return;
      }

      if (event.key.length === 1) {
        if (lastKeyTime !== 0 && timestamp - lastKeyTime > maxInterKeyMs) {
          buffer = "";
        }
        buffer += event.key;
        lastKeyTime = timestamp;
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [enabled, maxInterKeyMs, minLength]);
}
