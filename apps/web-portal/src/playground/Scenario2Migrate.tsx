import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type DragEvent,
} from "react";
import {
  AlertTriangle,
  ArrowUpRight,
  CheckCircle2,
  FileCode2,
  Layers,
  Play,
  Upload,
} from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import {
  MAX_LEGACY_STREAM_BYTES,
  isWasmCancelledError,
  type MigrationEquivalence,
  type SupportedDpi,
} from "@zetik/wasm-client";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
import { handoffDocumentToStudio } from "../shared/studio-handoff.js";
import { PLAYGROUND_DICTIONARY } from "./i18n.js";
import {
  MIGRATE_PRESETS,
  MigrateInputError,
  runMigrateLive,
  type MigrateCompareView,
  type MigrateLiveResult,
  type MigratePresetId,
} from "./migrate-scenario.js";
import type { PlaygroundScenarioProps } from "./types.js";

const MIGRATE_DPIS: readonly SupportedDpi[] = [203, 300, 600];
const MAX_KB = Math.round(MAX_LEGACY_STREAM_BYTES / 1024);

function verdictBadgeVariant(
  outcome: MigrationEquivalence | undefined,
): "optical" | "amber" | "safety" {
  if (outcome === "equivalent") {
    return "optical";
  }
  if (outcome === "incomplete") {
    return "amber";
  }
  return "safety";
}

function formatSkippedReason(reason: unknown): string {
  if (typeof reason === "string") {
    return reason;
  }
  if (reason && typeof reason === "object") {
    return JSON.stringify(reason);
  }
  return "unsupported";
}

/**
 * Playground Scenario 2 — Zetik Migrate Live:
 * Drag-and-drop / paste `.zpl`, `.prn`, and `.tspl` streams + built-in BarTender/NiceLabel
 * presets invoking `WasmClient.migrateLegacyStream`, with reconstructed IR layers,
 * variables, diagnostics, toggleable Reference / Reconstructed / Pixel-Overlay canvas,
 * equivalence verdict, and `#ir=` handoff to Zetik Studio.
 */
