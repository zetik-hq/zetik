import { useEffect, useRef, useState } from "react";
import { CheckCircle2, Printer, Scale, ScanBarcode, ShieldAlert } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { isWasmCancelledError, type PreviewFrameResult } from "@zetik/wasm-client";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
import { PLAYGROUND_DICTIONARY } from "./i18n.js";
import {
  DEFAULT_SICS_TIMING,
  SICS_MAX_WEIGHT_GRAMS,
  STATION_MISMATCH_SAMPLE_BARCODE,
  buildStationParcelDocument,
  createInitialSicsScaleState,
  evaluateMatchAndVerify,
  formatSicsFrame,
  formatWeightKg,
  setScaleAutoPrint,
  setScaleWeight,
  tickSicsScale,
  triggerManualPrint,
  type MatchVerifyOutcome,
  type SicsScalePhase,
  type SicsScaleState,
  type SicsScaleTiming,
} from "./sics-scale.js";
import type { PlaygroundScenarioProps } from "./types.js";

const QUICK_WEIGHT_PRESETS_GRAMS = [0, 1450, 4850, 12300] as const;

export interface Scenario3StationProps extends PlaygroundScenarioProps {
  /** Optional injectable timing thresholds for fast deterministic tests. */
  timing?: SicsScaleTiming;
  /** Optional injectable monotonic clock (`() => ms`). Defaults to `Date.now`. */
  nowMs?: () => number;
}

function phaseBadgeVariant(
  phase: SicsScalePhase,
): "neutral" | "amber" | "optical" | "safety" {
  switch (phase) {
    case "IDLE":
      return "neutral";
    case "UNSTABLE":
      return "safety";
    case "STABILIZING":
      return "amber";
    case "STABLE":
    case "AUTO_PRINTED":
      return "optical";
  }
}

/**
 * Scenario 3 — Zetik Station + Virtual Mettler-Toledo SICS Scale.
 * Renders in dedicated dark-mode shop-floor ergonomics (`data-theme="dark"`),
 * drives the deterministic SICS virtual scale state machine, renders live
 * `zetik-wasm` thermal previews on stabilization, increments the session print
 * ledger, and provides simulated USB HID Match & Verify scanning.
 */
