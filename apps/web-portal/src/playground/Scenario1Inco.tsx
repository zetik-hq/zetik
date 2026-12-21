import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowUpRight, CheckCircle2, Languages, Printer, RotateCcw, ShieldAlert } from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import {
  isWasmCancelledError,
  type IncoEmphasis,
  type IncoLanguage,
} from "@zetik/wasm-client";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
import { gradeBadgeVariant, handoffDocumentToStudio } from "../shared/studio-handoff.js";
import { PLAYGROUND_DICTIONARY } from "./i18n.js";
import {
  DEFAULT_INCO_INGREDIENTS,
  DEFAULT_INCO_PRODUCT_NAMES,
  INCO_EMPHASIS_MODES,
  INCO_LANGUAGES,
  highlightIncoAllergens,
  runIncoMultiDpiPreview,
  type IncoMultiDpiResult,
} from "./inco-scenario.js";
import type { PlaygroundScenarioProps } from "./types.js";

function emphasisMarkClass(emphasis: IncoEmphasis): string {
  switch (emphasis) {
    case "bold":
      return "rounded bg-[var(--color-thermal-orange)]/15 px-1 font-bold text-[var(--text-primary)]";
    case "underline":
      return "rounded bg-[var(--color-thermal-orange)]/15 px-1 underline decoration-2 text-[var(--text-primary)]";
    case "bold_underline":
      return "rounded bg-[var(--color-thermal-orange)]/15 px-1 font-bold underline decoration-2 text-[var(--text-primary)]";
    case "uppercase":
      return "rounded bg-[var(--color-thermal-orange)]/15 px-1 font-semibold uppercase text-[var(--text-primary)]";
  }
}

/**
 * Playground Scenario 1 — Agrifood EU INCO 1169/2011 & Multi-DPI:
 * Live 14-allergen highlighting across FR/EN/DE/ES/IT/NL, side-by-side 203 DPI vs 600 DPI
 * thermal canvases with Dot-Snapping metrics, and one-click `#ir=` handoff to Zetik Studio.
 */
