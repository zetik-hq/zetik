import { AlertTriangle, Play } from "lucide-react";
import type { PausedRfidJobSummary, RfidFailoverAlert } from "../api.js";

export interface RfidFailoverBannerProps {
  alert: RfidFailoverAlert | null;
  pausedJob?: PausedRfidJobSummary | null;
  resumeBusy?: boolean;
  resumeError?: string | null;
  onResume?: (jobId: string) => void;
}

/** Safety Red alert shown when an RFID job fails over or pauses, with Resume action. */
export function RfidFailoverBanner({
  alert,
  pausedJob = null,
  resumeBusy = false,
  resumeError = null,
  onResume,
}: RfidFailoverBannerProps) {
  if (!alert && !pausedJob) {
    return null;
  }
  const paused = pausedJob !== null || alert?.kind === "paused";
  const jobId = pausedJob?.job_id ?? alert?.event.job_id ?? "";
  const consecutiveVoids =
    pausedJob?.consecutive_voids ?? alert?.event.consecutive_voids ?? 0;
  const nextSscc = pausedJob?.next_sscc ?? alert?.event.sscc ?? null;
  const title = paused
    ? "RFID JOB PAUSED: no RFID-capable printer available"
    : "RFID FAILOVER: job moved to a backup printer";

  return (
    <div
      role="alert"
      data-testid={paused ? "rfid-paused-banner" : "rfid-failover-banner"}
      className="col-span-full flex flex-wrap items-center gap-4 rounded-[8px] border border-[#EF4444] bg-[#EF4444] px-5 py-3 text-[var(--color-thermal-orange-ink)]"
    >
      <AlertTriangle className="h-6 w-6 shrink-0" aria-hidden="true" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="text-base font-black tracking-wide uppercase">{title}</p>
        <p className="text-sm font-semibold">
          Job <span className="font-mono">{jobId}</span> · {consecutiveVoids} dead chips in a
          row
          {pausedJob ? (
            <>
              {" "}
              · {pausedJob.confirmed_count}/{pausedJob.total_labels} verified
            </>
          ) : null}
          {nextSscc ? (
            <>
              {" "}
              · next serial <span className="font-mono">{nextSscc}</span>
            </>
          ) : null}
        </p>
        {alert?.kind === "failover" && !pausedJob ? (
          <p className="text-sm">
            <span className="font-mono">{alert.event.record.from_printer_id}</span> faulted;
            resuming on <span className="font-mono">{alert.event.record.to_printer_id}</span>.
          </p>
        ) : (
          <p className="text-sm">
            No label is sent to a printer without an RFID encoder. Replace media or recover
            an RFID printer, then resume.
          </p>
        )}
        {resumeError ? (
          <p
            role="status"
            data-testid="rfid-resume-error"
            className="mt-1 rounded bg-[var(--color-thermal-orange-ink)]/80 px-2.5 py-1 text-xs font-bold text-[#FEF2F2]"
          >
            {resumeError}
          </p>
        ) : null}
      </div>
      {paused && onResume && jobId ? (
        <button
          type="button"
          data-testid="rfid-resume-btn"
          disabled={resumeBusy}
          onClick={() => onResume(jobId)}
          className="station-btn-touch inline-flex shrink-0 items-center gap-2 rounded-[8px] border-2 border-[#FFFFFF] bg-[#FFFFFF] px-5 text-sm font-black tracking-wide text-[#991B1B] uppercase shadow-sm transition hover:bg-[#FEF2F2] disabled:opacity-50"
        >
          <Play className="h-4 w-4 fill-current" aria-hidden="true" />
          {resumeBusy ? "Resuming..." : "Resume RFID Job"}
        </button>
      ) : null}
    </div>
  );
}
