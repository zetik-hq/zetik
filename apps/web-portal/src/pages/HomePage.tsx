import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  ArrowUpRight,
  CheckCircle2,
  Download,
  Layers,
  Printer,
  RotateCw,
} from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { isWasmCancelledError, type SupportedDpi } from "@zetik/wasm-client";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
import { HomeBentoGrid, HomeBottomCta, HomeMetricsStrip } from "../home/HomeSections.js";
import {
  DEFAULT_PALLET_DATA,
  PALLET_LABEL_DOCUMENT,
  runStudioLivePreview,
  type StudioLivePalletInput,
  type StudioLivePreviewResult,
} from "../home/pallet-label.js";
import { PORTAL_DICTIONARY } from "../portal-i18n.js";
import { PortalLink } from "../router.js";
import { gradeBadgeVariant, handoffDocumentToStudio } from "../shared/studio-handoff.js";
import type { PortalPageProps } from "./types.js";

const LIVE_DPIS: readonly SupportedDpi[] = [203, 300, 600];

const LABEL_DIMENSIONS_LABEL = `${PALLET_LABEL_DOCUMENT.canvas.width_um.toLocaleString("en-US").replace(/,/g, " ")} × ${PALLET_LABEL_DOCUMENT.canvas.height_um.toLocaleString("en-US").replace(/,/g, " ")} µm`;

/**
 * Home Page (`/`, `/fr/`): Editorial metrology hero framing the live interactive
 * Zetik Studio Live WebAssembly pallet preview, followed by the 4-metric strip,
 * 2x2 capability bento grid, and bottom conversion card.
 */
