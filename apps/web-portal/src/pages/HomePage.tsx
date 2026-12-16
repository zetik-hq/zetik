import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowRight, ArrowUpRight, CheckCircle2, Download, Layers, Printer } from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import { isWasmCancelledError, type SupportedDpi } from "@zetik/wasm-client";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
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

/**
 * Home Page (`/`, `/fr/`): "10-Second Proof" featuring the lightweight Zetik Studio Live
 * interactive widget backed directly by `@zetik/wasm-client` (no iframe or full editor).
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
    <div data-testid="home-page" className="flex flex-col gap-5">
      {/* Above-the-fold Hero + Dual Primary CTAs */}
      <section className="flex flex-col gap-4 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Badge variant="optical">{t("heroEyebrow")}</Badge>
          {result && (
            <Badge
              data-testid="studio-live-iso-grade"
              variant={gradeBadgeVariant(result.audit.iso_grade)}
            >
              <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("isoGradeLabel", { grade: result.audit.iso_grade })}
            </Badge>
          )}
        </div>

        <div className="flex flex-col gap-2">
          <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">{t("heroTitle")}</h1>
          <p className="max-w-3xl text-sm text-[var(--text-secondary)]">{t("heroSubtitle")}</p>
        </div>

        <div className="flex flex-wrap items-center gap-3">
          <PortalLink
            to="downloads"
            data-testid="home-cta-downloads"
            className="inline-flex h-10 items-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-white transition-opacity hover:opacity-95"
          >
            <Download className="h-4 w-4" strokeWidth={1.75} />
            {t("ctaDownloadCommunity")}
          </PortalLink>

          <PortalLink
            to="playground"
            search="?scenario=2"
            data-testid="home-cta-migrate"
            className="inline-flex h-10 items-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] px-4 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
          >
            <Layers className="h-4 w-4" strokeWidth={1.75} />
            {t("ctaTestMigration")}
            <ArrowRight className="h-3.5 w-3.5" strokeWidth={1.75} />
          </PortalLink>
        </div>
      </section>

      {/* Above-the-fold Zetik Studio Live Interactive Widget */}
      <SurfaceCard
        elevation={1}
        data-testid="studio-live-widget"
        className="grid gap-5 lg:grid-cols-[minmax(0,340px)_minmax(0,1fr)]"
      >
        {/* Left Controls: Live GS1 Pallet Variables & 203/300/600 DPI Switcher */}
        <div className="flex flex-col gap-4">
          <div>
            <h2 className="text-sm font-semibold">{t("studioLiveTitle")}</h2>
            <p className="mt-1 text-xs text-[var(--text-muted)]">{t("studioLiveSubtitle")}</p>
          </div>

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
                className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] outline-none focus:border-[var(--color-thermal-orange)]"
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
                className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] outline-none focus:border-[var(--color-thermal-orange)]"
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
                onChange={(e) => setFormState((prev) => ({ ...prev, bestBefore: e.target.value }))}
                spellCheck={false}
                className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 font-mono text-xs text-[var(--text-primary)] outline-none focus:border-[var(--color-thermal-orange)]"
              />
            </label>
          </div>

          <div className="flex flex-col gap-1.5">
            <span className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
              <Printer className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("dpiSwitcherLabel")}
            </span>
            <div className="grid grid-cols-3 gap-2">
              {LIVE_DPIS.map((candidate) => {
                const active = dpi === candidate;
                return (
                  <button
                    key={candidate}
                    type="button"
                    data-testid={`studio-live-dpi-${candidate}`}
                    aria-pressed={active}
                    onClick={() => setDpi(candidate)}
                    className={`cursor-pointer rounded-[var(--radius-inner)] border px-3 py-2 font-mono text-xs font-semibold transition-colors ${
                      active
                        ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-white"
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
              onClick={() => void handleStudioHandoff()}
            >
              {t("openInStudioLive")}
              <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
            </Button>

            {handoffFallbackActive && (
              <div
                data-testid="studio-live-handoff-fallback"
                className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2 text-xs text-[#b45309] dark:text-[#fbbf24]"
              >
                {t("handoffFallbackNotice")}
              </div>
            )}
          </div>
        </div>

        {/* Right Preview: Real 1-Bit Thermal Canvas + Dot-Snapping Telemetry */}
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-[var(--text-muted)]">
            <span className="font-semibold text-[var(--text-primary)]">
              {t("livePreviewTitle")}
            </span>
            <span data-testid="studio-live-frame-meta" className="font-mono">
              {result?.preview
                ? `${result.preview.widthDots} × ${result.preview.heightDots} dots @ ${result.dpi} DPI`
                : isRendering
                  ? t("renderingPreview")
                  : `${dpi} DPI`}
            </span>
          </div>

          <div className="antigravity-surface-0 flex min-h-64 items-center justify-center p-4">
            {renderError ? (
              <p role="alert" className="font-mono text-xs text-[#b91c1c] dark:text-[#f87171]">
                {t("renderErrorPrefix")}: {renderError}
              </p>
            ) : result?.preview ? (
              <ThermalCanvas
                frame={result.preview}
                testId="studio-live-canvas"
                className="antigravity-canvas-paper max-h-[300px] max-w-full rounded-[var(--radius-control)] border border-[var(--border-strong)]"
              />
            ) : (
              <p className="font-mono text-xs text-[var(--text-muted)]">{t("renderingPreview")}</p>
            )}
          </div>

          {result && (
            <div
              data-testid="studio-live-metrics"
              className="grid grid-cols-2 gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 font-mono text-xs sm:grid-cols-4"
            >
              <div>
                <span className="block text-[10px] uppercase text-[var(--text-muted)]">
                  {t("dotPitchLabel")} ({result.dpi} DPI)
                </span>
                <span className="font-semibold">
                  {(result.audit.dot_pitch_nm / 1000).toFixed(1)} µm
                </span>
              </div>
              <div>
                <span className="block text-[10px] uppercase text-[var(--text-muted)]">
                  {t("moduleDotsLabel")}
                </span>
                <span className="font-semibold">
                  {primaryBarcode ? `${primaryBarcode.module_dots} dots` : "—"}
                </span>
              </div>
              <div>
                <span className="block text-[10px] uppercase text-[var(--text-muted)]">
                  {t("jitterLabel")}
                </span>
                <span className="font-semibold">
                  {primaryBarcode ? `${(primaryBarcode.jitter_nm / 1000).toFixed(1)} µm` : "—"}
                </span>
              </div>
              <div>
                <span className="block text-[10px] uppercase text-[var(--text-muted)]">
                  {t("quietZoneLabel")}
                </span>
                <span
                  className={`font-semibold ${
                    primaryBarcode?.quiet_zone_valid
                      ? "text-[#047857] dark:text-[#34d399]"
                      : "text-[#b91c1c] dark:text-[#f87171]"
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
      </SurfaceCard>
    </div>
  );
}
