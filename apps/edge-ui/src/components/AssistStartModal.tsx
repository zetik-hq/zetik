import { useState } from "react";
import { ShieldCheck, X } from "lucide-react";
import { Button, SurfaceCard } from "@zetik/ui";
import type { PrinterEndpointRecord } from "../types.js";

export interface AssistStartModalProps {
  open: boolean;
  printers: PrinterEndpointRecord[];
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onStart: (level: "level1" | "level2", printerId?: string | null) => Promise<void>;
}

/** Modal for opening a zero-SSH post-quantum Level 1 or Level 2 zetik-assist session. */
export function AssistStartModal({
  open,
  printers,
  busy,
  error,
  onClose,
  onStart,
}: AssistStartModalProps) {
  const [level, setLevel] = useState<"level1" | "level2">("level1");
  const [selectedPrinterId, setSelectedPrinterId] = useState<string>(
    printers[0]?.id ?? "",
  );

  if (!open) return null;

  const effectivePrinterId = selectedPrinterId || printers[0]?.id || "";

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    await onStart(level, level === "level2" ? effectivePrinterId : null);
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="assist-modal-title"
    >
      <SurfaceCard elevation={2} className="w-full max-w-lg space-y-4">
        <div className="flex items-start justify-between gap-2">
          <div>
            <h2
              id="assist-modal-title"
              className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]"
            >
              <ShieldCheck className="h-5 w-5 text-[#F59E0B]" />
              Start Zero-SSH zetik-assist Session
            </h2>
            <p className="mt-1 text-xs text-[var(--text-muted)]">
              Outbound-only PQC tunnel (Ed25519 + ML-DSA-65 / X25519 + ML-KEM-768).
              Zero shell, zero filesystem access, instant Kill Switch.
            </p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label="Close modal"
            onClick={onClose}
          >
            <X className="h-4 w-4" />
          </Button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
          <div className="space-y-2">
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
              <input
                type="radio"
                name="assist-level"
                value="level1"
                checked={level === "level1"}
                onChange={() => setLevel("level1")}
                className="mt-0.5"
              />
              <div className="text-xs">
                <div className="font-semibold text-[var(--text-primary)]">
                  Level 1 — Read-Only Diagnostics
                </div>
                <div className="text-[var(--text-muted)]">
                  Redacted logs, recent jobs, printer status, and virtual preview only.
                </div>
              </div>
            </label>

            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3">
              <input
                type="radio"
                name="assist-level"
                value="level2"
                checked={level === "level2"}
                onChange={() => setLevel("level2")}
                className="mt-0.5"
              />
              <div className="text-xs">
                <div className="font-semibold text-[var(--text-primary)]">
                  Level 2 — Sandbox + Locked Printer IP
                </div>
                <div className="text-[var(--text-muted)]">
                  Adds simulator replay and strictly scoped TCP 9100 forwarding to one
                  registered printer.
                </div>
              </div>
            </label>
          </div>

          {level === "level2" && (
            <div className="space-y-1.5">
              <label
                htmlFor="assist-printer-select"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Locked Registered Printer Endpoint
              </label>
              <select
                id="assist-printer-select"
                value={effectivePrinterId}
                onChange={(e) => setSelectedPrinterId(e.target.value)}
                required
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-2 font-mono text-xs text-[var(--text-primary)]"
              >
                {printers.length === 0 && (
                  <option value="">No registered printers available</option>
                )}
                {printers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.host}:{p.port})
                  </option>
                ))}
              </select>
            </div>
          )}

          {error && (
            <div
              role="alert"
              className="rounded-[var(--radius-control)] border border-[#EF4444]/40 bg-[#EF4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red-text)]"
            >
              {error}
            </div>
          )}

          <div className="flex justify-end gap-2">
            <Button type="button" variant="secondary" onClick={onClose} disabled={busy}>
              Cancel
            </Button>
            <Button
              type="submit"
              variant="primary"
              disabled={busy || (level === "level2" && !effectivePrinterId)}
            >
              {busy ? "Opening Tunnel..." : "Generate ZTK Code & Open Session"}
            </Button>
          </div>
        </form>
      </SurfaceCard>
    </div>
  );
}
