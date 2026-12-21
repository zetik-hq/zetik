import {
  AlertOctagon,
  AlertTriangle,
  ArrowDownToLine,
  CheckCircle2,
  RotateCcw,
  Scale,
  Unplug,
} from "lucide-react";
import type {
  AutoPrintPhase,
  AutoPrintTriggeredEvent,
  ScaleWeightSnapshot,
  StationPrintResponse,
  StationStateSnapshot,
} from "../api.js";

export interface WeighingZoneProps {
  stationState: StationStateSnapshot;
  liveWeight: ScaleWeightSnapshot | null;
  lastPrint: StationPrintResponse | null;
  lastAutoPrint: AutoPrintTriggeredEvent | null;
  busy: boolean;
  onToggleAutoPrint?: (enabled: boolean) => void;
  onTare?: () => void;
  onZero?: () => void;
}

/**
 * Formats integer milligrams as kilograms with 3 decimal places using pure integer math.
 */
export function formatMgAsKgDisplay(mg: number): string {
  const negative = mg < 0;
  const absMg = Math.abs(Math.trunc(mg));
  const roundedGrams = Math.trunc((absMg + 500) / 1_000);
  const wholeKg = Math.trunc(roundedGrams / 1_000);
  const remGrams = roundedGrams % 1_000;
  return `${negative ? "-" : ""}${wholeKg}.${String(remGrams).padStart(3, "0")} kg`;
}

/**
 * Formats integer milligrams as grams using pure integer math.
 */
export function formatMgAsGramsDisplay(mg: number): string {
  const negative = mg < 0;
  const absMg = Math.abs(Math.trunc(mg));
  const wholeGrams = Math.trunc(absMg / 1_000);
  const remMg = absMg % 1_000;
  if (remMg === 0) {
    return `${negative ? "-" : ""}${wholeGrams} g`;
  }
  return `${negative ? "-" : ""}${wholeGrams}.${String(remMg).padStart(3, "0")} g`;
}

interface StatusBannerSpec {
  tone: "green" | "amber" | "red" | "slate";
  label: string;
  detail: string | null;
}

function resolveStatusBanner(
  stationState: StationStateSnapshot,
  weight: ScaleWeightSnapshot | null,
): StatusBannerSpec {
  const phase: AutoPrintPhase = stationState.weighing_phase ?? "IDLE";
  const status = weight?.status ?? null;

  if (status === "DISCONNECTED") {
    return {
      tone: "red",
      label: "BALANCE DÉCONNECTÉE",
      detail: stationState.weighing_alert ?? "Check serial or Ethernet scale connection",
    };
  }
  if (status === "OVERLOAD") {
    return {
      tone: "red",
      label: "SURCHARGE BALANCE (OVERLOAD)",
      detail: stationState.weighing_alert ?? "Remove excess load from platter",
    };
  }
  if (status === "UNDERLOAD") {
    return {
      tone: "red",
      label: "SOUS-CHARGE BALANCE (UNDERLOAD)",
      detail: stationState.weighing_alert ?? "Check platter seating or zero offset",
    };
  }
  if (phase === "SCALE_FAULT") {
    return {
      tone: "red",
      label: "DÉFAUT BALANCE",
      detail: stationState.weighing_alert ?? "Scale reported a metrological fault",
    };
  }
  if (phase === "OUT_OF_TOLERANCE") {
    return {
      tone: "red",
      label: "HORS TOLÉRANCE — Impression bloquée",
      detail: stationState.weighing_alert ?? "Weight outside active product target window",
    };
  }
  if (phase === "WAIT_ZERO_RETURN") {
    return {
      tone: "amber",
      label: "IMPRIMÉ — Retirez le plateau pour réarmer",
      detail: "Anti-duplicate zero-return hysteresis active",
    };
  }
  if (phase === "STABLE_PENDING" || phase === "PRINTED" || (weight?.stable && status === "OK")) {
    return {
      tone: "green",
      label: stationState.auto_print_enabled
        ? "POIDS STABLE — Impression Auto"
        : "POIDS STABLE — Mode Manuel",
      detail:
        phase === "STABLE_PENDING"
          ? "Stability debounce in progress..."
          : null,
    };
  }
  if (phase === "WEIGHING" || status === "MOTION") {
    return {
      tone: "amber",
      label: "PESÉE EN COURS — Stabilisation...",
      detail: null,
    };
  }
  return {
    tone: "slate",
    label: stationState.auto_print_enabled
      ? "PRÊT — Posez un plateau (Auto-Print)"
      : "PRÊT — Mode Manuel",
    detail: null,
  };
}