export function Scenario3Station({
  client,
  referenceDate,
  timing = DEFAULT_SICS_TIMING,
  nowMs = () => Date.now(),
}: Scenario3StationProps) {
  const { t } = useI18n(PLAYGROUND_DICTIONARY);

  const [scale, setScale] = useState<SicsScaleState>(() => createInitialSicsScaleState(true));
  const [previewFrame, setPreviewFrame] = useState<PreviewFrameResult | null>(null);
  const [renderingPreview, setRenderingPreview] = useState(false);
  const [scanInput, setScanInput] = useState("");
  const [verifyOutcome, setVerifyOutcome] = useState<MatchVerifyOutcome | null>(null);

  const nowRef = useRef(nowMs);
  nowRef.current = nowMs;

  // Drive stabilization ticks while weight is settling or awaiting auto-print.
  const needsTicking =
    scale.phase === "UNSTABLE" ||
    scale.phase === "STABILIZING" ||
    (scale.phase === "STABLE" && scale.autoPrintEnabled);

  useEffect(() => {
    if (!needsTicking) {
      return;
    }
    const timer = globalThis.setInterval(() => {
      setScale((prev) => tickSicsScale(prev, nowRef.current(), timing));
    }, 50);
    return () => {
      globalThis.clearInterval(timer);
    };
  }, [needsTicking, timing]);

  // Render a live 203 DPI thermal preview via zetik-wasm whenever a new parcel job prints.
  const activeJob = scale.lastPrintedJob;
  const activeJobNumber = activeJob?.jobNumber ?? 0;

  useEffect(() => {
    if (!activeJob) {
      return;
    }
    let cancelled = false;
    setRenderingPreview(true);

    const { document, data } = buildStationParcelDocument(activeJob);
    void client
      .renderPreview(JSON.stringify(document), JSON.stringify(data), {
        dpi: 203,
        reference_date: referenceDate,
      })
      .then((frame) => {
        if (!cancelled) {
          setPreviewFrame(frame);
          setRenderingPreview(false);
        }
      })
      .catch((error: unknown) => {
        if (cancelled || isWasmCancelledError(error)) {
          return;
        }
        setRenderingPreview(false);
      });

    return () => {
      cancelled = true;
    };
  }, [client, activeJob, activeJobNumber, referenceDate]);

  const handleWeightChange = (grams: number) => {
    setVerifyOutcome(null);
    setScale((prev) => setScaleWeight(prev, grams, nowRef.current()));
  };

  const handleToggleAutoPrint = () => {
    setScale((prev) => setScaleAutoPrint(prev, !prev.autoPrintEnabled));
  };

  const handleManualPrint = () => {
    setVerifyOutcome(null);
    setScale((prev) => triggerManualPrint(prev, nowRef.current()));
  };

  const runScanVerification = (rawScan: string) => {
    setScanInput(rawScan);
    const outcome = evaluateMatchAndVerify(activeJob?.expectedBarcode ?? null, rawScan);
    setVerifyOutcome(outcome);
  };

  const handleSimulateValidScan = () => {
    if (!activeJob) {
      setVerifyOutcome(evaluateMatchAndVerify(null, ""));
      return;
    }
    runScanVerification(`]C1${activeJob.expectedBarcode}`);
  };

  const handleSimulateMismatchScan = () => {
    runScanVerification(`]C1${STATION_MISMATCH_SAMPLE_BARCODE}`);
  };

  const phaseLabel = (() => {
    switch (scale.phase) {
      case "IDLE":
        return t("s3PhaseIdle");
      case "UNSTABLE":
        return t("s3PhaseUnstable");
      case "STABILIZING":
        return t("s3PhaseStabilizing");
      case "STABLE":
        return t("s3PhaseStable");
      case "AUTO_PRINTED":
        return t("s3PhaseAutoPrinted");
    }
  })();

  const sicsFrame = formatSicsFrame(scale.phase, scale.weightGrams);

  return (
    <section
      data-theme="dark"
      data-testid="scenario-3-panel"
      className="flex flex-col gap-5 rounded-[var(--radius-outer)] border border-[var(--border-strong)] bg-[var(--surface-0)] p-5 text-[var(--text-primary)] shadow-[var(--elevation-2-shadow)]"
    >
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border-subtle)] pb-4">
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="amber">{t("s3ShopFloorBadge")}</Badge>
            <Badge variant="optical" data-testid="station-print-counter">
              <Printer className="mr-1 h-3 w-3" aria-hidden="true" />
              {t("s3PrintCounterLabel")}: {t("s3PrintCounterValue", { count: scale.printCount })}
            </Badge>
          </div>
          <h2 className="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
            {t("s3Title")}
          </h2>
          <p className="max-w-3xl text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("s3Subtitle")}
          </p>
        </div>
      </div>

      {/* Main Shop-Floor Grid */}
      <div className="grid gap-5 lg:grid-cols-12">
        {/* Left: Virtual SICS Scale Console */}
        <div className="flex flex-col gap-4 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4 lg:col-span-6">
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex items-center gap-2 text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              <Scale className="h-4 w-4 text-[var(--color-thermal-orange-text)]" aria-hidden="true" />
              {t("s3ScalePanelTitle")}
            </span>
            <Badge
              variant={phaseBadgeVariant(scale.phase)}
              data-testid="station-phase-badge"
              data-phase={scale.phase}
            >
              {phaseLabel}
            </Badge>
          </div>

          {/* Industrial LCD Readout */}
          <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] p-4">
            <div className="flex items-baseline justify-between gap-3">
              <span
                data-testid="station-weight-readout"
                className="font-mono text-3xl font-bold tracking-tight text-[var(--text-primary)] sm:text-4xl"
              >
                {formatWeightKg(scale.weightGrams)} kg
              </span>
              <span className="font-mono text-xs uppercase text-[var(--text-muted)]">
                {scale.phase}
              </span>
            </div>
            <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2 text-[11px] text-[var(--text-muted)]">
              <span>{t("s3SicsFrameLabel")}</span>
              <code
                data-testid="station-sics-frame"
                className="rounded bg-[var(--surface-2)] px-2 py-0.5 font-mono text-[var(--color-optical-green)]"
              >
                {sicsFrame}
              </code>
            </div>
          </div>

          {/* Weight Slider */}
          <div className="flex flex-col gap-2">
            <label
              htmlFor="station-weight-slider"
              className="text-xs font-medium text-[var(--text-secondary)]"
            >
              {t("s3ParcelWeightLabel")}
            </label>
            <input
              id="station-weight-slider"
              data-testid="station-weight-slider"
              type="range"
              min={0}
              max={SICS_MAX_WEIGHT_GRAMS}
              step={50}
              value={scale.weightGrams}
              onChange={(event) => handleWeightChange(Number(event.target.value))}
              className="h-2 w-full cursor-pointer accent-[var(--color-thermal-orange)]"
            />
          </div>

          {/* Quick Weight Presets */}
          <div className="flex flex-col gap-1.5">
            <span className="text-[11px] font-medium text-[var(--text-muted)]">
              {t("s3PresetsLabel")}
            </span>
            <div className="flex flex-wrap gap-2">
              {QUICK_WEIGHT_PRESETS_GRAMS.map((grams) => (
                <Button
                  key={grams}
                  type="button"
                  size="sm"
                  variant={scale.weightGrams === grams ? "primary" : "outline"}
                  data-testid={`station-preset-${grams}`}
                  onClick={() => handleWeightChange(grams)}
                >
                  {grams === 0 ? t("s3PresetEmpty") : `${formatWeightKg(grams)} kg`}
                </Button>
              ))}
            </div>
          </div>

          {/* Auto-Print Toggle & Manual Print */}
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-3">
            <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-[var(--text-primary)]">
              <input
                type="checkbox"
                data-testid="station-autoprint-toggle"
                checked={scale.autoPrintEnabled}
                onChange={handleToggleAutoPrint}
                className="h-4 w-4 accent-[var(--color-thermal-orange)]"
              />
              <span>{t("s3AutoPrintLabel")}</span>
            </label>

            <Button
              type="button"
              size="sm"
              variant="secondary"
              data-testid="station-manual-print-button"
              disabled={scale.phase !== "STABLE"}
              onClick={handleManualPrint}
            >
              <Printer className="mr-1.5 h-3.5 w-3.5" aria-hidden="true" />
              {t("s3ManualPrintButton")}
            </Button>
          </div>
        </div>

        {/* Right: Live zetik-wasm Thermal Preview & Session Ledger */}
        <div className="flex flex-col gap-4 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4 lg:col-span-6">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              {t("s3PreviewTitle")}
            </span>
            {activeJob && (
              <Badge variant="neutral" className="font-mono">
                JOB #{String(activeJob.jobNumber).padStart(4, "0")}
              </Badge>
            )}
          </div>

          <div className="flex min-h-[210px] flex-col items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#090a0b] p-4">
            <div aria-hidden="true" className="zetik-ruler-h w-full opacity-75" />
            {renderingPreview ? (
              <p className="font-mono text-xs text-[#9ca3af]">
                {t("s3PreviewRendering")}
              </p>
            ) : previewFrame ? (
              <div className="zetik-crossfade max-w-full rounded-[var(--radius-control)] border border-[#363b42] bg-white p-1.5">
                <ThermalCanvas
                  frame={previewFrame}
                  testId="station-thermal-canvas"
                  className="antigravity-canvas-paper block max-h-[200px] max-w-full"
                />
              </div>
            ) : (
              <p className="max-w-sm text-center text-xs leading-relaxed text-[#9ca3af]">
                {t("s3PreviewEmpty")}
              </p>
            )}
          </div>

          {/* Session Print Ledger */}
          <div className="flex flex-col gap-1.5">
            <span className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
              {t("s3LedgerRecentTitle")}
            </span>
            {scale.history.length === 0 ? (
              <p
                data-testid="station-print-ledger"
                className="text-xs text-[var(--text-muted)]"
              >
                {t("s3LedgerEmpty")}
              </p>
            ) : (
              <ul
                data-testid="station-print-ledger"
                className="flex flex-col gap-1 font-mono text-[11px]"
              >
                {scale.history.slice(0, 4).map((job) => (
                  <li
                    key={job.jobNumber}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 py-1.5"
                  >
                    <span className="text-[var(--color-thermal-orange-text)]">
                      #{String(job.jobNumber).padStart(4, "0")}
                    </span>
                    <span className="text-[var(--text-primary)]">
                      {formatWeightKg(job.weightGrams)} kg
                    </span>
                    <span className="truncate text-[var(--text-muted)]">
                      {job.expectedBarcode}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      </div>

      {/* Bottom: Match & Verify Simulated USB HID Scanner */}
      <div className="flex flex-col gap-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-col gap-0.5">
            <span className="inline-flex items-center gap-2 text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
              <ScanBarcode className="h-4 w-4 text-[var(--color-optical-green)]" aria-hidden="true" />
              {t("s3MatchTitle")}
            </span>
            <p className="text-xs text-[var(--text-secondary)]">{t("s3MatchSubtitle")}</p>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              size="sm"
              variant="primary"
              data-testid="station-scan-valid-button"
              className="min-h-[44px] sm:min-h-[32px]"
              onClick={handleSimulateValidScan}
            >
              {t("s3ScanValidButton")}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="station-scan-mismatch-button"
              onClick={handleSimulateMismatchScan}
            >
              {t("s3ScanMismatchButton")}
            </Button>
          </div>
        </div>

        <form
          className="flex flex-wrap items-end gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            runScanVerification(scanInput);
          }}
        >
          <div className="flex min-w-[240px] flex-1 flex-col gap-1">
            <label
              htmlFor="station-scan-input"
              className="text-[11px] font-medium text-[var(--text-muted)]"
            >
              {t("s3ScanInputLabel")}
            </label>
            <input
              id="station-scan-input"
              data-testid="station-scan-input"
              type="text"
              value={scanInput}
              onChange={(event) => setScanInput(event.target.value)}
              placeholder={t("s3ScanInputPlaceholder")}
              className="rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 py-1.5 font-mono text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)]"
            />
          </div>
          <Button type="submit" size="sm" variant="secondary" data-testid="station-scan-verify-button">
            {t("s3ScanVerifyButton")}
          </Button>
        </form>

        {/* Verification Feedback Banner */}
        <div
          role="status"
          data-testid="station-verify-result"
          data-status={verifyOutcome?.status ?? "PENDING"}
          className={`flex flex-col gap-1 rounded-[var(--radius-control)] border px-3 py-2.5 text-xs ${
            verifyOutcome?.status === "MATCH"
              ? "border-[var(--color-optical-green)] bg-[var(--color-optical-green)]/10 text-[var(--text-primary)]"
              : verifyOutcome?.status === "MISMATCH"
                ? "border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/15 text-[var(--text-primary)]"
                : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)]"
          }`}
        >
          {verifyOutcome === null ? (
            <span>{t("s3VerifyPending")}</span>
          ) : verifyOutcome.status === "NO_ACTIVE_JOB" ? (
            <span>{t("s3VerifyNoJob")}</span>
          ) : verifyOutcome.status === "MATCH" ? (
            <div className="flex items-center gap-2 font-medium text-[#34d399]">
              <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{t("s3VerifyMatch", { job: activeJob?.jobNumber ?? 0 })}</span>
            </div>
          ) : (
            <div className="flex items-center gap-2 font-medium text-[#f87171]">
              <ShieldAlert className="h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{t("s3VerifyMismatch", { job: activeJob?.jobNumber ?? 0 })}</span>
            </div>
          )}

          {verifyOutcome && verifyOutcome.expected && (
            <div className="mt-1 flex flex-col gap-0.5 font-mono text-[11px] text-[var(--text-secondary)]">
              <span>
                {t("s3ExpectedLabel")}: {verifyOutcome.expected}
              </span>
              <span>
                {t("s3ScannedLabel")}: {verifyOutcome.scannedNormalized || "—"}
              </span>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
