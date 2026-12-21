import { CheckCircle2, Delete, KeyRound, RotateCcw, ScanLine, ShieldAlert, X } from "lucide-react";
import { useEffect, useState } from "react";
import type {
  ControlledReprintRequest,
  ControlledReprintResponse,
  StationOperatorPublic,
  StationPrintJobSummary,
} from "../api.js";

export interface ControlledReprintModalProps {
  operator: StationOperatorPublic;
  jobs: StationPrintJobSummary[];
  loadingJobs: boolean;
  reasons: string[];
  maxReprintsPerJob: number | null;
  onSubmitReprint: (payload: ControlledReprintRequest) => Promise<ControlledReprintResponse>;
  onClose: () => void;
}

const DEFAULT_REASONS = [
  "DAMAGED_LABEL",
  "ROLL_CHANGE",
  "PRINT_DEFECT",
  "PEEL_ERROR",
  "OTHER",
] as const;

const KEYPAD_DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9"] as const;

function formatReasonLabel(code: string): string {
  return code.replaceAll("_", " ");
}

export function ControlledReprintModal({
  operator,
  jobs,
  loadingJobs,
  reasons,
  maxReprintsPerJob,
  onSubmitReprint,
  onClose,
}: ControlledReprintModalProps) {
  const effectiveReasons = reasons.length > 0 ? reasons : [...DEFAULT_REASONS];
  const requiresSupervisorOverride = operator.role === "OPERATOR";

  const [selectedJobId, setSelectedJobId] = useState<string>("");
  const [selectedReason, setSelectedReason] = useState<string>("");
  const [note, setNote] = useState<string>("");
  const [supervisorBadge, setSupervisorBadge] = useState<string>("");
  const [supervisorPin, setSupervisorPin] = useState<string>("");
  const [submitting, setSubmitting] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [result, setResult] = useState<ControlledReprintResponse | null>(null);

  useEffect(() => {
    if (!selectedJobId && jobs.length > 0) {
      const firstEligible = jobs.find((job) => {
        const cap = job.max_reprints_per_job ?? maxReprintsPerJob;
        return cap == null || job.reprint_count < cap;
      });
      setSelectedJobId(firstEligible?.job_id ?? jobs[0]?.job_id ?? "");
    }
  }, [jobs, maxReprintsPerJob, selectedJobId]);

  const selectedJob = jobs.find((job) => job.job_id === selectedJobId) ?? null;
  const activeCap = selectedJob?.max_reprints_per_job ?? maxReprintsPerJob;
  const isCapReached =
    selectedJob != null && activeCap != null && selectedJob.reprint_count >= activeCap;
  const needsNote = selectedReason === "OTHER";
  const hasNote = note.trim().length > 0;
  const hasSupervisorCredential =
    supervisorBadge.trim().length > 0 || supervisorPin.trim().length >= 4;

  const canSubmit =
    !submitting &&
    selectedJob != null &&
    !isCapReached &&
    selectedReason.length > 0 &&
    (!needsNote || hasNote) &&
    (!requiresSupervisorOverride || hasSupervisorCredential);

  const handleConfirm = async () => {
    if (!canSubmit || !selectedJob) {
      return;
    }
    setSubmitting(true);
    setErrorMessage(null);
    const payload: ControlledReprintRequest = {
      original_job_id: selectedJob.job_id,
      reason: selectedReason,
    };
    const trimmedNote = note.trim();
    if (trimmedNote.length > 0) {
      payload.note = trimmedNote;
    }
    if (requiresSupervisorOverride) {
      const trimmedBadge = supervisorBadge.trim();
      const trimmedPin = supervisorPin.trim();
      if (trimmedBadge.length > 0) {
        payload.supervisor_badge = trimmedBadge;
      } else if (trimmedPin.length > 0) {
        payload.supervisor_pin = trimmedPin;
      }
    }
    try {
      const resp = await onSubmitReprint(payload);
      setResult(resp);
      setSupervisorBadge("");
      setSupervisorPin("");
    } catch (err: unknown) {
      setErrorMessage(err instanceof Error ? err.message : "Controlled reprint failed");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Controlled Reprint"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-5"
    >
      <div className="station-card flex max-h-[92vh] w-full max-w-5xl flex-col gap-5 overflow-hidden p-6">
        <div className="flex items-center justify-between gap-4 border-b border-[var(--border-subtle)] pb-4">
          <div className="flex items-center gap-3">
            <RotateCcw className="h-6 w-6 text-[var(--color-thermal-orange)]" aria-hidden="true" />
            <div>
              <h2 className="text-xl font-bold text-[var(--text-primary)]">Controlled Reprint</h2>
              <p className="text-sm text-[var(--text-muted)]">
                Re-issues the exact original template commit and SSCC and seals a{" "}
                <span className="font-mono text-[var(--text-secondary)]">LABEL_REPRINTED</span> audit entry.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close controlled reprint"
            className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-[var(--text-primary)]"
          >
            <X className="h-6 w-6" aria-hidden="true" />
          </button>
        </div>

        {errorMessage && (
          <div
            role="alert"
            className="rounded-[8px] border border-[#EF4444] bg-[#EF4444]/15 px-5 py-3 text-sm font-bold text-[#FEE2E2]"
          >
            {errorMessage}
          </div>
        )}

        {result && (
          <div
            role="status"
            className="flex flex-wrap items-center justify-between gap-3 rounded-[8px] border border-[#10B981] bg-[#10B981]/15 px-5 py-4 text-sm font-semibold text-[#D1FAE5]"
          >
            <div className="flex items-center gap-2.5">
              <CheckCircle2 className="h-5 w-5 shrink-0 text-[#10B981]" aria-hidden="true" />
              <span>
                Reprinted <span className="font-mono font-bold">{result.job_id}</span> from{" "}
                <span className="font-mono">{result.original_job_id}</span> ({result.reprint_reason}
                {result.approver_operator ? ` · Approved by ${result.approver_operator}` : ""})
              </span>
            </div>
            <button
              type="button"
              onClick={onClose}
              className="station-btn-touch border border-[#10B981] bg-[var(--surface-0)] px-5 text-sm font-bold text-[#10B981]"
            >
              Done
            </button>
          </div>
        )}

        <div className="grid flex-1 grid-cols-1 gap-5 overflow-y-auto pr-1 lg:grid-cols-12">
          {/* Left column: Recent Jobs */}
          <div className="space-y-3 lg:col-span-5">
            <h3 className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
              1. Select Original Print Job
            </h3>
            {loadingJobs ? (
              <div className="station-well p-6 text-center font-mono text-sm text-[var(--text-muted)]">
                Loading recent station jobs...
              </div>
            ) : jobs.length === 0 ? (
              <div className="station-well p-6 text-center text-sm text-[var(--text-muted)]">
                No print jobs recorded on this station yet.
              </div>
            ) : (
              <div className="space-y-2.5">
                {jobs.map((job) => {
                  const cap = job.max_reprints_per_job ?? maxReprintsPerJob;
                  const capped = cap != null && job.reprint_count >= cap;
                  const isSelected = job.job_id === selectedJobId;
                  return (
                    <button
                      key={job.job_id}
                      type="button"
                      onClick={() => {
                        setSelectedJobId(job.job_id);
                        setErrorMessage(null);
                      }}
                      className={`station-btn-touch flex w-full flex-col gap-1.5 border p-4 text-left ${
                        isSelected
                          ? "border-2 border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10"
                          : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:border-[var(--color-thermal-orange)]"
                      }`}
                    >
                      <div className="flex w-full items-center justify-between gap-2">
                        <span className="font-mono text-sm font-bold text-[var(--text-primary)]">
                          {job.job_id}
                        </span>
                        <span
                          className={`rounded-[4px] px-2 py-0.5 font-mono text-[11px] font-bold ${
                            capped
                              ? "bg-[#EF4444]/20 text-[#FCA5A5]"
                              : "bg-[var(--surface-1)] text-[var(--text-secondary)]"
                          }`}
                        >
                          {cap != null ? `${job.reprint_count}/${cap} reprints` : `${job.reprint_count} reprints`}
                        </span>
                      </div>
                      <div className="flex flex-wrap gap-x-3 gap-y-1 font-mono text-xs text-[var(--text-muted)]">
                        {job.of_number && <span>{job.of_number}</span>}
                        {job.sku && <span>{job.sku}</span>}
                        {job.locked_lot && <span>LOT {job.locked_lot}</span>}
                      </div>
                      {job.sscc && (
                        <div className="font-mono text-xs text-[#10B981]">SSCC {job.sscc}</div>
                      )}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Right column: Canonical Reasons + Optional Note + Inline Supervisor Override */}
          <div className="space-y-5 lg:col-span-7">
            <div className="space-y-3">
              <h3 className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
                2. Select Canonical Reason
              </h3>
              <div className="grid grid-cols-2 gap-3">
                {effectiveReasons.map((reason) => {
                  const active = selectedReason === reason;
                  return (
                    <button
                      key={reason}
                      type="button"
                      onClick={() => {
                        setSelectedReason(reason);
                        setErrorMessage(null);
                      }}
                      className={`station-btn-touch flex flex-col items-start justify-center border px-4 py-3 text-left ${
                        active
                          ? "border-2 border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 text-[var(--text-primary)]"
                          : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)]"
                      }`}
                    >
                      <span className="font-mono text-sm font-bold">{reason}</span>
                      <span className="text-xs text-[var(--text-muted)]">{formatReasonLabel(reason)}</span>
                    </button>
                  );
                })}
              </div>
            </div>

            {(needsNote || note.length > 0) && (
              <div className="space-y-2">
                <label
                  htmlFor="reprint-note-input"
                  className="block text-xs font-bold tracking-wider text-[#F59E0B] uppercase"
                >
                  Reprint note {needsNote ? "(Required for OTHER)" : "(Optional)"}
                </label>
                <input
                  id="reprint-note-input"
                  type="text"
                  value={note}
                  onChange={(e) => setNote(e.target.value)}
                  placeholder="Describe the defect or reason..."
                  className="station-well min-h-[64px] w-full px-4 text-base text-[var(--text-primary)] placeholder-[var(--text-muted)]"
                />
              </div>
            )}

            {requiresSupervisorOverride && (
              <div className="space-y-4 rounded-[8px] border border-[#F59E0B]/60 bg-[#F59E0B]/10 p-4">
                <div className="flex items-center gap-2.5 text-[#F59E0B]">
                  <ShieldAlert className="h-5 w-5 shrink-0" aria-hidden="true" />
                  <div>
                    <div className="text-sm font-bold text-[#FEF3C7]">
                      Supervisor Override Required
                    </div>
                    <div className="text-xs text-[#FDE68A]">
                      Signed-in operator ({operator.display_name}) remains active. Scan a SUPERVISOR
                      badge or enter a SUPERVISOR PIN below.
                    </div>
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label
                      htmlFor="supervisor-badge-input"
                      className="mb-1 flex items-center gap-1.5 text-xs font-bold tracking-wider text-[var(--text-secondary)] uppercase"
                    >
                      <ScanLine className="h-4 w-4 text-[var(--color-thermal-orange)]" aria-hidden="true" />
                      Supervisor badge
                    </label>
                    <input
                      id="supervisor-badge-input"
                      type="password"
                      autoComplete="off"
                      value={supervisorBadge}
                      onChange={(e) => {
                        setSupervisorBadge(e.target.value);
                        if (e.target.value.trim().length > 0) {
                          setSupervisorPin("");
                        }
                      }}
                      placeholder="Scan supervisor badge..."
                      className="station-well min-h-[64px] w-full px-4 font-mono text-base text-[var(--text-primary)] placeholder-[var(--text-muted)]"
                    />
                  </div>

                  <div>
                    <label
                      htmlFor="supervisor-pin-input"
                      className="mb-1 flex items-center gap-1.5 text-xs font-bold tracking-wider text-[var(--text-secondary)] uppercase"
                    >
                      <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange)]" aria-hidden="true" />
                      Supervisor PIN
                    </label>
                    <input
                      id="supervisor-pin-input"
                      type="password"
                      inputMode="numeric"
                      autoComplete="off"
                      value={supervisorPin}
                      onChange={(e) => {
                        setSupervisorPin(e.target.value);
                        if (e.target.value.trim().length > 0) {
                          setSupervisorBadge("");
                        }
                      }}
                      placeholder="4-12 digit PIN..."
                      className="station-well min-h-[64px] w-full px-4 font-mono text-base text-[var(--text-primary)] placeholder-[var(--text-muted)]"
                    />
                  </div>
                </div>

                <div className="grid grid-cols-6 gap-2">
                  {KEYPAD_DIGITS.map((digit) => (
                    <button
                      key={digit}
                      type="button"
                      onClick={() => {
                        setSupervisorBadge("");
                        setSupervisorPin((prev) => (prev.length < 12 ? `${prev}${digit}` : prev));
                      }}
                      className="station-btn-touch border border-[var(--border-strong)] bg-[var(--surface-0)] font-mono text-lg font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
                    >
                      {digit}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={() => {
                      setSupervisorBadge("");
                      setSupervisorPin((prev) => (prev.length < 12 ? `${prev}0` : prev));
                    }}
                    className="station-btn-touch border border-[var(--border-strong)] bg-[var(--surface-0)] font-mono text-lg font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
                  >
                    0
                  </button>
                  <button
                    type="button"
                    aria-label="Clear supervisor PIN"
                    onClick={() => setSupervisorPin("")}
                    className="station-btn-touch border border-[var(--border-strong)] bg-[var(--surface-0)] text-xs font-bold text-[var(--text-muted)] uppercase hover:border-[#EF4444]"
                  >
                    Clr
                  </button>
                  <button
                    type="button"
                    aria-label="Backspace supervisor PIN"
                    onClick={() => setSupervisorPin((prev) => prev.slice(0, -1))}
                    className="station-btn-touch flex items-center justify-center border border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)]"
                  >
                    <Delete className="h-5 w-5" aria-hidden="true" />
                  </button>
                </div>
              </div>
            )}

            <button
              type="button"
              disabled={!canSubmit}
              onClick={() => {
                void handleConfirm();
              }}
              className="station-btn-primary flex min-h-[72px] w-full items-center justify-center gap-3 text-xl uppercase disabled:opacity-40"
            >
              <RotateCcw className="h-6 w-6" aria-hidden="true" />
              <span>{submitting ? "Reprinting..." : "Confirm Reprint"}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