export function Scenario1Inco({
  client,
  studioUrl,
  maxHandoffFragmentLength,
  referenceDate,
  onDownloadFile,
  onOpenStudioUrl,
}: PlaygroundScenarioProps) {
  const { t, locale } = useI18n(PLAYGROUND_DICTIONARY);

  const initialLang: IncoLanguage = locale === "fr" ? "fr" : "en";
  const [language, setLanguage] = useState<IncoLanguage>(initialLang);
  const [emphasis, setEmphasis] = useState<IncoEmphasis>("bold_underline");
  const [productName, setProductName] = useState<string>(DEFAULT_INCO_PRODUCT_NAMES[initialLang]);
  const [ingredients, setIngredients] = useState<string>(DEFAULT_INCO_INGREDIENTS[initialLang]);
  const [result, setResult] = useState<IncoMultiDpiResult | null>(null);
  const [isRendering, setIsRendering] = useState<boolean>(false);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [handoffFallbackActive, setHandoffFallbackActive] = useState<boolean>(false);

  const runCounterRef = useRef<number>(0);

  const highlighted = useMemo(
    () => highlightIncoAllergens(ingredients, language),
    [ingredients, language],
  );

  const handleLanguageSelect = (nextLang: IncoLanguage) => {
    const isUsingDefaultIngredients = ingredients === DEFAULT_INCO_INGREDIENTS[language];
    const isUsingDefaultProduct = productName === DEFAULT_INCO_PRODUCT_NAMES[language];
    setLanguage(nextLang);
    if (isUsingDefaultIngredients) {
      setIngredients(DEFAULT_INCO_INGREDIENTS[nextLang]);
    }
    if (isUsingDefaultProduct) {
      setProductName(DEFAULT_INCO_PRODUCT_NAMES[nextLang]);
    }
  };

  const handleResetSample = () => {
    setProductName(DEFAULT_INCO_PRODUCT_NAMES[language]);
    setIngredients(DEFAULT_INCO_INGREDIENTS[language]);
  };

  const executePreview = useCallback(async () => {
    const runId = ++runCounterRef.current;
    setIsRendering(true);
    setRenderError(null);

    try {
      const next = await runIncoMultiDpiPreview(
        client,
        {
          productName,
          ingredients,
          language,
          emphasis,
          lot: "LOT2026A",
          bestBefore: "261115",
        },
        referenceDate,
        () => runCounterRef.current !== runId,
      );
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
  }, [client, productName, ingredients, language, emphasis, referenceDate]);

  useEffect(() => {
    void executePreview();
  }, [executePreview]);

  const handleStudioHandoff = async () => {
    if (!result) {
      return;
    }
    const outcome = await handoffDocumentToStudio({
      document: result.document,
      sampleData: result.data,
      name: `zetik-inco-${language}`,
      fallbackFileName: `zetik-inco-${language}.zetik.json`,
      studioUrl,
      maxHandoffFragmentLength,
      onOpenStudioUrl,
      onDownloadFile,
    });
    setHandoffFallbackActive(outcome.usedFallbackDownload);
  };

  const emphasisLabel = (mode: IncoEmphasis): string => {
    switch (mode) {
      case "bold":
        return t("s1EmphasisBold");
      case "underline":
        return t("s1EmphasisUnderline");
      case "bold_underline":
        return t("s1EmphasisBoldUnderline");
      case "uppercase":
        return t("s1EmphasisUppercase");
    }
  };

  return (
    <div data-testid="scenario-1-panel" className="flex flex-col gap-5">
      {/* Editor & Live EU INCO Highlighting */}
      <SurfaceCard elevation={1} className="flex flex-col gap-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold">{t("s1Title")}</h2>
            <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("s1Subtitle")}</p>
          </div>
          {result && (
            <Badge
              data-testid="inco-floor-badge"
              variant={result.incoCompliant ? "optical" : "safety"}
            >
              {result.incoCompliant ? (
                <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5" strokeWidth={1.75} />
              )}
              {result.incoCompliant ? t("s1IncoFloorPass") : t("s1IncoFloorFail")}
            </Badge>
          )}
        </div>

        {/* Language & Emphasis Controls */}
        <div className="grid gap-4 md:grid-cols-[minmax(0,1fr)_220px]">
          <div className="flex flex-col gap-1.5">
            <span className="flex items-center gap-1.5 font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
              <Languages className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("s1LanguageLabel")}
            </span>
            <div className="flex flex-wrap gap-1.5">
              {INCO_LANGUAGES.map((lang) => {
                const active = lang === language;
                return (
                  <button
                    key={lang}
                    type="button"
                    data-testid={`inco-lang-${lang}`}
                    aria-pressed={active}
                    onClick={() => handleLanguageSelect(lang)}
                    className={`zetik-transition-fast zetik-press min-h-[44px] cursor-pointer rounded-[var(--radius-inner)] border px-3 py-1.5 font-mono text-xs font-semibold uppercase sm:min-h-[34px] ${
                      active
                        ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                        : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {lang.toUpperCase()}
                  </button>
                );
              })}
            </div>
          </div>

          <label className="flex flex-col gap-1.5">
            <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
              {t("s1EmphasisLabel")}
            </span>
            <select
              data-testid="inco-emphasis-select"
              value={emphasis}
              onChange={(e) => setEmphasis(e.target.value as IncoEmphasis)}
              className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)]"
            >
              {INCO_EMPHASIS_MODES.map((mode) => (
                <option key={mode} value={mode}>
                  {emphasisLabel(mode)}
                </option>
              ))}
            </select>
          </label>
        </div>

        {/* Product Name & Raw Ingredients Editor */}
        <div className="grid gap-4 lg:grid-cols-2">
          <div className="flex flex-col gap-3">
            <label className="flex flex-col gap-1">
              <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                {t("s1ProductNameLabel")}
              </span>
              <input
                type="text"
                data-testid="inco-product-input"
                value={productName}
                onChange={(e) => setProductName(e.target.value)}
                className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)]"
              />
            </label>

            <label className="flex flex-col gap-1">
              <div className="flex items-center justify-between gap-2">
                <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
                  {t("s1IngredientsLabel")}
                </span>
                <button
                  type="button"
                  data-testid="inco-reset-sample-button"
                  onClick={handleResetSample}
                  className="inline-flex min-h-[44px] cursor-pointer items-center gap-1 font-mono text-[11px] font-medium text-[var(--color-thermal-orange-text)] hover:underline sm:min-h-[24px]"
                >
                  <RotateCcw className="h-3 w-3" strokeWidth={1.75} />
                  {t("s1ResetSample", { lang: language.toUpperCase() })}
                </button>
              </div>
              <textarea
                data-testid="inco-ingredients-input"
                rows={4}
                value={ingredients}
                onChange={(e) => setIngredients(e.target.value)}
                className="rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] p-3 text-xs leading-relaxed text-[var(--text-primary)] focus:border-[var(--focus-ring)]"
              />
            </label>
          </div>

          {/* Live Allergen Emphasis Preview */}
          <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold">{t("s1DetectedPreviewTitle")}</span>
              <Badge
                data-testid="inco-allergen-count"
                variant={highlighted.detectedAllergens.length > 0 ? "amber" : "neutral"}
              >
                {t("s1DetectedCount", { count: highlighted.detectedAllergens.length })}
              </Badge>
            </div>

            <p
              data-testid="inco-highlighted-preview"
              className="min-h-20 text-xs leading-relaxed text-[var(--text-primary)]"
            >
              {highlighted.spans.length === 0 ? (
                <span className="text-[var(--text-muted)]">{t("s1NoAllergens")}</span>
              ) : (
                highlighted.spans.map((span, idx) =>
                  span.isAllergen ? (
                    <mark
                      key={`${idx}-${span.text}`}
                      data-testid="inco-allergen-mark"
                      className={emphasisMarkClass(emphasis)}
                    >
                      {span.text}
                    </mark>
                  ) : (
                    <span key={`${idx}-${span.text}`}>{span.text}</span>
                  ),
                )
              )}
            </p>

            {highlighted.detectedAllergens.length === 0 && (
              <p className="text-[11px] text-[var(--text-muted)]">{t("s1NoAllergens")}</p>
            )}
          </div>
        </div>

        {/* Action Row: #ir= Handoff */}
        <div className="flex flex-wrap items-center gap-3">
          <Button
            type="button"
            variant="primary"
            size="md"
            data-testid="inco-handoff-button"
            className="min-h-[44px] max-w-full whitespace-normal py-2 text-center leading-tight sm:min-h-[36px] sm:whitespace-nowrap"
            disabled={!result}
            onClick={() => void handleStudioHandoff()}
          >
            {t("s1OpenInStudio")}
            <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
          </Button>
          {handoffFallbackActive && (
            <span
              data-testid="inco-handoff-fallback"
              className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-1.5 text-xs text-[var(--color-amber-text)]"
            >
              {t("s1HandoffFallback")}
            </span>
          )}
        </div>
      </SurfaceCard>

      {/* Side-by-side 203 DPI vs 600 DPI Thermal Canvases */}
      <SurfaceCard elevation={1} className="flex flex-col gap-4">
        <div className="flex items-center gap-2">
          <Printer className="h-4 w-4 text-[var(--color-thermal-orange-text)]" strokeWidth={1.75} />
          <h3 className="text-sm font-semibold">{t("s1MultiDpiTitle")}</h3>
        </div>

        {renderError ? (
          <p role="alert" className="font-mono text-xs text-[var(--color-safety-red-text)]">
            {renderError}
          </p>
        ) : !result && isRendering ? (
          <p className="font-mono text-xs text-[var(--text-muted)]">{t("s1Rendering")}</p>
        ) : (
          <div className="grid gap-4 lg:grid-cols-2">
            {(result?.snapshots ?? []).map((snapshot) => {
              const barcode = snapshot.audit.barcodes[0] ?? null;
              return (
                <div
                  key={snapshot.dpi}
                  data-theme="dark"
                  data-testid={`inco-dpi-card-${snapshot.dpi}`}
                  className="flex flex-col gap-3 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#090a0b] p-3.5 text-[#f4f5f6]"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="font-mono text-xs font-semibold text-[#f4f5f6]">
                      {t("s1DpiCardTitle", { dpi: snapshot.dpi })}
                    </span>
                    <Badge variant={gradeBadgeVariant(snapshot.audit.iso_grade)}>
                      {t("s1IsoGrade", { grade: snapshot.audit.iso_grade })}
                    </Badge>
                  </div>

                  <div aria-hidden="true" className="zetik-ruler-h w-full opacity-75" />

                  <div className="flex min-h-44 items-center justify-center rounded-[var(--radius-inner)] border border-[#25282d] bg-[#121315] p-3">
                    {snapshot.preview ? (
                      <div className="zetik-crossfade max-w-full rounded-[var(--radius-control)] border border-[#363b42] bg-white p-1.5">
                        <ThermalCanvas
                          frame={snapshot.preview}
                          testId={`inco-canvas-${snapshot.dpi}`}
                          className="antigravity-canvas-paper block max-h-[220px] max-w-full"
                        />
                      </div>
                    ) : snapshot.audit.render_error ? (
                      <span className="font-mono text-xs text-[#f87171]">
                        {snapshot.audit.render_error}
                      </span>
                    ) : (
                      <span className="font-mono text-xs text-[#9ca3af]">
                        {t("s1Rendering")}
                      </span>
                    )}
                  </div>

                  <div className="grid grid-cols-2 gap-2 font-mono text-[11px] sm:grid-cols-4">
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("s1DotPitch")}
                      </span>
                      <span className="font-semibold text-[#f4f5f6]">
                        {(snapshot.audit.dot_pitch_nm / 1000).toFixed(1)} µm
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("s1ModuleDots")}
                      </span>
                      <span className="font-semibold text-[#f4f5f6]">
                        {barcode ? `${barcode.module_dots} dots` : "—"}
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("s1Jitter")}
                      </span>
                      <span className="font-semibold text-[#f4f5f6]">
                        {barcode ? `${(barcode.jitter_nm / 1000).toFixed(1)} µm` : "—"}
                      </span>
                    </div>
                    <div>
                      <span className="block text-[10px] uppercase text-[#9ca3af]">
                        {t("s1QuietZone")}
                      </span>
                      <span
                        className={`font-semibold ${
                          barcode?.quiet_zone_valid ? "text-[#34d399]" : "text-[#f87171]"
                        }`}
                      >
                        {barcode
                          ? barcode.quiet_zone_valid
                            ? t("s1QuietZoneOk")
                            : t("s1QuietZoneFail")
                          : "—"}
                      </span>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </SurfaceCard>
    </div>
  );
}
