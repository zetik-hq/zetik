import { AlertTriangle, CheckCircle2, OctagonX } from "lucide-react";
import { Badge } from "@zetik/ui";
import { computeWearSummary, formatOdometerMm } from "../wear.js";

export interface WearBarProps {
  headOdometerMm: number;
  headLimitMm: number;
  printerName: string;
}

/** Predictive thermal printhead wear bar with Optical Green (<80%), Amber (80%), and Safety Red (95%) thresholds. */
export function WearBar({
  headOdometerMm,
  headLimitMm,
  printerName,
}: WearBarProps) {
  const summary = computeWearSummary(headOdometerMm, headLimitMm);
  const badgeVariant =
    summary.level === "RED"
      ? "safety"
      : summary.level === "AMBER"
        ? "amber"
        : "optical";
  const Icon =
    summary.level === "RED"
      ? OctagonX
      : summary.level === "AMBER"
        ? AlertTriangle
        : CheckCircle2;

  return (
    <div className="space-y-1.5" data-testid="wear-bar" data-wear-level={summary.level}>
      <div className="flex items-center justify-between gap-2 text-xs">
        <span className="text-[var(--text-muted)]">Thermal Printhead Wear</span>
        <div className="flex items-center gap-2">
          <span className="font-mono tabular-mono text-[var(--text-secondary)]">
            {formatOdometerMm(headOdometerMm)} / {formatOdometerMm(headLimitMm)}
          </span>
          <Badge variant={badgeVariant} data-testid="wear-badge">
            <Icon className="h-3 w-3" aria-hidden="true" />
            {summary.percent.toFixed(1)}% · {summary.label}
          </Badge>
        </div>
      </div>

      <div
        role="progressbar"
        aria-label={`${printerName} printhead wear`}
        aria-valuenow={Math.round(summary.clampedPercent)}
        aria-valuemin={0}
        aria-valuemax={100}
        className="h-2.5 w-full overflow-hidden rounded-[var(--radius-control)] bg-[var(--surface-0)] border border-[var(--border-subtle)]"
      >
        <div
          className="zetik-transition h-full"
          data-testid="wear-bar-fill"
          style={{
            width: `${summary.clampedPercent}%`,
            backgroundColor: summary.colorHex,
          }}
        />
      </div>
    </div>
  );
}
