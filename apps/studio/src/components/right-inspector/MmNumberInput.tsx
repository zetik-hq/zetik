import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { formatUmToMmInput, parseMmToUm } from "../../lib/mm-units.js";

export interface MmNumberInputProps {
  label: string;
  valueUm: number;
  onCommitUm: (nextUm: number) => void;
  minUm?: number;
  maxUm?: number;
  stepMm?: string;
  testId?: string;
  disabled?: boolean;
}

/**
 * Millimeter numeric input that deterministically converts decimal strings to/from
 * integer micrometers (`i64`) without floating-point drift.
 */
export function MmNumberInput({
  label,
  valueUm,
  onCommitUm,
  minUm,
  maxUm,
  stepMm = "0.5",
  testId,
  disabled = false,
}: MmNumberInputProps) {
  const inputId = useId();
  const formatted = formatUmToMmInput(valueUm);
  const [draft, setDraft] = useState(formatted);

  useEffect(() => {
    setDraft(formatUmToMmInput(valueUm));
  }, [valueUm]);

  const commit = () => {
    const parsed = parseMmToUm(draft);
    if (parsed === null) {
      setDraft(formatUmToMmInput(valueUm));
      return;
    }
    let clamped = parsed;
    if (minUm !== undefined && clamped < minUm) {
      clamped = minUm;
    }
    if (maxUm !== undefined && clamped > maxUm) {
      clamped = maxUm;
    }
    setDraft(formatUmToMmInput(clamped));
    if (clamped !== valueUm) {
      onCommitUm(clamped);
    }
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      commit();
      event.currentTarget.blur();
    } else if (event.key === "Escape") {
      event.preventDefault();
      setDraft(formatUmToMmInput(valueUm));
      event.currentTarget.blur();
    }
  };

  return (
    <label htmlFor={inputId} className="flex flex-col gap-1">
      <span className="text-[11px] text-[var(--text-muted)]">{label}</span>
      <input
        id={inputId}
        type="text"
        inputMode="decimal"
        data-testid={testId}
        data-step-mm={stepMm}
        disabled={disabled}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={handleKeyDown}
        className="font-mono h-7 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)] disabled:opacity-50"
      />
    </label>
  );
}
