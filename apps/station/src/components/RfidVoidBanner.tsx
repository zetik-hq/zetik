import { RadioTower } from "lucide-react";
import type { RfidVoidReason, RfidVoidState } from "../api.js";

export interface RfidVoidBannerProps {
  voids: RfidVoidState | null;
}

function describeReason(reason: RfidVoidReason | null): string | null {
  switch (reason) {
    case "no_read_back":
      return "Dead chip: no read-back from the tag.";
    case "epc_mismatch":
      return "EPC mismatch: the tag read back a different EPC.";
    case "operator_void":
      return "Voided by an operator after a lost read-back.";
    case null:
      return null;
  }
}

/** Safety Red alert shown while the current job has voided RFID labels. */
export function RfidVoidBanner({ voids }: RfidVoidBannerProps) {
  if (!voids || voids.void_count <= 0) {
    return null;
  }
  const reason = describeReason(voids.reason);
  const labelWord = voids.void_count === 1 ? "label" : "labels";

  return (
    <div
      role="alert"
      data-testid="rfid-void-banner"
      className="col-span-full flex flex-wrap items-center gap-4 rounded-[8px] border border-[#EF4444] bg-[#EF4444] px-5 py-3 text-[var(--color-thermal-orange-ink)]"
    >
      <RadioTower className="h-6 w-6 shrink-0" aria-hidden="true" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="text-base font-black tracking-wide uppercase">
          RFID VOID: remove the voided {labelWord} from the line
        </p>
        <p className="text-sm font-semibold">
          Job <span className="font-mono">{voids.job_id}</span>
          {voids.sscc ? (
            <>
              {" "}
              · serial re-issued on the next tag:{" "}
              <span className="font-mono">{voids.sscc}</span>
            </>
          ) : null}
        </p>
        {reason ? <p className="text-sm">{reason}</p> : null}
      </div>
      <span
        data-testid="rfid-void-counter"
        className="rounded-[8px] border-2 border-[var(--color-thermal-orange-ink)] px-4 py-2 font-mono text-2xl font-black"
      >
        VOID {voids.void_count}
      </span>
    </div>
  );
}