export function Scenario2Migrate({
  client,
  studioUrl,
  maxHandoffFragmentLength,
  onDownloadFile,
  onOpenStudioUrl,
}: PlaygroundScenarioProps) {
  const { t } = useI18n(PLAYGROUND_DICTIONARY);

  const defaultPreset = MIGRATE_PRESETS[0] ?? {
    id: "bartender-zpl-shipping" as const,
    fileName: "bartender-shipping.zpl",
    vendor: "BarTender",
    language: "zpl" as const,
    dpi: 203 as const,
    stream: "",
  };
  const [activePresetId, setActivePresetId] = useState<MigratePresetId | null>(defaultPreset.id);
  const [streamText, setStreamText] = useState<string>(defaultPreset.stream);
  const [sourceFileName, setSourceFileName] = useState<string>(defaultPreset.fileName);
  const [dpi, setDpi] = useState<SupportedDpi>(defaultPreset.dpi);
  const [compareView, setCompareView] = useState<MigrateCompareView>("overlay");
  const [result, setResult] = useState<MigrateLiveResult | null>(null);
  const [isRunning, setIsRunning] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [isDragging, setIsDragging] = useState<boolean>(false);
  const [handoffFallbackActive, setHandoffFallbackActive] = useState<boolean>(false);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const runCounterRef = useRef<number>(0);

  const executeMigration = useCallback(
    async (payload: string | Uint8Array, targetDpi: SupportedDpi) => {
      const runId = ++runCounterRef.current;
      setIsRunning(true);
      setErrorMessage(null);
      setHandoffFallbackActive(false);

      try {
        const next = await runMigrateLive(client, payload, { dpi: targetDpi });
        if (runCounterRef.current !== runId) {
          return;
        }
        setResult(next);
      } catch (error: unknown) {
        if (runCounterRef.current !== runId || isWasmCancelledError(error)) {
          return;
        }
        setResult(null);
        if (error instanceof MigrateInputError) {
          if (error.code === "empty") {
            setErrorMessage(t("s2ErrorEmpty"));
          } else if (error.code === "too_large") {
            setErrorMessage(t("s2ErrorTooLarge", { maxKb: MAX_KB }));
          } else {
            setErrorMessage(error.message);
          }
        } else {
          setErrorMessage(error instanceof Error ? error.message : String(error));
        }
      } finally {
        if (runCounterRef.current === runId) {
          setIsRunning(false);
        }
      }
    },
    [client, t],
  );

  useEffect(() => {
    void executeMigration(defaultPreset.stream, defaultPreset.dpi);
  }, [executeMigration, defaultPreset.stream, defaultPreset.dpi]);

  const handleSelectPreset = (presetId: MigratePresetId) => {
    const preset = MIGRATE_PRESETS.find((p) => p.id === presetId);
    if (!preset) {
      return;
    }
    setActivePresetId(preset.id);
    setStreamText(preset.stream);
    setSourceFileName(preset.fileName);
    setDpi(preset.dpi);
    void executeMigration(preset.stream, preset.dpi);
  };

  const handleFileLoad = async (file: File) => {
    setActivePresetId(null);
    setSourceFileName(file.name);

    if (file.size > MAX_LEGACY_STREAM_BYTES) {
      setResult(null);
      setErrorMessage(t("s2ErrorTooLarge", { maxKb: MAX_KB }));
      return;
    }

    const text = await file.text();
    setStreamText(text);
    void executeMigration(text, dpi);
  };

  const handleFileInputChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file) {
      void handleFileLoad(file);
    }
    event.target.value = "";
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setIsDragging(false);
    const file = event.dataTransfer.files?.[0];
    if (file) {
      void handleFileLoad(file);
    }
  };

  const handleDpiChange = (nextDpi: SupportedDpi) => {
    setDpi(nextDpi);
    if (streamText.trim().length > 0) {
      void executeMigration(streamText, nextDpi);
    }
  };

  const handleStudioHandoff = async () => {
    if (!result) {
      return;
    }
    const baseName = sourceFileName.replace(/\.[^.]+$/, "") || "migrated-label";
    const outcome = await handoffDocumentToStudio({
      document: result.reconstructedDocument,
      sampleData: result.sampleData,
      name: baseName,
      fallbackFileName: `${baseName}.zetik.json`,
      studioUrl,
      maxHandoffFragmentLength,
      onOpenStudioUrl,
      onDownloadFile,
    });
    setHandoffFallbackActive(outcome.usedFallbackDownload);
  };

  const presetLabel = (id: MigratePresetId): string => {
    switch (id) {
      case "bartender-zpl-shipping":
        return t("s2PresetBartender");
      case "nicelabel-zpl-variables":
        return t("s2PresetNicelabel");
      case "tspl2-industrial":
        return t("s2PresetTspl");
    }
  };

  const verdictLabel = (outcome: MigrationEquivalence | undefined): string => {
    if (outcome === "equivalent") {
      return t("s2VerdictEquivalent");
    }
    if (outcome === "incomplete") {
      return t("s2VerdictIncomplete");
    }
    return t("s2VerdictNotEquivalent");
  };

  const activeFrame =
    result === null
      ? null
      : compareView === "reference"
        ? result.referenceFrame
        : compareView === "reconstructed"
          ? result.reconstructedFrame
          : result.overlayFrame;

  const diagnosticCount =
    (result?.report.skipped_commands.length ?? 0) + (result?.report.raster_fallbacks.length ?? 0);

  return (
    <div data-testid="scenario-2-panel" className="flex flex-col gap-5">
      {/* Input Card: Presets + Drag/Drop + Paste */}
      <SurfaceCard elevation={1} className="flex flex-col gap-4">
        <div>
          <h2 className="text-base font-semibold">{t("s2Title")}</h2>
          <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("s2Subtitle")}</p>
        </div>

        {/* Built-in Presets */}
        <div className="flex flex-col gap-1.5">
          <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
            {t("s2PresetsLabel")}
          </span>
          <div className="flex flex-wrap gap-2">
            {MIGRATE_PRESETS.map((preset) => {
              const active = activePresetId === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  data-testid={`migrate-preset-${preset.id}`}
                  aria-pressed={active}
                  onClick={() => handleSelectPreset(preset.id)}
                  className={`zetik-transition-fast zetik-press min-h-[44px] cursor-pointer rounded-[var(--radius-inner)] border px-3 py-1.5 text-xs font-semibold sm:min-h-[34px] ${
                    active
                      ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {presetLabel(preset.id)}
                </button>
              );
            })}
          </div>
        </div>

        {/* Dropzone + File Picker */}
        <div
          data-testid="migrate-dropzone"
          onDragOver={(e) => {
            e.preventDefault();
            setIsDragging(true);
          }}
          onDragLeave={() => setIsDragging(false)}
          onDrop={handleDrop}
          onClick={() => fileInputRef.current?.click()}
          role="button"
          tabIndex={0}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              fileInputRef.current?.click();
            }
          }}
          className={`flex cursor-pointer flex-col items-center justify-center gap-1.5 rounded-[var(--radius-inner)] border border-dashed px-4 py-4 text-center transition-colors ${
            isDragging
              ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10"
              : "border-[var(--border-strong)] bg-[var(--surface-0)] hover:border-[var(--color-thermal-orange)]"
          }`}
        >
          <Upload className="h-4 w-4 text-[var(--color-thermal-orange-text)]" strokeWidth={1.75} />
          <span className="text-xs font-medium text-[var(--text-primary)]">
            {t("s2DropzoneTitle")}
          </span>
          <span className="font-mono text-[11px] text-[var(--text-muted)]">
            {t("s2DropzoneHint", { maxKb: MAX_KB })}
          </span>
          <input
            ref={fileInputRef}
            type="file"
            accept=".zpl,.prn,.tspl,.txt"
            data-testid="migrate-file-input"
            onChange={handleFileInputChange}
            className="hidden"
          />
        </div>

        {/* Stream Editor + DPI + Run */}
        <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_220px]">
          <label className="flex flex-col gap-1">
            <span className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
              <FileCode2 className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("s2StreamLabel")} ({sourceFileName})
            </span>
            <textarea
              data-testid="migrate-stream-textarea"
              rows={5}
              value={streamText}
              onChange={(e) => {
                setActivePresetId(null);
                setStreamText(e.target.value);
              }}
              spellCheck={false}
              className="rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] p-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)]"
            />
          </label>

          <div className="flex flex-col justify-between gap-3">
            <div className="flex flex-col gap-1.5">
              <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                {t("s2DpiLabel")}
              </span>
              <div className="grid grid-cols-3 gap-1.5">
                {MIGRATE_DPIS.map((candidate) => {
                  const active = dpi === candidate;
                  return (
                    <button
                      key={candidate}
                      type="button"
                      data-testid={`migrate-dpi-${candidate}`}
                      aria-pressed={active}
                      onClick={() => handleDpiChange(candidate)}
                      className={`zetik-transition-fast zetik-press min-h-[44px] cursor-pointer rounded-[var(--radius-inner)] border px-2 py-1.5 font-mono text-xs font-semibold sm:min-h-[34px] ${
                        active
                          ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                          : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      {candidate}
                    </button>
                  );
                })}
              </div>
            </div>

            <Button
              type="button"
              variant="primary"
              size="md"
              data-testid="migrate-run-button"
              className="min-h-[44px] sm:min-h-[36px]"
              disabled={isRunning}
              onClick={() => void executeMigration(streamText, dpi)}
            >
              <Play className="h-3.5 w-3.5" strokeWidth={1.75} />
              {isRunning ? t("s2Running") : t("s2RunButton")}
            </Button>
          </div>
        </div>

        {errorMessage && (
          <div
            role="alert"
            data-testid="migrate-error-banner"
            className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#dc2626]/45 bg-[#dc2626]/10 px-3.5 py-2.5 text-xs text-[#b91c1c] dark:text-[#fca5a5]"
          >
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span>
              <strong>{t("s2ErrorPrefix")}:</strong> {errorMessage}
            </span>
          </div>
        )}
      </SurfaceCard>

      {/* Results: Optical Comparison Canvas + Diagnostics */}
      {result && (
        <div className="grid gap-5 lg:grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)]">
          {/* Optical Comparison Canvas */}
          <SurfaceCard elevation={1} className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <Badge
                  data-testid="migrate-verdict-badge"
                  variant={verdictBadgeVariant(result.report.verdict?.outcome)}
                >
                  {result.report.verdict?.outcome === "equivalent" ? (
                    <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                  ) : (
                    <AlertTriangle className="h-3.5 w-3.5" strokeWidth={1.75} />
                  )}
                  {verdictLabel(result.report.verdict?.outcome)}
                </Badge>
                <Badge variant="neutral" data-testid="migrate-pixel-match">
                  {t("s2PixelMatch", { pct: (result.report.pixel_match_bps / 100).toFixed(2) })}
                </Badge>
              </div>

              <span className="font-mono text-[11px] text-[var(--text-muted)]">
                {t("s2DetectedLang", { lang: result.report.detected_language.toUpperCase() })} ·{" "}
                {result.report.width_dots}×{result.report.height_dots} dots @ {result.report.dpi}{" "}
                DPI
              </span>
            </div>

            {/* View Toggle: Reference / Reconstructed / Pixel Overlay */}
            <div className="flex flex-wrap items-center gap-1.5">
              {(
                [
                  { id: "reference", label: t("s2ViewReference") },
                  { id: "reconstructed", label: t("s2ViewReconstructed") },
                  { id: "overlay", label: t("s2ViewOverlay") },
                ] as const
              ).map((mode) => {
                const active = compareView === mode.id;
                return (
                  <button
                    key={mode.id}
                    type="button"
                    data-testid={`migrate-view-${mode.id}`}
                    aria-pressed={active}
                    onClick={() => setCompareView(mode.id)}
                    className={`zetik-transition-fast zetik-press min-h-[44px] cursor-pointer rounded-[var(--radius-inner)] border px-3 py-1.5 text-xs font-semibold sm:min-h-[34px] ${
                      active
                        ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                        : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)]"
                    }`}
                  >
                    {mode.label}
                  </button>
                );
              })}
            </div>

            <div
              data-theme="dark"
              className="flex min-h-56 flex-col items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#090a0b] p-4"
            >
              <div aria-hidden="true" className="zetik-ruler-h w-full opacity-75" />
              {activeFrame && (
                <div
                  key={`${compareView}-${dpi}`}
                  className="zetik-crossfade max-w-full rounded-[var(--radius-control)] border border-[#363b42] bg-white p-2"
                >
                  <ThermalCanvas
                    frame={activeFrame}
                    testId="migrate-comparison-canvas"
                    className="antigravity-canvas-paper block max-h-[260px] max-w-full"
                  />
                </div>
              )}
            </div>

            {compareView === "overlay" && (
              <div
                data-testid="migrate-overlay-legend"
                className="flex flex-wrap items-center gap-4 font-mono text-[11px] text-[var(--text-secondary)]"
              >
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-sm bg-[#111827]" />
                  {t("s2LegendMatch", { count: result.overlayStats.matchingInk })}
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-sm bg-[#2563eb]" />
                  {t("s2LegendRefOnly", { count: result.overlayStats.referenceOnlyInk })}
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-sm bg-[#dc2626]" />
                  {t("s2LegendRecOnly", { count: result.overlayStats.reconstructedOnlyInk })}
                </span>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-3 pt-1">
              <Button
                type="button"
                variant="primary"
                size="md"
                data-testid="migrate-handoff-button"
                className="min-h-[44px] max-w-full whitespace-normal py-2 text-center leading-tight sm:min-h-[36px] sm:whitespace-nowrap"
                onClick={() => void handleStudioHandoff()}
              >
                {t("s2OpenInStudio")}
                <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
              </Button>
              {handoffFallbackActive && (
                <span
                  data-testid="migrate-handoff-fallback"
                  className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-1.5 text-xs text-[var(--color-amber-text)]"
                >
                  {t("s2HandoffFallback")}
                </span>
              )}
            </div>
          </SurfaceCard>

          {/* Reconstructed IR Layers, Variables & Diagnostics */}
          <SurfaceCard elevation={1} className="flex flex-col gap-4">
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-1.5 text-xs font-semibold">
                <Layers className="h-4 w-4 text-[var(--color-thermal-orange-text)]" strokeWidth={1.75} />
                {t("s2LayersTitle", { count: result.reconstructedDocument.layers.length })}
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)]">
                {t("s2MatchedLayers", {
                  matched: result.report.matched_layers,
                  total: result.report.total_layers,
                })}
              </span>
            </div>

            <ul
              data-testid="migrate-layers-list"
              className="flex max-h-40 flex-col gap-1.5 overflow-y-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 font-mono text-[11px]"
            >
              {result.reconstructedDocument.layers.map((layer) => (
                <li
                  key={layer.layer_id}
                  className="flex items-center justify-between gap-2 rounded px-2 py-1 hover:bg-[var(--surface-1)]"
                >
                  <span className="font-semibold text-[var(--text-primary)]">{layer.layer_id}</span>
                  <Badge variant="neutral">{layer.type}</Badge>
                </li>
              ))}
            </ul>

            {/* Extracted Variables */}
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-semibold">
                {t("s2VariablesTitle", { count: result.report.variables.length })}
              </span>
              <div
                data-testid="migrate-variables-list"
                className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 font-mono text-[11px]"
              >
                {result.report.variables.length === 0 ? (
                  <p className="text-[var(--text-muted)]">{t("s2NoVariables")}</p>
                ) : (
                  <ul className="flex flex-col gap-1">
                    {result.report.variables.map((v) => (
                      <li key={`${v.name}-${v.offset}`} className="flex items-center justify-between gap-2">
                        <span className="font-semibold text-[var(--text-primary)]">
                          {v.name} ({v.command}
                          {v.field_number !== null ? v.field_number : ""})
                        </span>
                        <span className="text-[var(--text-muted)]">
                          {v.sample ?? v.kind}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>

            {/* Skipped Commands & Raster Fallbacks */}
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-semibold">
                {t("s2DiagnosticsTitle", { count: diagnosticCount })}
              </span>
              <div
                data-testid="migrate-diagnostics-list"
                className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 font-mono text-[11px]"
              >
                {diagnosticCount === 0 ? (
                  <p className="text-[var(--color-optical-text)]">{t("s2NoDiagnostics")}</p>
                ) : (
                  <ul className="flex flex-col gap-1.5">
                    {result.report.skipped_commands.map((cmd, idx) => (
                      <li
                        key={`skip-${cmd.name}-${cmd.offset}-${idx}`}
                        className="flex flex-wrap items-center justify-between gap-2"
                      >
                        <span className="inline-flex items-center gap-1.5">
                          <Badge variant="amber">{t("s2SkippedTag")}</Badge>
                          <span className="font-semibold">{cmd.name}</span>
                        </span>
                        <span className="text-[var(--text-muted)]">
                          L{cmd.line} · {formatSkippedReason(cmd.reason)}
                        </span>
                      </li>
                    ))}
                    {result.report.raster_fallbacks.map((fb, idx) => (
                      <li
                        key={`fb-${fb.layer_id}-${fb.offset}-${idx}`}
                        className="flex flex-wrap items-center justify-between gap-2"
                      >
                        <span className="inline-flex items-center gap-1.5">
                          <Badge variant="amber">{t("s2FallbackTag")}</Badge>
                          <span className="font-semibold">
                            {fb.command} ({fb.layer_id})
                          </span>
                        </span>
                        <span className="text-[var(--text-muted)]">
                          L{fb.line} · {fb.reason}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          </SurfaceCard>
        </div>
      )}
    </div>
  );
}
