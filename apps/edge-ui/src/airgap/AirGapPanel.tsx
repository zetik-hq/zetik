import { useEffect, useState, type ChangeEvent, type ReactNode } from "react";
import { Badge, Button } from "@zetik/ui";
import { Download, FileCheck2, Fingerprint, KeyRound, QrCode, RotateCcw, Wrench } from "lucide-react";

import type { EdgeApiClient } from "../api.js";
import type { FountainProgress, LicenseView, ZfixPreview } from "../types.js";

/** Edge API calls the Air-Gap panel needs. */
export type AirGapPanelApi = Pick<
  EdgeApiClient,
  | "uploadZlic"
  | "importDelegation"
  | "submitFountainFrame"
  | "resetFountain"
  | "exportZdiag"
  | "previewZfix"
  | "applyZfix"
>;

export interface AirGapPanelProps {
  license: LicenseView | null;
  api: AirGapPanelApi;
  onLicenseChange: (license: LicenseView) => void;
  /** Saves a downloaded file; defaults to a browser download. */
  onDownload?: (blob: Blob, filename: string) => void;
}

/** Characters of the SHA-512 digest the operator retypes to confirm a `.zfix`. */
export const ZFIX_CONFIRM_PREFIX_LEN = 8;

/** Splits pasted or scanned text into Fountain Code Frames, one per line. */
export function splitFountainFrames(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

/** Triggers a browser download of `blob` as `filename`. */
export function saveBlob(blob: Blob, filename: string): void {
  if (typeof URL.createObjectURL !== "function") return;
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}

function errorText(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}

function firstFile(event: ChangeEvent<HTMLInputElement>): File | null {
  const file = event.target.files?.[0] ?? null;
  event.target.value = "";
  return file;
}

function statusVariant(status: LicenseView["status"]) {
  switch (status) {
    case "valid":
      return "optical" as const;
    case "grace":
      return "amber" as const;
    case "expired":
      return "safety" as const;
    default:
      return "neutral" as const;
  }
}

function formatDate(ms: number | null): string {
  return ms === null ? "—" : new Date(ms).toISOString().slice(0, 10);
}

function Section({ title, icon, children }: { title: string; icon: ReactNode; children: ReactNode }) {
  return (
    <section className="rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
      <h2 className="mb-3 flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
        {icon}
        {title}
      </h2>
      {children}
    </section>
  );
}

const FILE_LABEL =
  "inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 text-xs text-[var(--text-primary)] hover:border-[var(--border-strong)]";

/**
 * Air-Gap tab: license status, Hardware Fingerprint QR, `.zlic` and delegation
 * import, optical Fountain activation, one-click `.zdiag` export and the
 * two-step `.zfix` preview/apply flow.
 */
export function AirGapPanel({ license, api, onLicenseChange, onDownload = saveBlob }: AirGapPanelProps) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [framesText, setFramesText] = useState("");
  const [progress, setProgress] = useState<FountainProgress | null>(license?.fountain ?? null);
  const [zfixFile, setZfixFile] = useState<File | null>(null);
  const [preview, setPreview] = useState<ZfixPreview | null>(null);
  const [confirmText, setConfirmText] = useState("");

  useEffect(() => {
    if (license?.fountain) setProgress(license.fountain);
  }, [license?.fountain]);

  const run = async (label: string, op: () => Promise<string | null>) => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      setMessage(await op());
    } catch (err) {
      setError(errorText(err, `${label} failed`));
    } finally {
      setBusy(false);
    }
  };

  const handleZlic = (event: ChangeEvent<HTMLInputElement>) => {
    const file = firstFile(event);
    if (!file) return;
    void run(".zlic import", async () => {
      const next = await api.uploadZlic(file);
      onLicenseChange(next);
      return `License ${next.license_id ?? ""} installed (${next.status}).`;
    });
  };

  const handleDelegation = (event: ChangeEvent<HTMLInputElement>) => {
    const file = firstFile(event);
    if (!file) return;
    void run("Delegation import", async () => {
      const res = await api.importDelegation(file);
      onLicenseChange(res.license);
      return `Delegation certificate ${res.cert_id} imported.`;
    });
  };

  const handleIngest = () => {
    const frames = splitFountainFrames(framesText);
    if (frames.length === 0) return;
    void run("Frame ingestion", async () => {
      for (const frame of frames) {
        const res = await api.submitFountainFrame(frame);
        setProgress({ recovered: res.recovered, needed: res.needed });
        if (res.complete) {
          onLicenseChange(res.license);
          setFramesText("");
          return `License ${res.license.license_id ?? ""} activated from ${res.needed} frame(s).`;
        }
      }
      setFramesText("");
      return "Frames received. Scan more frames to finish the transfer.";
    });
  };

  const handleReset = () => {
    void run("Reception reset", async () => {
      await api.resetFountain();
      setProgress((prev) => (prev ? { recovered: 0, needed: prev.needed } : null));
      return "Fountain reception reset.";
    });
  };

  const handleZdiag = () => {
    void run(".zdiag export", async () => {
      const { blob, filename } = await api.exportZdiag();
      onDownload(blob, filename);
      return `${filename} exported.`;
    });
  };

  const handleZfixFile = (event: ChangeEvent<HTMLInputElement>) => {
    const file = firstFile(event);
    if (!file) return;
    setPreview(null);
    setConfirmText("");
    void run(".zfix preview", async () => {
      const next = await api.previewZfix(file);
      setZfixFile(file);
      setPreview(next);
      return null;
    });
  };

  const discardZfix = () => {
    setPreview(null);
    setZfixFile(null);
    setConfirmText("");
  };

  const digestPrefix = preview?.digest_sha512.slice(0, ZFIX_CONFIRM_PREFIX_LEN).toLowerCase() ?? "";
  const confirmed = preview !== null && confirmText.trim().toLowerCase() === digestPrefix;

  const handleApply = () => {
    if (!preview || !zfixFile || !confirmed) return;
    const token = preview.token;
    const file = zfixFile;
    void run(".zfix apply", async () => {
      const res = await api.applyZfix(file, token);
      discardZfix();
      return `Patch ${res.patch_id} applied (${res.changes.length} change(s), ledger #${res.ledger_seq_no}).`;
    });
  };

  const qrSrc = license?.hardware_fingerprint_qr_svg
    ? `data:image/svg+xml,${encodeURIComponent(license.hardware_fingerprint_qr_svg)}`
    : null;

  return (
    <div className="space-y-4" data-testid="airgap-panel">
      {message && (
        <div
          data-testid="airgap-message"
          role="status"
          className="rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/12 px-3 py-2 text-xs text-[#047857] dark:text-[#34d399]"
        >
          {message}
        </div>
      )}
      {error && (
        <div
          data-testid="airgap-error"
          role="alert"
          className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/12 px-3 py-2 text-xs text-[#b91c1c] dark:text-[#f87171]"
        >
          {error}
        </div>
      )}

      <div className="grid gap-4 lg:grid-cols-2">
        <Section title="License" icon={<KeyRound className="h-4 w-4" />}>
          {license ? (
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-xs">
              <dt className="text-[var(--text-muted)]">Status</dt>
              <dd>
                <Badge variant={statusVariant(license.status)} data-testid="license-status">
                  {license.status.toUpperCase()}
                </Badge>
              </dd>
              <dt className="text-[var(--text-muted)]">License</dt>
              <dd className="font-mono">{license.license_id ?? "—"}</dd>
              <dt className="text-[var(--text-muted)]">Tenant</dt>
              <dd className="font-mono">{license.tenant_id ?? "—"}</dd>
              <dt className="text-[var(--text-muted)]">Max sites</dt>
              <dd className="font-mono">{license.max_sites ?? "—"}</dd>
              <dt className="text-[var(--text-muted)]">Expires</dt>
              <dd className="font-mono">{formatDate(license.expires_at_unix_ms)}</dd>
            </dl>
          ) : (
            <p className="text-xs text-[var(--text-muted)]">License status unavailable.</p>
          )}
          <div className="mt-3 flex flex-wrap gap-2">
            <label className={FILE_LABEL}>
              <FileCheck2 className="h-3.5 w-3.5" />
              Import .zlic
              <input
                type="file"
                accept=".zlic"
                className="sr-only"
                data-testid="zlic-file-input"
                disabled={busy}
                onChange={handleZlic}
              />
            </label>
            <label className={FILE_LABEL}>
              <FileCheck2 className="h-3.5 w-3.5" />
              Import delegation (.ldc)
              <input
                type="file"
                accept=".ldc"
                className="sr-only"
                data-testid="delegation-file-input"
                disabled={busy}
                onChange={handleDelegation}
              />
            </label>
          </div>
        </Section>

        <Section title="Hardware Fingerprint" icon={<Fingerprint className="h-4 w-4" />}>
          <p className="font-mono text-sm" data-testid="hardware-fingerprint">
            {license?.hardware_fingerprint ?? "—"}
          </p>
          {qrSrc && (
            <img
              src={qrSrc}
              alt="Hardware Fingerprint QR code"
              className="mt-3 h-40 w-40 bg-white p-1 [image-rendering:pixelated]"
            />
          )}
          <p className="mt-2 text-xs text-[var(--text-muted)]">
            Scan this code with the licensing workstation to issue a .zlic bound to this node.
          </p>
        </Section>
      </div>

      <Section title="Optical activation (Fountain Code)" icon={<QrCode className="h-4 w-4" />}>
        <div className="mb-2 flex items-center gap-3 text-xs">
          <span className="text-[var(--text-muted)]">Frames received</span>
          <span className="font-mono text-sm" data-testid="fountain-progress">
            {progress ? `${progress.recovered} / ${progress.needed}` : "0 / ?"}
          </span>
        </div>
        <textarea
          data-testid="fountain-frames-input"
          aria-label="Fountain Code Frames"
          rows={4}
          value={framesText}
          onChange={(e) => setFramesText(e.target.value)}
          placeholder="Scan or paste ZTKF1 frames, one per line"
          className="w-full rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2 font-mono text-xs"
        />
        <div className="mt-2 flex flex-wrap gap-2">
          <Button
            type="button"
            size="sm"
            variant="primary"
            data-testid="fountain-ingest-btn"
            disabled={busy || framesText.trim().length === 0}
            onClick={handleIngest}
          >
            Ingest frames
          </Button>
          <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={handleReset}>
            <RotateCcw className="h-3.5 w-3.5" />
            Reset reception
          </Button>
        </div>
        <p className="mt-2 text-xs text-[var(--text-muted)]" data-testid="high-legibility-guidance">
          Frames arrive in any order and repeats are ignored. If the scanner misses frames on a
          worn screen or poor light, ask the Hub operator to switch to High-Legibility mode: it
          splits the license into more, larger frames that scan reliably.
        </p>
      </Section>

      <div className="grid gap-4 lg:grid-cols-2">
        <Section title="Diagnostics (.zdiag)" icon={<Download className="h-4 w-4" />}>
          <p className="mb-3 text-xs text-[var(--text-muted)]">
            Exports the sealed Flight Recorder archive for offline support analysis.
          </p>
          <Button
            type="button"
            size="sm"
            variant="primary"
            data-testid="zdiag-export-btn"
            disabled={busy}
            onClick={handleZdiag}
          >
            <Download className="h-3.5 w-3.5" />
            Export .zdiag
          </Button>
        </Section>

        <Section title="Field patch (.zfix)" icon={<Wrench className="h-4 w-4" />}>
          {!preview && (
            <label className={FILE_LABEL}>
              <FileCheck2 className="h-3.5 w-3.5" />
              Preview .zfix
              <input
                type="file"
                accept=".zfix"
                className="sr-only"
                data-testid="zfix-file-input"
                disabled={busy}
                onChange={handleZfixFile}
              />
            </label>
          )}
          {preview && (
            <div className="space-y-3 text-xs">
              <p>
                <span className="font-mono">{preview.patch_id}</span> · {preview.summary}
              </p>
              <table className="w-full border-collapse font-mono" data-testid="zfix-diff">
                <thead>
                  <tr className="text-left text-[var(--text-muted)]">
                    <th className="py-1 pr-2">Resource</th>
                    <th className="py-1 pr-2">Field</th>
                    <th className="py-1 pr-2">Before</th>
                    <th className="py-1">After</th>
                  </tr>
                </thead>
                <tbody>
                  {preview.changes.map((change, idx) => (
                    <tr key={`${change.resource_kind}/${change.resource_id}/${change.field}`} className="border-t border-[var(--border-subtle)]">
                      <td className="py-1 pr-2">
                        {change.resource_kind}/{change.resource_id}
                      </td>
                      <td className="py-1 pr-2">{change.field}</td>
                      <td
                        className="py-1 pr-2 text-[#b91c1c] line-through dark:text-[#f87171]"
                        data-testid={`zfix-before-${idx}`}
                      >
                        {change.before ?? "(none)"}
                      </td>
                      <td className="py-1 text-[#047857] dark:text-[#34d399]" data-testid={`zfix-after-${idx}`}>
                        {change.after}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="break-all">
                <span className="text-[var(--text-muted)]">SHA-512 </span>
                <span className="font-mono" data-testid="zfix-digest">
                  <strong>{preview.digest_sha512.slice(0, ZFIX_CONFIRM_PREFIX_LEN)}</strong>
                  {preview.digest_sha512.slice(ZFIX_CONFIRM_PREFIX_LEN)}
                </span>
              </p>
              <label className="block">
                <span className="text-[var(--text-muted)]">
                  Type the first {ZFIX_CONFIRM_PREFIX_LEN} digest characters to confirm
                </span>
                <input
                  type="text"
                  data-testid="zfix-digest-confirm"
                  value={confirmText}
                  onChange={(e) => setConfirmText(e.target.value)}
                  className="mt-1 block w-40 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1 font-mono"
                />
              </label>
              <div className="flex gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="primary"
                  data-testid="zfix-apply-btn"
                  disabled={busy || !confirmed}
                  onClick={handleApply}
                >
                  Confirm &amp; apply
                </Button>
                <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={discardZfix}>
                  Discard
                </Button>
              </div>
            </div>
          )}
        </Section>
      </div>
    </div>
  );
}
