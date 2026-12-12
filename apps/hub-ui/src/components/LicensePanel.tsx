import { useCallback, useEffect, useState, type ChangeEvent } from "react";
import { FileKey2, QrCode, RotateCcw, ScanLine, ShieldCheck, Upload } from "lucide-react";
import { Badge, Button, SurfaceCard, type BadgeProps } from "@zetik/ui";
import type { HubApiClient } from "../api.js";
import type { HubLicenseStatus, HubLicenseView } from "../types.js";

/** Hub API calls the license panel needs. */
export type LicensePanelApi = Pick<
  HubApiClient,
  "getLicense" | "uploadZlic" | "importDelegation" | "submitFountainFrame" | "resetFountain"
>;

export interface LicensePanelProps {
  api: LicensePanelApi;
  /** Clock override for the grace countdown (tests). */
  nowMs?: number;
}

const DAY_MS = 86_400_000;

const STATUS_BADGE: Record<HubLicenseStatus, NonNullable<BadgeProps["variant"]>> = {
  community: "neutral",
  valid: "optical",
  grace: "amber",
  expired: "safety",
};

/** Whole days left before `endsAtMs`, rounded up and never negative. */
export function graceDaysLeft(endsAtMs: number | null, nowMs: number): number | null {
  if (endsAtMs === null) {
    return null;
  }
  return Math.max(0, Math.ceil((endsAtMs - nowMs) / DAY_MS));
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/**
 * Fleet license view for the Hub: status, `max_sites` usage, grace countdown,
 * `.zlic` / delegation upload and optical Fountain Code activation.
 */
export function LicensePanel({ api, nowMs }: LicensePanelProps) {
  const [license, setLicense] = useState<HubLicenseView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [frames, setFrames] = useState("");
  const [progress, setProgress] = useState<{ recovered: number; needed: number } | null>(null);
  const [highLegibility, setHighLegibility] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const view = await api.getLicense();
      setLicense(view);
      setProgress(view.fountain);
    } catch (err: unknown) {
      setError(errorText(err));
    }
  }, [api]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await action();
    } catch (err: unknown) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  function handleZlic(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    void run(async () => {
      const view = await api.uploadZlic(file);
      setLicense(view);
      setMessage(`License ${view.license_id ?? "unknown"} installed (${view.status}).`);
    });
  }

  function handleDelegation(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    void run(async () => {
      const answer = await api.importDelegation(file);
      setLicense(answer.license);
      setMessage(`Delegation certificate ${answer.cert_id} imported.`);
    });
  }

  function handleIngest() {
    const lines = frames
      .split(/\r?\n/)
      .map((line) => line.replace(/\r/g, ""))
      .filter((line) => line.trim().length > 0);
    if (lines.length === 0) return;
    void run(async () => {
      let sent = 0;
      for (const frame of lines) {
        const answer = await api.submitFountainFrame(frame);
        sent += 1;
        setProgress(answer.progress);
        setLicense(answer.license);
        if (answer.complete) {
          setFrames("");
          setProgress(null);
          setMessage(
            `License ${answer.license.license_id ?? "unknown"} activated from ${sent} frame(s).`,
          );
          return;
        }
      }
      setFrames("");
    });
  }

  function handleReset() {
    void run(async () => {
      await api.resetFountain();
      setProgress(null);
      setMessage("Fountain reception reset.");
    });
  }

  const now = nowMs ?? Date.now();
  const graceDays =
    license?.status === "grace" ? graceDaysLeft(license.grace_ends_at_unix_ms, now) : null;
  const qrSrc = license?.hardware_fingerprint_qr_svg
    ? `data:image/svg+xml,${encodeURIComponent(license.hardware_fingerprint_qr_svg)}`
    : null;

  return (
    <div className="space-y-4" data-testid="hub-license-panel">
      <SurfaceCard elevation={1} className="space-y-3">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
          <ShieldCheck className="h-4 w-4 text-[var(--color-thermal-orange)]" />
          Fleet License
        </h2>
        {error && (
          <p role="alert" className="text-xs text-[#b91c1c] dark:text-[#f87171]">
            {error}
          </p>
        )}
        {message && (
          <p role="status" className="text-xs text-[var(--text-secondary)]">
            {message}
          </p>
        )}
        {license && (
          <div className="grid gap-3 text-xs sm:grid-cols-2 lg:grid-cols-4">
            <div className="space-y-1">
              <div className="text-[var(--text-secondary)]">Status</div>
              <div data-testid="hub-license-status" className="flex items-center gap-2">
                <Badge variant={STATUS_BADGE[license.status]}>{license.status.toUpperCase()}</Badge>
                <span className="font-mono">{license.license_id ?? "no license"}</span>
              </div>
              {license.enterprise_features_locked && (
                <p className="text-[var(--text-secondary)]">
                  Enterprise features are locked. Edge printing continues.
                </p>
              )}
            </div>
            <div className="space-y-1">
              <div className="text-[var(--text-secondary)]">Enrolled sites / max_sites</div>
              <div data-testid="hub-license-sites" className="font-mono text-base font-semibold">
                {`${license.enrolled_sites ?? 0} / ${license.max_sites ?? "unlimited"}`}
              </div>
              {!license.allows_new_site_enrollment && (
                <p className="text-[var(--text-secondary)]">
                  New Edge sites cannot enroll until the cap is raised.
                </p>
              )}
            </div>
            <div className="space-y-1">
              <div className="text-[var(--text-secondary)]">Expires</div>
              <div className="font-mono">
                {license.expires_at_unix_ms
                  ? new Date(license.expires_at_unix_ms).toISOString().slice(0, 10)
                  : "n/a"}
              </div>
              {graceDays !== null && (
                <Badge variant="amber" data-testid="hub-license-grace-countdown">
                  {`Grace: ${graceDays} day${graceDays === 1 ? "" : "s"} left`}
                  {license.grace_reason ? ` (${license.grace_reason.replace(/_/g, " ")})` : ""}
                </Badge>
              )}
            </div>
            <div className="space-y-1">
              <div className="text-[var(--text-secondary)]">Hub Hardware Fingerprint</div>
              <div data-testid="hub-license-fingerprint" className="font-mono break-all">
                {license.hardware_fingerprint ?? "license runtime disabled"}
              </div>
              {qrSrc && (
                <img
                  src={qrSrc}
                  alt="Hub Hardware Fingerprint QR code"
                  className="h-32 w-32 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-white p-1"
                />
              )}
            </div>
          </div>
        )}
      </SurfaceCard>

      <SurfaceCard elevation={1} className="space-y-3">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
          <FileKey2 className="h-4 w-4 text-[var(--color-thermal-orange)]" />
          License Files
        </h2>
        <div className="flex flex-wrap gap-4 text-xs">
          <label className="flex items-center gap-2">
            <Upload className="h-3.5 w-3.5" />
            <span>.zlic license</span>
            <input
              type="file"
              accept=".zlic"
              data-testid="hub-zlic-file-input"
              disabled={busy}
              onChange={handleZlic}
            />
          </label>
          <label className="flex items-center gap-2">
            <Upload className="h-3.5 w-3.5" />
            <span>Delegation certificate</span>
            <input
              type="file"
              accept=".ldc"
              data-testid="hub-delegation-file-input"
              disabled={busy}
              onChange={handleDelegation}
            />
          </label>
        </div>
      </SurfaceCard>

      <SurfaceCard elevation={1} className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
            <QrCode className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Fountain Code Activation
          </h2>
          <label className="flex items-center gap-2 text-xs">
            <span>High-Legibility mode</span>
            <button
              type="button"
              role="switch"
              aria-checked={highLegibility}
              aria-label="High-Legibility mode"
              onClick={() => setHighLegibility((on) => !on)}
              className={`relative h-5 w-9 rounded-full border border-[var(--border-subtle)] transition-colors ${
                highLegibility ? "bg-[var(--color-thermal-orange)]" : "bg-[var(--surface-0)]"
              }`}
            >
              <span
                className={`absolute top-0.5 h-3.5 w-3.5 rounded-full bg-white transition-transform ${
                  highLegibility ? "translate-x-4" : "translate-x-0.5"
                }`}
              />
            </button>
          </label>
        </div>
        <p
          data-testid="hub-high-legibility-guidance"
          className="flex items-start gap-2 text-xs text-[var(--text-secondary)]"
        >
          <ScanLine className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          {highLegibility
            ? "High-Legibility frames: request the high-legibility frame set (smaller slices, larger QR modules, more frames). Use it for worn scanners, glare or screens read at a distance."
            : "Standard frames: dense QR frames, fewest scans. Scan frames in any order; extra frames replace unreadable ones."}
        </p>
        <div className="flex items-center gap-2 text-xs">
          <span className="text-[var(--text-secondary)]">Frames received / k</span>
          <span data-testid="hub-fountain-progress" className="font-mono font-semibold">
            {progress ? `${progress.recovered} / ${progress.needed}` : "0 / ?"}
          </span>
        </div>
        <textarea
          data-testid="hub-fountain-frames-input"
          aria-label="Fountain Code frames"
          value={frames}
          onChange={(e) => setFrames(e.target.value)}
          rows={4}
          spellCheck={false}
          placeholder="ZTKF1:... (one frame per line, from the scanner or pasted)"
          className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2 font-mono text-xs"
        />
        <div className="flex gap-2">
          <Button
            type="button"
            size="sm"
            variant="primary"
            disabled={busy || frames.trim().length === 0}
            onClick={handleIngest}
          >
            Ingest frames
          </Button>
          <Button type="button" size="sm" variant="outline" disabled={busy} onClick={handleReset}>
            <RotateCcw className="h-3.5 w-3.5" />
            Reset reception
          </Button>
        </div>
      </SurfaceCard>
    </div>
  );
}
