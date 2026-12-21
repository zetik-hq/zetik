import { CircleCheck, CircleX, RadioTower } from "lucide-react";
import type { RfidCounters, RfidDecision, RfidReconciliationRequiredEvent } from "../api.js";

export interface RfidDecisionPromptProps {
  pending: RfidReconciliationRequiredEvent | null;
  errorMessage: string | null;
  busy: boolean;
  onDecide: (decision: RfidDecision) => void;
}

function formatCounters(counters: RfidCounters | undefined): string {
  return counters ? `valid ${counters.valid} · void ${counters.void}` : "unavailable";
}

/** Blocking prompt for a lost RFID read-back the `~RV` counters could not explain. */
export function RfidDecisionPrompt({
  pending,
  errorMessage,
  busy,
  onDecide,
}: RfidDecisionPromptProps) {
  if (!pending) {
    return null;
  }

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="rfid-decision-title"
      data-testid="rfid-decision-prompt"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--color-thermal-orange-ink)]/90 p-6 backdrop-blur-sm"
    >
      <div className="w-full max-w-2xl space-y-5 rounded-[12px] border-2 border-[#F59E0B] bg-[var(--surface-0)] p-6 shadow-2xl">
        <div className="flex items-center gap-4 rounded-[8px] border border-[#F59E0B] bg-[#F59E0B] px-5 py-4 text-[var(--color-thermal-orange-ink)]">
          <RadioTower className="h-10 w-10 shrink-0" aria-hidden="true" />
          <div>
            <h2 id="rfid-decision-title" className="text-2xl font-black tracking-wide uppercase">
              RFID read-back lost: job paused
            </h2>
            <p className="text-sm font-bold">
              The printer counters do not explain this tag. Check the label, then decide.
            </p>
          </div>
        </div>

        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm text-[var(--text-primary)]">
          <dt className="font-semibold text-[var(--text-muted)]">Job</dt>
          <dd className="font-mono">{pending.job_id}</dd>
          <dt className="font-semibold text-[var(--text-muted)]">Label</dt>
          <dd className="font-mono">#{pending.sequence}</dd>
          {pending.sscc ? (
            <>
              <dt className="font-semibold text-[var(--text-muted)]">Serial</dt>
              <dd className="font-mono">{pending.sscc}</dd>
            </>
          ) : null}
          <dt className="font-semibold text-[var(--text-muted)]">Intended EPC</dt>
          <dd className="font-mono break-all">{pending.intended_epc}</dd>
          <dt className="font-semibold text-[var(--text-muted)]">Expected</dt>
          <dd className="font-mono">{formatCounters(pending.expected)}</dd>
          <dt className="font-semibold text-[var(--text-muted)]">Observed</dt>
          <dd className="font-mono">{formatCounters(pending.observed)}</dd>
        </dl>

        {errorMessage ? (
          <p role="status" className="text-sm font-bold text-[#FCA5A5]">
            {errorMessage}
          </p>
        ) : null}

        <div className="grid grid-cols-2 gap-4">
          <button
            type="button"
            disabled={busy}
            onClick={() => onDecide("confirm")}
            className="station-btn-touch flex items-center justify-center gap-2 rounded-[8px] border-2 border-[#10B981] bg-[#10B981]/15 px-5 text-base font-black tracking-wide text-[#10B981] uppercase disabled:opacity-50"
          >
            <CircleCheck className="h-6 w-6" aria-hidden="true" />
            Confirm the label
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => onDecide("void")}
            className="station-btn-touch flex items-center justify-center gap-2 rounded-[8px] border-2 border-[#EF4444] bg-[#EF4444]/15 px-5 text-base font-black tracking-wide text-[#f87171] uppercase disabled:opacity-50"
          >
            <CircleX className="h-6 w-6" aria-hidden="true" />
            Void the label
          </button>
        </div>
      </div>
    </div>
  );
}
