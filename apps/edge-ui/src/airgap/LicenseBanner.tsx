import { useState } from "react";
import { ShieldAlert, X } from "lucide-react";

import type { LicenseView } from "../types.js";

const DAY_MS = 86_400_000;

/** Whole days left in the Grace Period, rounded up; `null` when unknown. */
export function graceDaysLeft(graceEndsAtMs: number | null, nowMs: number): number | null {
  if (graceEndsAtMs === null) return null;
  return Math.max(0, Math.ceil((graceEndsAtMs - nowMs) / DAY_MS));
}

export interface LicenseBannerProps {
  license: LicenseView | null;
  /** Clock override for deterministic tests; defaults to `Date.now()`. */
  nowMs?: number;
}

/**
 * Non-blocking Grace/Expired license banner. It never hides the cockpit:
 * EdgePrint keeps running in every license state, only enterprise features lock.
 */
export function LicenseBanner({ license, nowMs }: LicenseBannerProps) {
  const [dismissed, setDismissed] = useState<string | null>(null);
  if (!license || (license.status !== "grace" && license.status !== "expired")) {
    return null;
  }
  const key = `${license.status}:${license.license_id ?? ""}`;
  if (dismissed === key) return null;

  const grace = license.status === "grace";
  const days = grace ? graceDaysLeft(license.grace_ends_at_unix_ms, nowMs ?? Date.now()) : null;
  const tone = grace
    ? "border-[#f59e0b]/50 bg-[#f59e0b]/12 text-[#b45309] dark:text-[#fbbf24]"
    : "border-[#ef4444]/50 bg-[#ef4444]/12 text-[#b91c1c] dark:text-[#f87171]";

  return (
    <div
      role="status"
      data-testid={grace ? "license-grace-banner" : "license-expired-banner"}
      className={`border-b px-4 py-2 text-xs ${tone}`}
    >
      <div className="mx-auto flex max-w-7xl items-center gap-2">
        <ShieldAlert className="h-3.5 w-3.5 shrink-0" />
        <span className="flex-1">
          {grace ? (
            <>
              <strong>License Grace Period</strong>
              {days !== null && <> · {days} day(s) left</>}
              {license.grace_reason && <> · {license.grace_reason}</>}. Import a renewed
              .zlic from the Air-Gap tab. Printing continues.
            </>
          ) : (
            <>
              <strong>License expired</strong>. Enterprise features are locked until a
              renewed .zlic is imported. Printing continues.
            </>
          )}
        </span>
        <button
          type="button"
          aria-label="Dismiss license banner"
          className="rounded p-1 hover:bg-black/5"
          onClick={() => setDismissed(key)}
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
