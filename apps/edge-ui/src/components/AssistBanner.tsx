import { useEffect, useState } from "react";
import { ShieldAlert, OctagonX, Clock, PlusCircle } from "lucide-react";
import { Button } from "@zetik/ui";
import type { AssistStatusResponse } from "../types.js";

export interface AssistBannerProps {
  status: AssistStatusResponse;
  printerLabel?: string | null;
  busy?: boolean;
  onExtend: () => Promise<void>;
  onKill: () => Promise<void>;
}

function formatCountdown(expiresAtIso: string | null, nowMs: number): string {
  if (!expiresAtIso) return "--:--";
  const targetMs = Date.parse(expiresAtIso);
  if (Number.isNaN(targetMs)) return "--:--";
  const remainingSec = Math.max(0, Math.floor((targetMs - nowMs) / 1_000));
  const hours = Math.floor(remainingSec / 3_600);
  const minutes = Math.floor((remainingSec % 3_600) / 60);
  const seconds = remainingSec % 60;
  if (hours > 0) {
    return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
  }
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

/** Persistent Industrial Amber (#F59E0B) security banner with permanent Safety Red (#EF4444) Kill Switch. */
export function AssistBanner({
  status,
  printerLabel,
  busy = false,
  onExtend,
  onKill,
}: AssistBannerProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (!status.active) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1_000);
    return () => window.clearInterval(id);
  }, [status.active]);

  if (!status.active) {
    return null;
  }

  const levelDescription =
    status.level === "level2"
      ? `Level 2 Sandbox + Printer IP${printerLabel ? ` (${printerLabel})` : status.allowed_printer_id ? ` (${status.allowed_printer_id})` : ""}`
      : "Level 1 Diagnostics (Read-Only)";

  return (
    <div
      role="alert"
      data-testid="assist-active-banner"
      className="sticky top-0 z-50 w-full border-b-2 border-[#b45309] bg-[#F59E0B] text-[#0f172a] shadow-md"
    >
      <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-2.5">
        <div className="flex flex-wrap items-center gap-3">
          <span className="inline-flex items-center gap-1.5 font-bold uppercase tracking-wider text-xs">
            <ShieldAlert className="h-4 w-4 shrink-0" />
            zetik-assist ACTIVE
          </span>

          {status.code && (
            <span
              data-testid="assist-banner-code"
              className="rounded-[var(--radius-control)] bg-[#0f172a] px-2.5 py-0.5 font-mono tabular-mono text-sm font-bold tracking-wider text-[#F59E0B]"
            >
              {status.code}
            </span>
          )}

          <span className="text-xs font-semibold" data-testid="assist-banner-level">
            {levelDescription}
          </span>

          <span className="inline-flex items-center gap-1 rounded-[var(--radius-control)] bg-black/10 px-2 py-0.5 font-mono tabular-mono text-xs font-semibold">
            <Clock className="h-3.5 w-3.5" />
            {formatCountdown(status.expires_at, nowMs)}
          </span>
        </div>

        <div className="flex items-center gap-2">
          <Button
            type="button"
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => {
              void onExtend();
            }}
            className="border-[#0f172a]/30 bg-white/90 text-[#0f172a] hover:bg-white"
          >
            <PlusCircle className="h-3.5 w-3.5" />
            +60m Extend
          </Button>

          <Button
            type="button"
            size="sm"
            variant="danger"
            disabled={busy}
            data-testid="assist-kill-switch"
            onClick={() => {
              void onKill();
            }}
            className="bg-[#EF4444] font-bold text-white shadow-sm hover:bg-[#dc2626]"
          >
            <OctagonX className="h-4 w-4" />
            Kill Switch
          </Button>
        </div>
      </div>
    </div>
  );
}