export function WeighingZone({
  stationState,
  liveWeight,
  lastPrint,
  lastAutoPrint,
  busy,
  onToggleAutoPrint,
  onTare,
  onZero,
}: WeighingZoneProps) {
  const activeWorkOrder = stationState.active_work_order;
  const weight = liveWeight ?? stationState.last_weight ?? null;
  const hasScale = Boolean(stationState.scale_id);
  const allowTareZero = Boolean(stationState.allow_remote_tare_zero) && hasScale;
  const banner = resolveStatusBanner(stationState, weight);

  const bannerClasses =
    banner.tone === "green"
      ? "border-[#10B981] bg-[#10B981]/15 text-[#10B981]"
      : banner.tone === "red"
        ? "border-[#EF4444] bg-[#EF4444]/15 text-[#FCA5A5]"
        : banner.tone === "amber"
          ? "border-[#F59E0B] bg-[#F59E0B]/15 text-[#FDE68A]"
          : "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-secondary)]";

  return (
    <section
      aria-label="Live Weighing Zone"
      className="station-card flex flex-col justify-between gap-4 p-5 lg:col-span-4"
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-bold tracking-wider text-[var(--text-muted)] uppercase">
            Live Weighing
          </span>
          <div className="flex items-center gap-2">
            <span className="inline-flex items-center gap-1.5 rounded-[6px] border border-[#10B981]/40 bg-[#10B981]/10 px-2.5 py-1 font-mono text-xs font-semibold text-[#10B981]">
              <Scale className="h-3.5 w-3.5" aria-hidden="true" />
              {stationState.scale_id ? `SCALE ${stationState.scale_id}` : "MANUAL MODE"}
            </span>
            {hasScale && onToggleAutoPrint && (
              <button
                type="button"
                aria-pressed={stationState.auto_print_enabled}
                disabled={busy}
                onClick={() => onToggleAutoPrint(!stationState.auto_print_enabled)}
                className={`min-h-[64px] rounded-[6px] border px-4 text-xs font-bold uppercase transition-colors ${
                  stationState.auto_print_enabled
                    ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)] text-[var(--text-primary)]"
                    : "border-[var(--border-strong)] bg-[var(--surface-0)] text-[var(--text-muted)]"
                }`}
              >
                {stationState.auto_print_enabled ? "Auto: ON" : "Auto: OFF"}
              </button>
            )}
          </div>
        </div>

        {/* Optical Green #10B981 strictly reserved for machine/scale status */}
        {hasScale && (
          <div
            data-testid="weighing-status-banner"
            data-tone={banner.tone}
            role={banner.tone === "red" ? "alert" : "status"}
            className={`flex flex-col gap-1 rounded-[8px] border px-4 py-3 ${bannerClasses}`}
          >
            <div className="flex items-center gap-2 text-sm font-extrabold tracking-wide">
              {banner.tone === "green" && (
                <CheckCircle2 className="h-5 w-5 shrink-0 text-[#10B981]" aria-hidden="true" />
              )}
              {banner.tone === "red" && weight?.status === "DISCONNECTED" && (
                <Unplug className="h-5 w-5 shrink-0 text-[#EF4444]" aria-hidden="true" />
              )}
              {banner.tone === "red" && weight?.status !== "DISCONNECTED" && (
                <AlertOctagon className="h-5 w-5 shrink-0 text-[#EF4444]" aria-hidden="true" />
              )}
              {banner.tone === "amber" && (
                <AlertTriangle className="h-5 w-5 shrink-0 text-[#F59E0B]" aria-hidden="true" />
              )}
              <span>{banner.label}</span>
            </div>
            {banner.detail && (
              <div className="font-mono text-xs opacity-90">{banner.detail}</div>
            )}
          </div>
        )}

        {/* Giant 1.5 m readable JetBrains Mono tabular-nums net weight readout */}
        <div className="station-well flex flex-col items-center justify-center gap-3 px-4 py-7 text-center">
          <div className="text-xs font-semibold tracking-widest text-[var(--text-muted)] uppercase">
            {hasScale ? "Poids Net (Net Weight)" : "Net Weight Target"}
          </div>

          {hasScale ? (
            <>
              <div
                data-testid="live-net-weight"
                className="font-mono text-5xl font-black tracking-tight text-[var(--text-primary)] tabular-nums xl:text-6xl"
              >
                {weight && weight.status !== "DISCONNECTED"
                  ? formatMgAsKgDisplay(weight.net_mg)
                  : "—.——— kg"}
              </div>
              <div className="flex w-full items-center justify-center gap-6 border-t border-[var(--border-subtle)] pt-3 font-mono text-sm text-[var(--text-secondary)] tabular-nums">
                <span data-testid="tare-reminder">
                  Tare:{" "}
                  <strong className="text-[var(--text-primary)]">
                    {weight ? formatMgAsGramsDisplay(weight.tare_mg) : "0 g"}
                  </strong>
                </span>
                <span data-testid="gross-reminder">
                  Brut:{" "}
                  <strong className="text-[var(--text-primary)]">
                    {weight ? formatMgAsGramsDisplay(weight.gross_mg) : "0 g"}
                  </strong>
                </span>
              </div>
              {activeWorkOrder?.product.min_target_mg != null &&
                activeWorkOrder.product.max_target_mg != null && (
                  <div className="font-mono text-xs text-[var(--text-muted)] tabular-nums">
                    Tolerance: {formatMgAsGramsDisplay(activeWorkOrder.product.min_target_mg)} –{" "}
                    {formatMgAsGramsDisplay(activeWorkOrder.product.max_target_mg)}
                  </div>
                )}
            </>
          ) : (
            <div className="font-mono text-4xl font-black tracking-tight text-[var(--text-primary)] tabular-nums">
              {activeWorkOrder?.product.min_target_mg != null &&
              activeWorkOrder.product.max_target_mg != null
                ? `${formatMgAsGramsDisplay(activeWorkOrder.product.min_target_mg)} – ${formatMgAsGramsDisplay(activeWorkOrder.product.max_target_mg)}`
                : "MANUAL"}
            </div>
          )}

          <div className="text-xs text-[var(--text-muted)]">
            Pool <span className="font-mono text-[var(--text-secondary)]">{stationState.pool_id}</span>
          </div>
        </div>

        {/* Opt-in Tare (T) / Zero (Z) buttons — hidden unless explicitly enabled on station profile */}
        {allowTareZero && (
          <div className="grid grid-cols-2 gap-3">
            <button
              type="button"
              disabled={busy}
              onClick={onTare}
              className="station-btn-touch flex items-center justify-center gap-2 border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-base font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
            >
              <ArrowDownToLine className="h-5 w-5" aria-hidden="true" />
              <span>Tare (T)</span>
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={onZero}
              className="station-btn-touch flex items-center justify-center gap-2 border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-base font-bold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
            >
              <RotateCcw className="h-5 w-5" aria-hidden="true" />
              <span>Zero (Z)</span>
            </button>
          </div>
        )}
      </div>

      {/* Last sealed print job confirmation */}
      <div className="station-well space-y-2 p-4">
        <div className="text-[11px] font-semibold tracking-wider text-[var(--text-muted)] uppercase">
          Last Sealed Print Job
        </div>
        {lastAutoPrint ? (
          <div className="space-y-1">
            <div className="flex items-center gap-2.5 text-sm font-semibold text-[#10B981]">
              <CheckCircle2 className="h-5 w-5 shrink-0" aria-hidden="true" />
              <span className="font-mono">
                {lastAutoPrint.job_id} · ({lastAutoPrint.gs1_310n_ai}){lastAutoPrint.gs1_310n_value}
              </span>
            </div>
            <div className="font-mono text-xs text-[var(--text-muted)] tabular-nums">
              Auto-Print #{lastAutoPrint.cycle_id} · Net {formatMgAsKgDisplay(lastAutoPrint.weight_net_mg)}
            </div>
          </div>
        ) : lastPrint ? (
          <div className="flex items-center gap-2.5 text-sm font-semibold text-[#10B981]">
            <CheckCircle2 className="h-5 w-5 shrink-0" aria-hidden="true" />
            <span className="font-mono">
              {lastPrint.job_id} ({lastPrint.total_labels}x)
            </span>
          </div>
        ) : (
          <div className="font-mono text-sm text-[var(--text-muted)]">
            {stationState.last_job_id ?? "Ready for dispatch"}
          </div>
        )}
      </div>
    </section>
  );
}
