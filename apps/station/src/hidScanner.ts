import { useEffect, useRef } from "react";

/**
 * Unshifted top-row character map produced when a US-QWERTY USB HID barcode
 * scanner types digits `1234567890` into a French AZERTY OS keyboard layout.
 */
const AZERTY_TOP_ROW_TO_DIGITS: Record<string, string> = {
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

/** Characters that strongly indicate French AZERTY unshifted top-row drift. */
const AZERTY_ARTIFACT_RE = /[éèçà&"']/;

/** ISO/IEC 15424 symbology identifier prefixes emitted by industrial scanners. */
const SYMBOLOGY_PREFIXES = ["]C1", "]d2", "]Q3", "]e0", "]E0"] as const;

export interface NormalizeWedgeOptions {
  /** Force AZERTY top-row digit recovery even when no accented artifact is present. */
  forceAzertyDigits?: boolean;
}

/**
 * Normalizes raw USB HID keyboard-wedge barcode payloads.
 *
 * Strips ISO/IEC 15424 symbology prefixes (`]C1`, `]d2`, etc.), normalizes GS1
 * FNC1 group separators (`<GS>`, `~1`) to ASCII `0x1D`, and repairs common
 * US-QWERTY-to-French-AZERTY top-row digit shifts without corrupting clean
 * parenthesized GS1 payloads such as `(01)03760123456789(10)LOT-26-441A`.
 */
export function normalizeKeyboardWedgePayload(
  raw: string,
  options?: NormalizeWedgeOptions,
): string {
  let text = raw.replace(/\r|\n/g, "").trim();
  if (!text) {
    return "";
  }

  for (const prefix of SYMBOLOGY_PREFIXES) {
    if (text.startsWith(prefix)) {
      text = text.slice(prefix.length);
      break;
    }
  }

  text = text.replace(/<GS>/g, "\x1d").replace(/~1/g, "\x1d");

  const hasAzertyDrift =
    options?.forceAzertyDigits === true ||
    (!text.startsWith("(") && AZERTY_ARTIFACT_RE.test(text));

  if (hasAzertyDrift) {
    let recovered = "";
    for (const ch of text) {
      const mapped = AZERTY_TOP_ROW_TO_DIGITS[ch];
      recovered += mapped ?? ch;
    }
    text = recovered;
  }

  return text;
}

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

  useEffect(() => {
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
          const normalized = normalizeKeyboardWedgePayload(buffer);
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