export function HomePage({
  client,
  studioUrl,
  maxHandoffFragmentLength,
  referenceDate,
  onDownloadFile,
  onOpenStudioUrl,
}: PortalPageProps) {
  const { t } = useI18n(PORTAL_DICTIONARY);

  const [formState, setFormState] = useState<StudioLivePalletInput>(DEFAULT_PALLET_DATA);
  const [dpi, setDpi] = useState<SupportedDpi>(300);
  const [result, setResult] = useState<StudioLivePreviewResult | null>(null);
  const [isRendering, setIsRendering] = useState<boolean>(false);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [handoffFallbackActive, setHandoffFallbackActive] = useState<boolean>(false);
  const [scanGeneration, setScanGeneration] = useState<number>(0);
  const [scanState, setScanState] = useState<"mount" | "replay" | "idle">("mount");

  const runCounterRef = useRef<number>(0);

  const executeLiveRender = useCallback(
    async (input: StudioLivePalletInput, targetDpi: SupportedDpi) => {
      const runId = ++runCounterRef.current;
      setIsRendering(true);
      setRenderError(null);

      try {
        const next = await runStudioLivePreview(client, input, targetDpi, referenceDate);
        if (runCounterRef.current !== runId) {
          return;
        }
        setResult(next);
      } catch (error: unknown) {
        if (runCounterRef.current !== runId || isWasmCancelledError(error)) {
          return;
        }
        setRenderError(error instanceof Error ? error.message : String(error));
      } finally {
        if (runCounterRef.current === runId) {
          setIsRendering(false);
        }
      }
    },
    [client, referenceDate],
  );

  useEffect(() => {
    void executeLiveRender(formState, dpi);
  }, [executeLiveRender, formState, dpi]);

  const handleStudioHandoff = async () => {
    const sampleData = result?.data ?? {
      gtin: formState.gtin,
      lot: formState.lot,
      best_before: formState.bestBefore,
    };
    const outcome = await handoffDocumentToStudio({
      document: PALLET_LABEL_DOCUMENT,
      sampleData,
      name: "zetik-studio-live-pallet",
      fallbackFileName: "zetik-studio-live-pallet.zetik.json",
      studioUrl,
      maxHandoffFragmentLength,
      onOpenStudioUrl,
      onDownloadFile,
    });
    setHandoffFallbackActive(outcome.usedFallbackDownload);
  };

  const primaryBarcode = result?.audit.barcodes[0] ?? null;

  return (
    <div data-testid="home-page" className="flex w-full flex-col">
      {/* Editorial metrology hero (drafting grid & micrometer rulers reserved for hero only) */}
      <section
        data-testid="home-hero"
        className="zetik-hero-grid relative w-full overflow-x-clip border-b border-[var(--border-subtle)]"
      >
        <div className="relative mx-auto flex max-w-6xl flex-col items-center gap-8 px-4 py-10 sm:px-8 sm:py-14">
          <div
            aria-hidden="true"
            className="zetik-hero-rulers pointer-events-none absolute inset-x-1 inset-y-4 hidden sm:block"
          />

          <div className="relative flex max-w-3xl flex-col items-center gap-4 text-center">
            <span className="inline-flex items-center gap-2 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--text-secondary)]">
              <span
                aria-hidden="true"
                className="h-1.5 w-1.5 rounded-full bg-[var(--color-optical-green)]"
              />
              {t("heroEyebrow")}
            </span>

            <h1 className="text-balance text-3xl font-bold leading-[1.08] tracking-tight text-[var(--text-primary)] sm:text-5xl">
              {t("heroTitle")}
            </h1>

            <p className="max-w-2xl text-sm leading-relaxed text-[var(--text-secondary)] sm:text-base">
              {t("heroSubtitle")}
            </p>

            <div className="mt-1 flex flex-wrap items-center justify-center gap-3">
              <PortalLink
                to="downloads"
                data-testid="home-cta-downloads"
                className="zetik-transition-fast zetik-press inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-5 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
              >
                <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
                {t("ctaDownloadCommunity")}
              </PortalLink>

              <PortalLink
                to="playground"
                search="?scenario=2"
                data-testid="home-cta-migrate"
                className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-5 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                <Layers aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
                {t("ctaTestMigration")}
                <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
              </PortalLink>
            </div>
          </div>

          {/* Interactive Zetik Studio Live window frame */}
          <div
            data-testid="studio-live-widget"
            className="relative w-full max-w-5xl overflow-hidden rounded-[14px] border border-[var(--border-strong)] bg-[var(--surface-1)] shadow-[var(--elevation-2-shadow)]"
          >
            {/* Window chrome bar */}
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--surface-2)] px-4 py-2.5">
              <div className="flex items-center gap-2">
                <div aria-hidden="true" className="flex items-center gap-1.5">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-safety-red)]/85" />
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-industrial-amber)]/85" />
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-optical-green)]/85" />
                </div>
                <h2 className="ml-1 text-xs font-semibold text-[var(--text-primary)]">
                  {t("studioLiveTitle")}
                </h2>
                <span className="hidden font-mono text-[11px] text-[var(--text-muted)] sm:inline">
                  · i64 µm
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                {result && (
                  <Badge
                    data-testid="studio-live-iso-grade"
                    variant={gradeBadgeVariant(result.audit.iso_grade)}
                  >
                    <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                    {t("isoGradeLabel", { grade: result.audit.iso_grade })}
                  </Badge>
                )}

                <button
                  type="button"
                  data-testid="studio-live-replay-scan"
                  onClick={() => {
                    setScanGeneration((count) => count + 1);
                    setScanState("replay");
                  }}
                  className="zetik-transition-fast zetik-press inline-flex min-h-[44px] cursor-pointer items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 text-xs font-medium text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[30px]"
                >
                  <RotateCw aria-hidden="true" className="h-3 w-3" strokeWidth={1.75} />
                  {t("studioLiveReplayScan")}
                </button>
              </div>
            </div>

            <div className="grid lg:grid-cols-[minmax(0,300px)_minmax(0,1fr)]">
              {/* Left Rail: Live GS1 Pallet Variables & 203/300/600 DPI Switcher */}
              <div className="flex flex-col gap-4 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] p-4 sm:p-5 lg:border-b-0 lg:border-r">
                <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                  {t("studioLiveSubtitle")}
                </p>

                <div className="flex flex-col gap-3">
                  <label className="flex flex-col gap-1">
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                      {t("gtinLabel")}
                    </span>
                    <input
                      type="text"
                      data-testid="studio-live-gtin-input"
                      value={formState.gtin}
                      onChange={(e) => setFormState((prev) => ({ ...prev, gtin: e.target.value }))}
                      spellCheck={false}
                      className="zetik-transition-fast h-10 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)] sm:h-9"
                    />
                  </label>

                  <label className="flex flex-col gap-1">
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                      {t("lotLabel")}
                    </span>
                    <input
                      type="text"
                      data-testid="studio-live-lot-input"
                      value={formState.lot}
                      onChange={(e) => setFormState((prev) => ({ ...prev, lot: e.target.value }))}
                      spellCheck={false}
                      className="zetik-transition-fast h-10 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)] sm:h-9"
                    />
                  </label>

                  <label className="flex flex-col gap-1">
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                      {t("bestBeforeLabel")}
                    </span>
                    <input
                      type="text"
                      data-testid="studio-live-best-before-input"
                      value={formState.bestBefore}
                      onChange={(e) =>
                        setFormState((prev) => ({ ...prev, bestBefore: e.target.value }))
                      }
                      spellCheck={false}
                      className="zetik-transition-fast h-10 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)] sm:h-9"
                    />
                  </label>
                </div>

                <div className="flex flex-col gap-1.5">
                  <span className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                    <Printer aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                    {t("dpiSwitcherLabel")}
                  </span>
                  <div className="grid grid-cols-3 gap-1.5">
                    {LIVE_DPIS.map((candidate) => {
                      const active = dpi === candidate;
                      return (
                        <button
                          key={candidate}
                          type="button"
                          data-testid={`studio-live-dpi-${candidate}`}
                          aria-pressed={active}
                          onClick={() => setDpi(candidate)}
                          className={`zetik-transition-fast zetik-press min-h-[44px] cursor-pointer rounded-[var(--radius-inner)] border px-2 font-mono text-xs font-semibold sm:min-h-[36px] ${
                            active
                              ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                              : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                          }`}
                        >
                          {candidate} DPI
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="mt-auto flex flex-col gap-2 pt-2">
                  <Button
                    type="button"
                    variant="primary"
                    size="md"
                    data-testid="studio-live-handoff-button"
                    className="zetik-transition-fast zetik-press min-h-[44px] w-full sm:min-h-[38px]"
                    onClick={() => void handleStudioHandoff()}
                  >
                    {t("openInStudioLive")}
                    <ArrowUpRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
                  </Button>

                  {handoffFallbackActive && (
                    <div
                      data-testid="studio-live-handoff-fallback"
                      className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2 text-xs text-[var(--color-amber-text)]"
                    >
                      {t("handoffFallbackNotice")}
                    </div>
                  )}
                </div>
              </div>

              {/* Right Optical Chamber: Always dark matte stage holding true-white thermal paper */}
              <div
                data-theme="dark"
                className="zetik-scan-trigger flex min-w-0 flex-col justify-between gap-3 bg-[#090a0b] p-4 text-[#f4f5f6] sm:p-5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span className="font-semibold text-[#f4f5f6]">{t("livePreviewTitle")}</span>
                  <span
                    data-testid="studio-live-frame-meta"
                    className="font-mono text-[11px] text-[#9ca3af]"
                  >
                    {result?.preview
                      ? `${result.preview.widthDots} × ${result.preview.heightDots} dots @ ${result.dpi} DPI`
                      : isRendering
                        ? t("renderingPreview")
                        : `${dpi} DPI`}
                  </span>
                </div>

                <div aria-hidden="true" className="zetik-ruler-h w-full opacity-80" />

                <div className="flex min-h-60 flex-col items-center justify-center gap-2 py-2">
                  {renderError ? (
                    <p role="alert" className="font-mono text-xs text-[#f87171]">
                      {t("renderErrorPrefix")}: {renderError}
                    </p>
                  ) : result?.preview ? (
                    <>
                      <div className="relative max-w-full overflow-hidden rounded-[var(--radius-control)] border border-[#363b42] bg-white p-2 shadow-sm">
                        <div key={result.dpi} className="zetik-crossfade">
                          <ThermalCanvas
                            frame={result.preview}
                            testId="studio-live-canvas"
                            className="antigravity-canvas-paper block max-h-[300px] max-w-full"
                          />
                        </div>
                        <span
                          key={scanGeneration}
                          data-testid="studio-live-scan-line"
                          data-scan-run={String(scanGeneration)}
                          aria-hidden="true"
                          onAnimationEnd={() => setScanState("idle")}
                          className={
                            scanState === "replay"
                              ? "zetik-scan-line zetik-scan-line--replay"
                              : scanState === "idle"
                                ? "zetik-scan-line zetik-scan-line--idle"
                                : "zetik-scan-line"
                          }
                        />
                      </div>
                      <span className="font-mono text-[11px] text-[#9ca3af]">
                        {LABEL_DIMENSIONS_LABEL}
                      </span>
                    </>
                  ) : (
                    <p className="font-mono text-xs text-[#9ca3af]">{t("renderingPreview")}</p>
                  )}
                </div>

                {result && (
                  <div
                    data-testid="studio-live-metrics"
                    className="grid grid-cols-2 gap-3 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#121315] p-3 font-mono text-xs text-[#f4f5f6] sm:grid-cols-4"
                  >
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("dotPitchLabel")} ({result.dpi} DPI)
                      </span>
                      <span className="font-semibold">
                        {(result.audit.dot_pitch_nm / 1000).toFixed(1)} µm
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("moduleDotsLabel")}
                      </span>
                      <span className="font-semibold">
                        {primaryBarcode ? `${primaryBarcode.module_dots} dots` : "—"}
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("jitterLabel")}
                      </span>
                      <span className="font-semibold">
                        {primaryBarcode ? `${(primaryBarcode.jitter_nm / 1000).toFixed(1)} µm` : "—"}
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("quietZoneLabel")}
                      </span>
                      <span
                        className={`font-semibold ${
                          primaryBarcode?.quiet_zone_valid ? "text-[#34d399]" : "text-[#f87171]"
                        }`}
                      >
                        {primaryBarcode
                          ? primaryBarcode.quiet_zone_valid
                            ? t("quietZoneOk")
                            : t("quietZoneFail")
                          : "—"}
                      </span>
                    </div>
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      </section>

      <HomeMetricsStrip />
      <HomeBentoGrid />
      <HomeBottomCta />
    </div>
  );
}
