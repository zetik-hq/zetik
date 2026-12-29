import { useEffect, useRef, useState, type FormEvent } from "react";
import { AlertTriangle, CheckCircle2, ScanBarcode, Trash2 } from "lucide-react";
import { Badge, Button, SurfaceCard, trimEndChars } from "@zetik/ui";
import {
  normalizeHidScanPayload,
  type HidScanNormalizationResult,
} from "./scanner.js";

interface CapturedScan {
  id: string;
  capturedAt: string;
  avgIntervalMs: number | null;
  result: HidScanNormalizationResult;
}

export interface HidScannerTestWidgetProps {
  /** Optional clock provider for deterministic timestamps in tests. */
  now?: () => number;
}

const MAX_HISTORY = 10;

export function HidScannerTestWidget({
  now = () => Date.now(),
}: HidScannerTestWidgetProps) {
  const [inputValue, setInputValue] = useState("");
  const [globalCapture, setGlobalCapture] = useState(true);
  const [history, setHistory] = useState<CapturedScan[]>([]);

  const keystrokeTimesRef = useRef<number[]>([]);
  const wedgeBufferRef = useRef("");
  const lastKeyTimeRef = useRef<number>(0);

  const commitScan = (rawPayload: string, avgIntervalMs: number | null) => {
    const trimmed = trimEndChars(rawPayload, "\r\n");
    if (!trimmed) return;
    const result = normalizeHidScanPayload(trimmed);
    const ts = now();
    const entry: CapturedScan = {
      id: `${ts}-${Math.random().toString(36).slice(2, 7)}`,
      capturedAt: new Date(ts).toISOString().slice(11, 19),
      avgIntervalMs,
      result,
    };
    setHistory((prev) => [entry, ...prev.slice(0, MAX_HISTORY - 1)]);
  };

  useEffect(() => {
    if (!globalCapture) return;

    const handleWindowKeyDown = (e: KeyboardEvent) => {
      // Do not hijack keystrokes while typing inside an input/textarea/select.
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT")
      ) {
        return;
      }

      const t = now();
      if (t - lastKeyTimeRef.current > 250) {
        wedgeBufferRef.current = "";
        keystrokeTimesRef.current = [];
      }
      lastKeyTimeRef.current = t;

      if (e.key === "Enter" || e.key === "Tab") {
        if (wedgeBufferRef.current.length > 0) {
          e.preventDefault();
          const times = keystrokeTimesRef.current;
          const firstTime = times[0];
          const lastTime = times[times.length - 1];
          const avg =
            times.length >= 2 && firstTime !== undefined && lastTime !== undefined
              ? Math.round((lastTime - firstTime) / (times.length - 1))
              : null;
          commitScan(wedgeBufferRef.current, avg);
          wedgeBufferRef.current = "";
          keystrokeTimesRef.current = [];
        }
        return;
      }

      if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
        wedgeBufferRef.current += e.key;
        keystrokeTimesRef.current.push(t);
      }
    };

    window.addEventListener("keydown", handleWindowKeyDown);
    return () => {
      window.removeEventListener("keydown", handleWindowKeyDown);
    };
  }, [globalCapture, now]);

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!inputValue.trim()) return;
    commitScan(inputValue, null);
    setInputValue("");
  };

  const latest = history[0] ?? null;

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      <SurfaceCard className="space-y-4 p-4 lg:col-span-5">
        <div className="flex items-start justify-between gap-2">
          <div>
            <h3 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <ScanBarcode className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
              USB HID Keyboard-Wedge Scanner Test
            </h3>
            <p className="mt-0.5 text-xs text-[var(--text-muted)]">
              Scan any barcode to verify framing, GS1 symbology prefix, and AZERTY/QWERTY keyboard
              drift before commissioning the station.
            </p>
          </div>
        </div>

        <form onSubmit={handleSubmit} className="space-y-2.5 text-xs">
          <div>
            <label
              htmlFor="hid-scanner-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Scan Test Barcode (press Enter or trigger USB HID scanner)
            </label>
            <input
              id="hid-scanner-input"
              data-testid="hid-scanner-input"
              type="text"
              value={inputValue}
              onChange={(e) => setInputValue(e.target.value)}
              placeholder="Scan barcode here or anywhere on this page..."
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 font-mono text-xs text-[var(--text-primary)]"
            />
          </div>

          <label className="flex cursor-pointer items-center justify-between rounded border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-2 text-[var(--text-secondary)]">
            <span>Focus-free global HID wedge capture</span>
            <input
              type="checkbox"
              checked={globalCapture}
              onChange={(e) => setGlobalCapture(e.target.checked)}
            />
          </label>

          <div className="flex gap-2">
            <Button type="submit" size="sm" className="flex-1">
              Inspect Payload
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={() => setHistory([])}
              disabled={history.length === 0}
            >
              <Trash2 className="h-3.5 w-3.5" />
              Clear
            </Button>
          </div>
        </form>
      </SurfaceCard>

      <SurfaceCard className="space-y-4 p-4 lg:col-span-7">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-semibold text-[var(--text-primary)]">
            Live Framing &amp; Normalization Inspector
          </h3>
          {latest && (
            <Badge variant={latest.result.driftDetected ? "amber" : "optical"}>
              {latest.result.driftDetected ? "DRIFT DETECTED" : "CLEAN ASCII"}
            </Badge>
          )}
        </div>

        {!latest ? (
          <div className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] bg-[var(--surface-0)] p-6 text-center text-xs text-[var(--text-muted)]">
            Waiting for a test scan. Trigger your USB HID barcode scanner or enter a sample payload
            on the left.
          </div>
        ) : (
          <div className="space-y-3">
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
                <div className="text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                  Raw Payload
                </div>
                <div
                  data-testid="hid-raw-payload"
                  className="mt-1 break-all font-mono text-sm text-[var(--text-primary)]"
                >
                  {latest.result.raw}
                </div>
                <div className="mt-1 font-mono text-[10px] text-[var(--text-muted)]">
                  Length: {latest.result.raw.length} chars
                  {latest.avgIntervalMs !== null
                    ? ` · ${latest.avgIntervalMs} ms/char`
                    : ""}
                </div>
              </div>

              <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
                <div className="text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                  Normalized Payload
                </div>
                <div
                  data-testid="hid-normalized-payload"
                  className="mt-1 break-all font-mono text-sm font-semibold text-[var(--color-optical-text)]"
                >
                  {latest.result.normalized}
                </div>
                <div className="mt-1 font-mono text-[10px] text-[var(--text-muted)]">
                  Symbology prefix: {latest.result.symbologyPrefix ?? "None"}
                </div>
              </div>
            </div>

            {latest.result.driftDetected ? (
              <div
                data-testid="hid-drift-warning"
                className="flex items-start gap-2.5 rounded-[var(--radius-inner)] border border-[#f59e0b]/40 bg-[#f59e0b]/10 p-3 text-xs text-[var(--color-amber-text)]"
              >
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                <div className="space-y-1">
                  <div className="font-semibold">
                    AZERTY / QWERTY Keyboard-Wedge Drift Detected
                  </div>
                  <ul className="list-disc pl-4 text-[11px] text-[var(--text-secondary)]">
                    {latest.result.driftHints.map((hint, idx) => (
                      <li key={idx}>{hint}</li>
                    ))}
                  </ul>
                </div>
              </div>
            ) : (
              <div className="flex items-center gap-2 rounded-[var(--radius-inner)] border border-[#10b981]/30 bg-[#10b981]/10 px-3 py-2 text-xs text-[var(--color-optical-text)]">
                <CheckCircle2 className="h-4 w-4 shrink-0" />
                <span>
                  Scanner framing matches ASCII expectations with zero keyboard-layout drift.
                </span>
              </div>
            )}

            {history.length > 1 && (
              <div className="space-y-1.5">
                <div className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
                  Recent Test Scans ({history.length})
                </div>
                <div className="max-h-40 space-y-1 overflow-y-auto">
                  {history.slice(1).map((item) => (
                    <div
                      key={item.id}
                      className="flex items-center justify-between gap-2 rounded border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-[11px]"
                    >
                      <span className="truncate text-[var(--text-secondary)]">
                        {item.result.normalized}
                      </span>
                      <span className="shrink-0 text-[var(--text-muted)]">
                        {item.capturedAt}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}
      </SurfaceCard>
    </div>
  );
}
