import { CheckCircle2, ScanBarcode, ShieldAlert } from "lucide-react";
import type { MatchVerifyStatus } from "../api.js";

export interface MatchVerifyStatusCardProps {
  status: MatchVerifyStatus | undefined;
  lastScannedPayload: string | null;
}

export function MatchVerifyStatusCard({
  status,
  lastScannedPayload,
}: MatchVerifyStatusCardProps) {
  if (!status || (!status.pre_print_enabled && !status.post_print_enabled)) {
    return null;
  }

  const awaitingPostPrint = status.post_print_enabled && status.post_print_pending;
  const awaitingPrePrint = status.pre_print_enabled && !status.pre_print_verified;

  if (status.locked) {
    return (
      <div className="rounded-[8px] border border-[#EF4444] bg-[#EF4444]/15 p-3.5 text-sm font-bold text-[#FEE2E2]">
        <div className="flex items-center gap-2">
          <ShieldAlert className="h-5 w-5 shrink-0 text-[#f87171]" aria-hidden="true" />
          <span>Match &amp; Verify Locked — Supervisor Required</span>
        </div>
      </div>
    );
  }

  if (awaitingPostPrint) {
    return (
      <div
        data-testid="match-verify-status"
        className="rounded-[8px] border border-[#F59E0B]/60 bg-[#F59E0B]/10 p-3.5 text-sm text-[#FEF3C7]"
      >
        <div className="flex items-center gap-2 font-bold text-[#F59E0B]">
          <ScanBarcode className="h-5 w-5 shrink-0" aria-hidden="true" />
          <span>Post-Print Scan Required</span>
        </div>
        <p className="mt-1 text-xs text-[var(--text-secondary)]">
          Scan freshly printed carton label{" "}
          {status.post_print_job_id ? (
            <span className="font-mono text-[var(--text-primary)]">({status.post_print_job_id})</span>
          ) : null}{" "}
          before next print.
        </p>
      </div>
    );
  }

  if (awaitingPrePrint) {
    return (
      <div
        data-testid="match-verify-status"
        className="rounded-[8px] border border-[#F59E0B]/60 bg-[#F59E0B]/10 p-3.5 text-sm text-[#FEF3C7]"
      >
        <div className="flex items-center gap-2 font-bold text-[#F59E0B]">
          <ScanBarcode className="h-5 w-5 shrink-0" aria-hidden="true" />
          <span>Pre-Print Scan Required</span>
        </div>
        <p className="mt-1 text-xs text-[var(--text-secondary)]">
          Scan raw-material tote barcode (USB HID active — no tap needed) to arm printing.
        </p>
      </div>
    );
  }

  return (
    <div
      data-testid="match-verify-status"
      className="rounded-[8px] border border-[#10B981]/50 bg-[#10B981]/10 p-3.5 text-sm text-[#D1FAE5]"
    >
      <div className="flex items-center gap-2 font-bold text-[#10B981]">
        <CheckCircle2 className="h-5 w-5 shrink-0" aria-hidden="true" />
        <span>Match &amp; Verify Armed</span>
      </div>
      {lastScannedPayload && (
        <div className="mt-1 truncate font-mono text-xs text-[var(--text-secondary)]">
          Last scan: {lastScannedPayload}
        </div>
      )}
    </div>
  );
}
