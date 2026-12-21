import { Delete, KeyRound, ScanBarcode, ShieldAlert, Unlock } from "lucide-react";
import { type FormEvent, useState } from "react";
import type { MatchVerifyLockInfo } from "../api.js";

export interface MatchVerifyLockOverlayProps {
  lockInfo: MatchVerifyLockInfo | null;
  errorMessage: string | null;
  busy: boolean;
  onUnlock: (credentials: { badge?: string; pin?: string; note?: string }) => Promise<void>;
}

const KEYPAD_DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] as const;

export function MatchVerifyLockOverlay({
  lockInfo,
  errorMessage,
  busy,
  onUnlock,
}: MatchVerifyLockOverlayProps) {
  const [mode, setMode] = useState<"badge" | "pin">("badge");
  const [badgeInput, setBadgeInput] = useState("");
  const [pinInput, setPinInput] = useState("");
  const [noteInput, setNoteInput] = useState("");

  const handleBadgeSubmit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = badgeInput.trim();
    if (!trimmed || busy) {
      return;
    }
    const trimmedNote = noteInput.trim();
    setBadgeInput("");
    void onUnlock(trimmedNote ? { badge: trimmed, note: trimmedNote } : { badge: trimmed });
  };

  const handlePinSubmit = () => {
    const trimmed = pinInput.trim();
    if (!trimmed || busy) {
      return;
    }
    const trimmedNote = noteInput.trim();
    setPinInput("");
    void onUnlock(trimmedNote ? { pin: trimmed, note: trimmedNote } : { pin: trimmed });
  };

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="match-verify-lock-title"
      data-testid="match-verify-lock-overlay"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[#7F1D1D]/95 p-6 backdrop-blur-sm"
    >
      <div className="w-full max-w-3xl rounded-[12px] border-2 border-[#EF4444] bg-[var(--surface-0)] p-6 shadow-2xl">
        {/* Safety Red Blocking Header */}
        <div className="flex items-center gap-4 rounded-[8px] border border-[#EF4444] bg-[#EF4444] px-5 py-4 text-[var(--color-thermal-orange-ink)]">
          <ShieldAlert className="h-10 w-10 shrink-0" aria-hidden="true" />
          <div>
            <h2
              id="match-verify-lock-title"
              className="text-2xl font-black tracking-wide uppercase"
            >
              MATCH &amp; VERIFY MISMATCH — STATION LOCKED
            </h2>
            <p className="text-sm font-bold">
              {lockInfo?.phase === "POST_PRINT"
                ? "Post-Print carton label mismatch detected. All printing is blocked."
                : "Pre-Print raw-material tote mismatch detected. All printing is blocked."}
            </p>
          </div>
        </div>

        {/* Expected vs Scanned Payload Comparison */}
        <div className="mt-5 grid grid-cols-1 gap-4 md:grid-cols-2">
          <div className="station-well border-[#10B981]/50 p-4">
            <div className="text-xs font-bold tracking-wider text-[#10B981] uppercase">
              Expected Payload
            </div>
            <div
              data-testid="lock-expected-payload"
              className="mt-1.5 break-all font-mono text-lg font-bold text-[var(--text-primary)]"
            >
              {lockInfo?.expected ?? "—"}
            </div>
          </div>

          <div className="station-well border-[#EF4444] p-4">
            <div className="text-xs font-bold tracking-wider text-[#f87171] uppercase">
              Scanned Payload
            </div>
            <div
              data-testid="lock-scanned-payload"
              className="mt-1.5 break-all font-mono text-lg font-bold text-[#FEE2E2]"
            >
              {lockInfo?.scanned ?? "—"}
            </div>
          </div>
        </div>

        {lockInfo?.reason && (
          <div className="mt-3 rounded-[8px] border border-[#EF4444]/50 bg-[#EF4444]/10 px-4 py-2.5 font-mono text-sm text-[#FECACA]">
            {lockInfo.reason}
          </div>
        )}

        {errorMessage && (
          <div
            role="alert"
            className="mt-3 rounded-[8px] border border-[#F59E0B] bg-[#F59E0B]/15 px-4 py-3 text-sm font-bold text-[#FEF3C7]"
          >
            {errorMessage}
          </div>
        )}

        {/* Supervisor Unlock Controls */}
        <div className="mt-5 border-t border-[var(--border-subtle)] pt-5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="text-sm font-bold tracking-wider text-[var(--text-primary)] uppercase">
              Supervisor Authorization Required
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => setMode("badge")}
                className={`station-btn-touch flex items-center gap-2 border px-4 text-sm font-bold ${
                  mode === "badge"
                    ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 text-[var(--color-thermal-orange)]"
                    : "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-secondary)]"
                }`}
              >
                <ScanBarcode className="h-5 w-5" aria-hidden="true" />
                <span>Supervisor Badge</span>
              </button>
              <button
                type="button"
                onClick={() => setMode("pin")}
                className={`station-btn-touch flex items-center gap-2 border px-4 text-sm font-bold ${
                  mode === "pin"
                    ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 text-[var(--color-thermal-orange)]"
                    : "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-secondary)]"
                }`}
              >
                <KeyRound className="h-5 w-5" aria-hidden="true" />
                <span>Supervisor PIN</span>
              </button>
            </div>
          </div>

          <div className="mt-3">
            <label
              htmlFor="supervisor-unlock-note"
              className="block text-xs font-semibold tracking-wider text-[var(--text-muted)] uppercase"
            >
              Corrective Action Note (optional)
            </label>
            <input
              id="supervisor-unlock-note"
              type="text"
              value={noteInput}
              onChange={(e) => setNoteInput(e.target.value)}
              placeholder="e.g. Quarantined wrong tote and verified batch"
              className="station-well mt-1.5 w-full px-4 py-3 text-sm text-[var(--text-primary)] placeholder-[var(--text-muted)]"
            />
          </div>

          {mode === "badge" ? (
            <form onSubmit={handleBadgeSubmit} className="mt-4 flex flex-col gap-3 sm:flex-row">
              <label htmlFor="supervisor-badge-input" className="sr-only">
                Supervisor badge scan
              </label>
              <input
                id="supervisor-badge-input"
                type="password"
                value={badgeInput}
                onChange={(e) => setBadgeInput(e.target.value)}
                placeholder="Scan SUPERVISOR badge..."
                disabled={busy}
                className="station-well min-h-[64px] flex-1 px-4 font-mono text-lg text-[var(--text-primary)] placeholder-[var(--text-muted)]"
              />
              <button
                type="submit"
                disabled={busy || !badgeInput.trim()}
                className="station-btn-primary flex min-h-[64px] items-center justify-center gap-2 px-6 text-base uppercase"
              >
                <Unlock className="h-5 w-5" aria-hidden="true" />
                <span>Unlock Station</span>
              </button>
            </form>
          ) : (
            <div className="mt-4 space-y-3">
              <div className="station-well flex min-h-[64px] items-center justify-between px-4">
                <span className="font-mono text-2xl tracking-[0.4em] text-[var(--text-primary)]">
                  {"•".repeat(pinInput.length) || "ENTER PIN"}
                </span>
                <button
                  type="button"
                  aria-label="Clear supervisor PIN"
                  onClick={() => setPinInput((p) => p.slice(0, -1))}
                  className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-1)] px-4 text-[var(--text-secondary)]"
                >
                  <Delete className="h-6 w-6" aria-hidden="true" />
                </button>
              </div>
              <div className="grid grid-cols-5 gap-2">
                {KEYPAD_DIGITS.map((digit) => (
                  <button
                    key={digit}
                    type="button"
                    aria-label={`Supervisor PIN ${digit}`}
                    disabled={busy}
                    onClick={() => setPinInput((p) => (p.length < 12 ? `${p}${digit}` : p))}
                    className="station-btn-touch border border-[var(--border-strong)] bg-[var(--surface-1)] font-mono text-2xl font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
                  >
                    {digit}
                  </button>
                ))}
              </div>
              <button
                type="button"
                disabled={busy || !pinInput.trim()}
                onClick={handlePinSubmit}
                className="station-btn-primary flex min-h-[72px] w-full items-center justify-center gap-2 text-lg uppercase"
              >
                <Unlock className="h-6 w-6" aria-hidden="true" />
                <span>Unlock Station with PIN</span>
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
