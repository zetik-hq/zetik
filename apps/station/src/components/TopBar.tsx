import { AlertTriangle, LogOut, Radio, UserCheck, Volume2, VolumeX } from "lucide-react";
import type { StationOperatorPublic } from "../api.js";

export interface TopBarProps {
  stationName: string;
  operator: StationOperatorPublic | null;
  sseConnected: boolean;
  audioMuted?: boolean;
  onToggleMute?: () => void;
  onLogout: () => void;
}

export function TopBar({
  stationName,
  operator,
  sseConnected,
  audioMuted = false,
  onToggleMute,
  onLogout,
}: TopBarProps) {
  return (
    <div className="flex flex-col">
      <header className="flex items-center justify-between gap-4 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
        <div className="flex items-center gap-4">
          {/* Tier 2 Application Badge: B3 core nested inside concentric B2 well */}
          <div
            data-testid="station-tier2-badge"
            className="station-badge-tier2-well flex items-center"
          >
            <div className="station-badge-tier2-core flex items-center gap-2.5 px-3 py-1.5">
              <span className="inline-flex h-7 w-7 items-center justify-center rounded-[4px] bg-[var(--surface-0)] font-mono text-sm font-black text-[var(--color-thermal-orange)]">
                Z
              </span>
              <div className="leading-tight">
                <div className="text-xs font-bold tracking-widest text-[var(--text-primary)] uppercase">
                  Zetik Station
                </div>
                <div className="font-mono text-[10px] tracking-wider text-[var(--text-muted)] uppercase">
                  KIOSK T2
                </div>
              </div>
            </div>
          </div>

          <div className="h-8 w-px bg-[var(--border-subtle)]" aria-hidden="true" />

          <div>
            <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
              Active Line
            </div>
            <h1 className="text-lg font-bold tracking-tight text-[var(--text-primary)]">{stationName}</h1>
          </div>
        </div>

        <div className="flex items-center gap-3">
          {onToggleMute && (
            <button
              type="button"
              onClick={onToggleMute}
              aria-pressed={audioMuted}
              aria-label={audioMuted ? "Unmute audio feedback" : "Mute audio feedback"}
              className={`station-btn-touch flex items-center gap-2 border px-4 text-sm font-semibold ${
                audioMuted
                  ? "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-muted)]"
                  : "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              }`}
            >
              {audioMuted ? (
                <VolumeX className="h-5 w-5 text-[var(--text-muted)]" aria-hidden="true" />
              ) : (
                <Volume2 className="h-5 w-5 text-[#10B981]" aria-hidden="true" />
              )}
              <span>{audioMuted ? "Muted" : "Audio"}</span>
            </button>
          )}

          {/* Optical Green #10B981 strictly reserved for machine/system status */}
          <div
            className={`flex min-h-[48px] items-center gap-2 rounded-[8px] border px-3.5 py-2 text-xs font-semibold tracking-wide uppercase ${
              sseConnected
                ? "border-[#10B981]/40 bg-[#10B981]/10 text-[#10B981]"
                : "border-[#EF4444]/60 bg-[#EF4444]/15 text-[#f87171]"
            }`}
          >
            <Radio className="h-4 w-4" aria-hidden="true" />
            <span>{sseConnected ? "Edge Online" : "Edge Offline"}</span>
          </div>

          {operator && (
            <>
              <div className="station-well flex min-h-[64px] items-center gap-3 px-4 py-2">
                <UserCheck className="h-5 w-5 text-[#10B981]" aria-hidden="true" />
                <div className="leading-tight">
                  <div className="text-sm font-bold text-[var(--text-primary)]">{operator.display_name}</div>
                  <div className="font-mono text-[11px] text-[var(--text-muted)]">{operator.role}</div>
                </div>
              </div>

              <button
                type="button"
                onClick={onLogout}
                className="station-btn-touch flex items-center gap-2 border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-sm font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                <LogOut className="h-5 w-5" aria-hidden="true" />
                <span>Sign Out</span>
              </button>
            </>
          )}
        </div>
      </header>

      {!sseConnected && (
        <div
          role="alert"
          className="flex items-center justify-center gap-3 border-b border-[#EF4444] bg-[#EF4444]/20 px-6 py-3 text-sm font-bold text-[#FEE2E2]"
        >
          <AlertTriangle className="h-5 w-5 shrink-0 text-[#f87171]" aria-hidden="true" />
          <span>
            Disconnected from Zetik Edge — live state paused. Check LAN cable or Edge daemon before
            printing.
          </span>
        </div>
      )}
    </div>
  );
}
