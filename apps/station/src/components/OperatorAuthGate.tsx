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
          <span className="text-xs font-bold tracking-wider text-[#94A3B8] uppercase">
            Select Line
          </span>
          {kiosks.map((kiosk) => (
            <button
              key={kiosk.id}
              type="button"
              onClick={() => onSelectStation(kiosk.id)}
              className={`station-btn-touch px-5 text-sm font-bold ${
                kiosk.id === selectedStationId
                  ? "border-2 border-[#F97316] bg-[#F97316]/15 text-[#F1F5F9]"
                  : "border border-[#262C38] bg-[#0D0F13] text-[#CBD5E1]"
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
            <div className="flex items-center gap-3 text-[#F97316]">
              <ScanLine className="h-7 w-7" aria-hidden="true" />
              <h2 className="text-xl font-bold text-[#F1F5F9]">Badge Scan (1-Second Login)</h2>
            </div>
            <p className="text-sm text-[#94A3B8]">
              Present your RFID or barcode operator badge to the USB scanner to unlock this station.
            </p>
          </div>

          <form onSubmit={handleBadgeSubmit} className="space-y-4">
            <label htmlFor="station-badge-input" className="block text-xs font-bold tracking-wider text-[#94A3B8] uppercase">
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
              className="station-well min-h-[64px] w-full px-4 font-mono text-lg text-[#F1F5F9] placeholder-[#64748B]"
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
            <div className="flex items-center gap-3 text-[#F97316]">
              <KeyRound className="h-6 w-6" aria-hidden="true" />
              <h2 className="text-xl font-bold text-[#F1F5F9]">Gloved PIN Keypad</h2>
            </div>
            <div
              aria-label="PIN progress"
              className="station-well flex min-h-[48px] min-w-[140px] items-center justify-center px-4 font-mono text-2xl tracking-[0.35em] text-[#F1F5F9]"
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
                className="station-btn-touch border border-[#262C38] bg-[#0D0F13] font-mono text-2xl font-bold text-[#F1F5F9] hover:border-[#F97316]"
              >
                {digit}
              </button>
            ))}
            <button
              type="button"
              onClick={() => setPin("")}
              className="station-btn-touch border border-[#262C38] bg-[#0D0F13] text-sm font-bold text-[#94A3B8] uppercase hover:border-[#EF4444] hover:text-[#F1F5F9]"
            >
              Clear
            </button>
            <button
              type="button"
              onClick={() => handlePinDigit("0")}
              className="station-btn-touch border border-[#262C38] bg-[#0D0F13] font-mono text-2xl font-bold text-[#F1F5F9] hover:border-[#F97316]"
            >
              0
            </button>
            <button
              type="button"
              aria-label="Backspace"
              onClick={() => setPin((prev) => prev.slice(0, -1))}
              className="station-btn-touch flex items-center justify-center border border-[#262C38] bg-[#0D0F13] text-[#CBD5E1] hover:border-[#F97316]"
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
