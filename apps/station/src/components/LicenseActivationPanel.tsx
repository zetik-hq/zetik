import { QrCode, ScanLine, X } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import type { StationFountainFrameResponse, StationLicenseView } from "../api.js";
import { FOUNTAIN_FRAME_PREFIX, useGlobalHidScanner } from "../hidScanner.js";

export interface LicenseActivationPanelProps {
  /** Current node license, or `null` while it is unknown. */
  license: StationLicenseView | null;
  /** Posts one Fountain Code frame to the node. */
  submitFrame: (frame: string) => Promise<StationFountainFrameResponse>;
  /** Called with the installed license once the frames decode. */
  onActivated: (license: StationLicenseView) => void;
  onClose: () => void;
  /** Injectable clock for the HID scanner burst detection (tests). */
  now?: () => number;
}

interface Progress {
  recovered: number;
  needed: number | null;
}

/** Splits pasted text into Fountain frames: one per line, blank lines dropped. */
function splitFrames(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.replace(/\r/g, ""))
    .filter((line) => line.trim().length > 0);
}

/**
 * Optical node activation: Fountain Code frames arrive from the USB HID scanner
 * (focus-free capture) or from the paste fallback, and are posted one at a time.
 */
export function LicenseActivationPanel({
  license,
  submitFrame,
  onActivated,
  onClose,
  now,
}: LicenseActivationPanelProps) {
  const [progress, setProgress] = useState<Progress>(() => ({
    recovered: license?.fountain?.recovered ?? 0,
    needed: license?.fountain?.needed ?? null,
  }));
  const [pasted, setPasted] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [activated, setActivated] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Frames are posted strictly in arrival order, even when scans overlap.
  const queueRef = useRef<Promise<void>>(Promise.resolve());

  const ingest = useCallback(
    (frames: string[]) => {
      if (frames.length === 0) {
        return queueRef.current;
      }
      setBusy(true);
      setError(null);
      const run = async () => {
        for (const frame of frames) {
          try {
            const answer = await submitFrame(frame);
            setProgress({ recovered: answer.recovered, needed: answer.needed });
            if (answer.complete) {
              setActivated(
                `Node activated: license ${answer.license.license_id ?? "unknown"} (${answer.license.status}).`,
              );
              onActivated(answer.license);
              return;
            }
          } catch (err: unknown) {
            setError(err instanceof Error ? err.message : "Frame rejected");
            return;
          }
        }
      };
      queueRef.current = queueRef.current.then(run).finally(() => setBusy(false));
      return queueRef.current;
    },
    [submitFrame, onActivated],
  );

  useGlobalHidScanner({
    enabled: activated === null,
    onScan: (payload) => {
      if (payload.startsWith(FOUNTAIN_FRAME_PREFIX)) {
        void ingest([payload]);
      }
    },
    ...(now ? { now } : {}),
  });

  const handlePasteSubmit = () => {
    const frames = splitFrames(pasted);
    void ingest(frames).then(() => setPasted(""));
  };

  return (
    <section
      data-testid="station-license-activation"
      aria-label="Node license activation"
      className="station-card mx-auto flex w-full max-w-3xl flex-col gap-4 p-5"
    >
      <div className="flex items-center justify-between">
        <h2 className="flex items-center gap-2 text-lg font-bold text-[var(--text-primary)]">
          <QrCode className="h-5 w-5 text-[var(--color-thermal-orange)]" aria-hidden="true" />
          Activate Node License
        </h2>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close license activation"
          className="station-btn-touch flex items-center justify-center border border-[var(--border-subtle)] bg-[var(--surface-0)] px-4 text-[var(--text-secondary)]"
        >
          <X className="h-5 w-5" aria-hidden="true" />
        </button>
      </div>

      <div className="grid grid-cols-2 gap-3">
        <div className="station-well p-3">
          <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
            Hardware Fingerprint
          </div>
          <div
            data-testid="station-node-fingerprint"
            className="mt-1 font-mono text-sm font-bold break-all text-[var(--text-primary)]"
          >
            {license?.hardware_fingerprint ?? "Unknown"}
          </div>
        </div>
        <div className="station-well p-3">
          <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
            Frames Received / k
          </div>
          <div
            data-testid="station-fountain-progress"
            className="mt-1 font-mono text-2xl font-bold text-[var(--text-primary)]"
          >
            {`${progress.recovered} / ${progress.needed ?? "?"}`}
          </div>
        </div>
      </div>

      <p className="flex items-center gap-2 text-sm text-[var(--text-secondary)]">
        <ScanLine className="h-5 w-5 text-[var(--color-thermal-orange)]" aria-hidden="true" />
        Scan the license QR frames with the line scanner, in any order. Extra frames replace
        unreadable ones.
      </p>

      {activated && (
        <div
          role="status"
          className="rounded-[8px] border border-[#22C55E] bg-[#22C55E]/15 px-5 py-3 text-base font-bold text-[#DCFCE7]"
        >
          {activated}
        </div>
      )}
      {error && (
        <div
          role="alert"
          className="rounded-[8px] border border-[#EF4444] bg-[#EF4444]/15 px-5 py-3 text-base font-bold text-[#FEE2E2]"
        >
          {error}
        </div>
      )}

      <label className="block space-y-1">
        <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
          Manual fallback: paste frames, one per line
        </span>
        <textarea
          data-testid="station-fountain-paste"
          value={pasted}
          onChange={(event) => setPasted(event.target.value)}
          rows={4}
          spellCheck={false}
          className="w-full rounded-[8px] border border-[var(--border-strong)] bg-[var(--surface-0)] p-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--color-thermal-orange)] focus:outline-none"
        />
      </label>
      <button
        type="button"
        onClick={handlePasteSubmit}
        disabled={busy || pasted.trim().length === 0}
        className="station-btn-touch w-full border border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 px-5 text-base font-bold text-[var(--text-primary)] disabled:opacity-50"
      >
        Submit frames
      </button>
    </section>
  );
}
