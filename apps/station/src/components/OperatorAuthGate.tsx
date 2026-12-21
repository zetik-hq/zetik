import { Delete, KeyRound, ScanLine } from "lucide-react";
import { type FormEvent, useState } from "react";
import type { StationKioskSummary } from "../api.js";

export interface OperatorAuthGateProps {
  kiosks: StationKioskSummary[];
  selectedStationId: string;
  onSelectStation: (stationId: string) => void;
  onSubmitBadge: (badge: string) => Promise<void>;
  onSubmitPin: (pin: string) => Promise<void>;
  errorMessage: string | null;
  busy: boolean;
}

const KEYPAD_DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9"] as const;

export function OperatorAuthGate({
  kiosks,
  selectedStationId,
  onSelectStation,
  onSubmitBadge,
  onSubmitPin,
  errorMessage,
  busy,
}: OperatorAuthGateProps) {
  const [badge, setBadge] = useState("");
  const [pin, setPin] = useState("");

  const handleBadgeSubmit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = badge.trim();
    if (!trimmed || busy) {
      return;
    }
    void onSubmitBadge(trimmed).finally(() => setBadge(""));
  };

  const handlePinDigit = (digit: string) => {
    if (busy || pin.length >= 12) {
      return;
    }
    setPin((prev) => `${prev}${digit}`);
  };

  const handlePinSubmit = () => {
    if (pin.length < 4 || busy) {
      return;
    }
    void onSubmitPin(pin).finally(() => setPin(""));
  };

  return (
    <main className="mx-auto flex w-full max-w-5xl flex-1 flex-col justify-center gap-6 p-6">
      {kiosks.length > 1 && (
        <section className="station-card flex flex-wrap items-center gap-3 p-4">
          <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
            Select Line
          </span>
          {kiosks.map((kiosk) => (
            <button
              key={kiosk.id}
              type="button"
              onClick={() => onSelectStation(kiosk.id)}
              className={`station-btn-touch px-5 text-sm font-bold ${
                kiosk.id === selectedStationId
                  ? "border-2 border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 text-[var(--text-primary)]"
                  : "border border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)]"
              }`}
            >
              {kiosk.name}
            </button>
          ))}
        </section>
      )}

      {errorMessage && (
        <div
          role="alert"
          className="rounded-[8px] border border-[#EF4444] bg-[#EF4444]/15 px-5 py-4 text-base font-bold text-[#FEE2E2]"
        >
          {errorMessage}
        </div>
      )}

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        {/* Left: 1-second RFID / Barcode Badge Scan */}
        <section className="station-card flex flex-col justify-between gap-6 p-6">
          <div className="space-y-3">
            <div className="flex items-center gap-3 text-[var(--color-thermal-orange)]">
              <ScanLine className="h-7 w-7" aria-hidden="true" />
              <h2 className="text-xl font-bold text-[var(--text-primary)]">Badge Scan (1-Second Login)</h2>
            </div>
            <p className="text-sm text-[var(--text-muted)]">
              Present your RFID or barcode operator badge to the USB scanner to unlock this station.
            </p>
          </div>

          <form onSubmit={handleBadgeSubmit} className="space-y-4">
            <label htmlFor="station-badge-input" className="block text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
              Badge scan
            </label>
            <input
              id="station-badge-input"
              type="password"
              autoFocus
              autoComplete="off"
              value={badge}
              onChange={(e) => setBadge(e.target.value)}
              placeholder="Scan operator badge..."
              className="station-well min-h-[64px] w-full px-4 font-mono text-lg text-[var(--text-primary)] placeholder-[var(--text-muted)]"
            />
            <button
              type="submit"
              disabled={busy || badge.trim().length === 0}
              className="station-btn-primary w-full text-lg uppercase"
            >
              Unlock with Badge
            </button>
          </form>
        </section>

        {/* Right: Gloved Numeric PIN Keypad */}
        <section className="station-card flex flex-col gap-4 p-6">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-3 text-[var(--color-thermal-orange)]">
              <KeyRound className="h-6 w-6" aria-hidden="true" />
              <h2 className="text-xl font-bold text-[var(--text-primary)]">Gloved PIN Keypad</h2>
            </div>
            <div
              aria-label="PIN progress"
              className="station-well flex min-h-[48px] min-w-[140px] items-center justify-center px-4 font-mono text-2xl tracking-[0.35em] text-[var(--text-primary)]"
            >
              {pin.length > 0 ? "•".repeat(pin.length) : "----"}
            </div>
          </div>

          <div className="grid grid-cols-3 gap-3">
            {KEYPAD_DIGITS.map((digit) => (
              <button
                key={digit}
                type="button"
                onClick={() => handlePinDigit(digit)}
                className="station-btn-touch border border-[var(--border-subtle)] bg-[var(--surface-0)] font-mono text-2xl font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                {digit}
              </button>
            ))}
            <button
              type="button"
              onClick={() => setPin("")}
              className="station-btn-touch border border-[var(--border-subtle)] bg-[var(--surface-0)] text-sm font-bold text-[var(--text-muted)] uppercase hover:border-[#EF4444] hover:text-[var(--text-primary)]"
            >
              Clear
            </button>
            <button
              type="button"
              onClick={() => handlePinDigit("0")}
              className="station-btn-touch border border-[var(--border-subtle)] bg-[var(--surface-0)] font-mono text-2xl font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
            >
              0
            </button>
            <button
              type="button"
              aria-label="Backspace"
              onClick={() => setPin((prev) => prev.slice(0, -1))}
              className="station-btn-touch flex items-center justify-center border border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)]"
            >
              <Delete className="h-6 w-6" aria-hidden="true" />
            </button>
          </div>

          <button
            type="button"
            disabled={busy || pin.length < 4}
            onClick={handlePinSubmit}
            className="station-btn-primary w-full text-lg uppercase"
          >
            Sign In
          </button>
        </section>
      </div>
    </main>
  );
}
