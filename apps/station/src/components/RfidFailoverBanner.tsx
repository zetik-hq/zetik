import { AlertTriangle } from "lucide-react";
import type { RfidFailoverAlert } from "../api.js";

export interface RfidFailoverBannerProps {
  alert: RfidFailoverAlert | null;
}

/** Safety Red alert shown when an RFID job fails over or pauses. */
export function RfidFailoverBanner({ alert }: RfidFailoverBannerProps) {
  if (!alert) {
    return null;
  }
  const { event } = alert;
  const paused = alert.kind === "paused";
  const title = paused
    ? "RFID JOB PAUSED: no RFID-capable printer available"
    : "RFID FAILOVER: job moved to a backup printer";

  return (
    <div
      role="alert"
      data-testid={paused ? "rfid-paused-banner" : "rfid-failover-banner"}
      className="col-span-full flex flex-wrap items-center gap-4 rounded-[8px] border border-[#EF4444] bg-[#EF4444] px-5 py-3 text-[#FFFFFF]"
    >
      <AlertTriangle className="h-6 w-6 shrink-0" aria-hidden="true" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="text-base font-black tracking-wide uppercase">{title}</p>
        <p className="text-sm font-semibold">
          Job <span className="font-mono">{event.job_id}</span> ·{" "}
          {event.consecutive_voids} dead chips in a row
          {event.sscc ? (
            <>
              {" "}
              · next serial <span className="font-mono">{event.sscc}</span>
            </>
          ) : null}
        </p>
        {alert.kind === "failover" ? (
          <p className="text-sm">
            <span className="font-mono">{alert.event.record.from_printer_id}</span> faulted;
            resuming on <span className="font-mono">{alert.event.record.to_printer_id}</span>.
          </p>
        ) : (
          <p className="text-sm">
            Call the team lead. No label is sent to a printer without an RFID encoder.
          </p>
        )}
      </div>
    </div>
  );
}
