import { useState } from "react";
import {
  ArrowRight,
  Camera,
  CheckCircle2,
  Play,
  Printer,
  RefreshCw,
  TriangleAlert,
  Zap,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  FailoverFeedItem,
  PausedRfidJobSummary,
  PoolOverview,
  PrinterRfidCalibration,
  PrinterSnapshot,
  PrinterVoidLogEntry,
} from "../types.js";
import { DEFAULT_RFID_CALIBRATION, PrinterRfidPanel } from "./PrinterRfidPanel.js";
import { WearBar } from "./WearBar.js";

export type { FailoverFeedItem };

export interface PoolMapProps {
  pools: PoolOverview[];
  failoverFeed: FailoverFeedItem[];
  onTriggerFailover: (
    poolId: string,
    fromPrinterId: string,
    reason?: string,
  ) => Promise<void>;
  onRecoverPrinter: (poolId: string, printerId: string) => Promise<void>;
  onSaveRfidCalibration?: (
    poolId: string,
    printerId: string,
    calibration: PrinterRfidCalibration,
  ) => Promise<void>;
  onLoadPrinterVoids?: (poolId: string, printerId: string) => Promise<PrinterVoidLogEntry[]>;
  pausedRfidJobs?: PausedRfidJobSummary[];
  onResumeRfidJob?: (jobId: string) => Promise<void>;
}

function roleLabel(role: PrinterSnapshot["role"], isStandbyActive: boolean): string {
  if (role === "STANDBY_FAILOVER") {
    return isStandbyActive ? "STANDBY ACTIVE" : "STANDBY";
  }
  if (role === "LOAD_BALANCED") {
    return "LOAD BALANCED";
  }
  return "PRIMARY";
}

function visionGradeVariant(grade: NonNullable<PrinterSnapshot["vision_grade"]>) {
  if (grade === "A" || grade === "B") return "optical" as const;
  if (grade === "C") return "amber" as const;
  return "safety" as const;
}

/** Dock / Line Printer Pool Map with live failover topology, Vision grade badges, and thermal head health. */
export function PoolMap({
  pools,
  failoverFeed,
  onTriggerFailover,
  onRecoverPrinter,
  onSaveRfidCalibration,
  onLoadPrinterVoids,
  pausedRfidJobs = [],
  onResumeRfidJob,
}: PoolMapProps) {
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const handleResumeRfid = async (jobId: string) => {
    if (!onResumeRfidJob) return;
    setBusyKey(`resume:${jobId}`);
    setActionError(null);
    try {
      await onResumeRfidJob(jobId);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Failed to resume paused RFID job");
    } finally {
      setBusyKey(null);
    }
  };

  const handleFailover = async (poolId: string, printerId: string) => {
    setBusyKey(`fo:${poolId}:${printerId}`);
    setActionError(null);
    try {
      await onTriggerFailover(poolId, printerId, "Manual operator failover");
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Failover failed");
    } finally {
      setBusyKey(null);
    }
  };

  const handleRecover = async (poolId: string, printerId: string) => {
    setBusyKey(`rec:${poolId}:${printerId}`);
    setActionError(null);
    try {
      await onRecoverPrinter(poolId, printerId);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Recovery failed");
    } finally {
      setBusyKey(null);
    }
  };

  if (pools.length === 0) {
    return (
      <SurfaceCard elevation={1} className="p-8 text-center">
        <Printer className="mx-auto h-8 w-8 text-[var(--text-muted)]" />
        <h2 className="mt-2 text-sm font-semibold text-[var(--text-primary)]">
          No Printer Pools Configured
        </h2>
        <p className="mt-1 text-xs text-[var(--text-muted)]">
          Register a Dock or Line pool via <code>POST /api/v1/pools</code> to supervise
          twin-printer failover and printhead wear in real time.
        </p>
      </SurfaceCard>
    );
  }

  return (
    <div className="space-y-4">
      {actionError && (
        <div
          role="alert"
          data-testid="pool-map-action-error"
          className="rounded-[var(--radius-inner)] border border-[#EF4444]/40 bg-[#EF4444]/10 px-4 py-2.5 text-xs text-[var(--color-safety-red-text)]"
        >
          {actionError}
        </div>
      )}

      {pausedRfidJobs.length > 0 && (
        <SurfaceCard
          elevation={1}
          data-testid="edge-paused-rfid-jobs"
          className="border-[#EF4444]/50 bg-[#EF4444]/5 p-4"
        >
          <div className="mb-3 flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <TriangleAlert className="h-4 w-4 text-[var(--color-safety-red-text)]" aria-hidden="true" />
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                Paused RFID Print Jobs
              </h2>
              <Badge variant="safety">{pausedRfidJobs.length} PAUSED</Badge>
            </div>
            <p className="text-xs text-[var(--text-muted)]">
              Recover media or bring an RFID-capable printer online, then resume.
            </p>
          </div>
          <div className="space-y-2.5">
            {pausedRfidJobs.map((job) => {
              const isResuming = busyKey === `resume:${job.job_id}`;
              return (
                <div
                  key={job.job_id}
                  data-testid={`paused-rfid-job-${job.job_id}`}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-inner)] border border-[#EF4444]/30 bg-[var(--surface-1)] px-3.5 py-2.5"
                >
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="font-mono font-semibold text-[var(--text-primary)]">
                        {job.job_id}
                      </span>
                      <Badge variant="neutral">Pool {job.pool_id}</Badge>
                      <span className="text-[var(--text-secondary)]">
                        {job.confirmed_count}/{job.total_labels} verified · {job.remaining_labels}{" "}
                        remaining
                      </span>
                      {job.next_sscc ? (
                        <span className="font-mono text-[var(--text-secondary)]">
                          Next SSCC {job.next_sscc}
                        </span>
                      ) : null}
                      <span className="text-[var(--text-muted)]">
                        {job.void_count} void{job.void_count === 1 ? "" : "s"}
                      </span>
                    </div>
                    <p className="text-xs text-[var(--text-muted)]">{job.pause_reason}</p>
                  </div>
                  {onResumeRfidJob && (
                    <Button
                      type="button"
                      size="sm"
                      variant="primary"
                      data-testid={`edge-rfid-resume-btn-${job.job_id}`}
                      disabled={busyKey !== null}
                      onClick={() => void handleResumeRfid(job.job_id)}
                    >
                      <Play className="h-3.5 w-3.5" aria-hidden="true" />
                      {isResuming ? "Resuming..." : "Resume Job"}
                    </Button>
                  )}
                </div>
              );
            })}
          </div>
        </SurfaceCard>
      )}

      <div className="grid gap-4 lg:grid-cols-2">
        {pools.map((overview) => {
          const endpointMap = new Map(overview.endpoints.map((ep) => [ep.id, ep]));
          const printers: PrinterSnapshot[] =
            overview.live_printers.length > 0
              ? overview.live_printers
              : overview.endpoints.map((ep) => ({
                  id: ep.id,
                  name: ep.name,
                  role: ep.role,
                  health:
                    ep.status === "FAULT"
                      ? { state: "faulted", reason: "Persisted fault" }
                      : { state: "online" },
                  printed_labels: 0,
                  head_odometer_mm: Math.floor(ep.head_odometer_um / 1_000),
                  total_um: ep.head_odometer_um,
                  head_limit_mm: Math.max(1, Math.floor(ep.head_max_um / 1_000)),
                  wear_level: "NORMAL",
                }));

          const faultedPrimary = printers.find(
            (p) => p.role === "PRIMARY" && p.health.state === "faulted",
          );
          const activeStandby =
            faultedPrimary !== undefined
              ? printers.find(
                  (p) =>
                    p.role === "STANDBY_FAILOVER" && p.health.state === "online",
                )
              : undefined;

          return (
            <SurfaceCard
              key={overview.pool.id}
              elevation={1}
              data-testid={`pool-card-${overview.pool.id}`}
              className="space-y-4"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] pb-3">
                <div>
                  <div className="flex items-center gap-2">
                    <h2 className="text-base font-semibold text-[var(--text-primary)]">
                      {overview.pool.name}
                    </h2>
                    <Badge variant="neutral">{overview.pool.failover_policy}</Badge>
                  </div>
                  <div className="mt-0.5 font-mono text-xs text-[var(--text-muted)]">
                    {overview.pool.id} · site={overview.pool.site_id} · window=
                    {overview.pool.max_in_flight}
                  </div>
                </div>

                {faultedPrimary && activeStandby ? (
                  <Badge variant="amber" data-testid="pool-failover-status">
                    <Zap className="h-3 w-3" />
                    Failover Active
                  </Badge>
                ) : faultedPrimary ? (
                  <Badge variant="safety">
                    <TriangleAlert className="h-3 w-3" aria-hidden="true" />
                    Pool Degraded
                  </Badge>
                ) : (
                  <Badge variant="optical">
                    <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                    Nominal
                  </Badge>
                )}
              </div>

              {faultedPrimary && activeStandby && (
                <div
                  data-testid="failover-transition-banner"
                  className="flex flex-wrap items-center gap-2 rounded-[var(--radius-inner)] border border-[#F59E0B]/50 bg-[#F59E0B]/12 px-3 py-2 text-xs text-[var(--color-amber-text)]"
                >
                  <TriangleAlert className="h-4 w-4 shrink-0 text-[var(--color-amber-text)]" />
                  <span className="font-semibold">{faultedPrimary.name}</span>
                  <span className="font-mono">
                    ({faultedPrimary.health.state === "faulted" ? faultedPrimary.health.reason : "Faulted"})
                  </span>
                  <ArrowRight className="h-3.5 w-3.5 shrink-0" />
                  <span className="font-semibold">
                    redirected to {activeStandby.name} (Standby Active)
                  </span>
                </div>
              )}

              <div className="space-y-3">
                {printers.map((printer) => {
                  const endpoint = endpointMap.get(printer.id);
                  const isFaulted = printer.health.state === "faulted";
                  const isStandbyActive =
                    activeStandby !== undefined && activeStandby.id === printer.id;
                  const canFailover =
                    !isFaulted &&
                    printers.some(
                      (peer) =>
                        peer.id !== printer.id && peer.health.state === "online",
                    );

                  return (
                    <SurfaceCard
                      key={printer.id}
                      elevation={2}
                      data-testid={`printer-card-${printer.id}`}
                      className="space-y-3 p-3.5"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <div className="space-y-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-semibold text-[var(--text-primary)]">
                              {printer.name}
                            </span>
                            <Badge
                              variant={
                                isFaulted
                                  ? "safety"
                                  : isStandbyActive
                                    ? "amber"
                                    : "optical"
                              }
                              data-testid={`printer-status-${printer.id}`}
                            >
                              {isFaulted ? (
                                <TriangleAlert className="h-3 w-3" aria-hidden="true" />
                              ) : isStandbyActive ? (
                                <Zap className="h-3 w-3" aria-hidden="true" />
                              ) : (
                                <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                              )}
                              {isFaulted
                                ? `FAULT: ${printer.health.state === "faulted" ? printer.health.reason : ""}`
                                : roleLabel(printer.role, isStandbyActive)}
                            </Badge>
                            {printer.vision_grade && (
                              <Badge
                                variant={visionGradeVariant(printer.vision_grade)}
                                data-testid={`vision-grade-${printer.id}`}
                              >
                                <Camera className="h-3 w-3" />
                                Vision Grade {printer.vision_grade}
                              </Badge>
                            )}
                          </div>

                          <div className="flex flex-wrap items-center gap-3 font-mono tabular-mono text-xs text-[var(--text-muted)]">
                            <span>{printer.id}</span>
                            {endpoint && (
                              <>
                                <span>
                                  {endpoint.host}:{endpoint.port}
                                </span>
                                <span>
                                  {endpoint.protocol} · {endpoint.dpi} DPI
                                </span>
                              </>
                            )}
                            <span>{printer.printed_labels} labels</span>
                          </div>
                        </div>

                        <div className="flex items-center gap-1.5">
                          {canFailover && (
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              data-testid={`trigger-failover-${printer.id}`}
                              disabled={busyKey === `fo:${overview.pool.id}:${printer.id}`}
                              onClick={() =>
                                void handleFailover(overview.pool.id, printer.id)
                              }
                            >
                              <Zap className="h-3.5 w-3.5" />
                              Failover
                            </Button>
                          )}
                          {isFaulted && (
                            <Button
                              type="button"
                              size="sm"
                              variant="secondary"
                              data-testid={`recover-printer-${printer.id}`}
                              disabled={busyKey === `rec:${overview.pool.id}:${printer.id}`}
                              onClick={() =>
                                void handleRecover(overview.pool.id, printer.id)
                              }
                            >
                              <RefreshCw className="h-3.5 w-3.5" />
                              Recover
                            </Button>
                          )}
                        </div>
                      </div>

                      <WearBar
                        headOdometerMm={printer.head_odometer_mm}
                        headLimitMm={printer.head_limit_mm}
                        printerName={printer.name}
                      />

                      {endpoint && onSaveRfidCalibration && onLoadPrinterVoids && (
                        <PrinterRfidPanel
                          poolId={overview.pool.id}
                          printerId={printer.id}
                          calibration={endpoint.rfid ?? DEFAULT_RFID_CALIBRATION}
                          onSaveCalibration={onSaveRfidCalibration}
                          onLoadVoids={onLoadPrinterVoids}
                        />
                      )}
                    </SurfaceCard>
                  );
                })}
              </div>
            </SurfaceCard>
          );
        })}
      </div>

      {failoverFeed.length > 0 && (
        <SurfaceCard elevation={1} className="space-y-2">
          <h3 className="text-xs font-semibold uppercase tracking-wider text-[var(--text-muted)]">
            Live Failover &amp; Fault Transitions
          </h3>
          <ul className="space-y-1.5 font-mono text-xs">
            {failoverFeed.map((item) => (
              <li
                key={item.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] bg-[var(--surface-2)] px-3 py-1.5"
              >
                <span>
                  <strong>{item.pool_id}</strong>: {item.record.from_printer_id} →{" "}
                  {item.record.to_printer_id} ({item.record.reason})
                </span>
                <span className="text-[var(--text-muted)]">
                  {item.record.failover_latency_ms} ms · {item.timestamp}
                </span>
              </li>
            ))}
          </ul>
        </SurfaceCard>
      )}
    </div>
  );
}
