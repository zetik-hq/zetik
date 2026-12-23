import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  ChevronDown,
  ChevronUp,
  Download,
  RotateCcw,
  ScanBarcode,
  SlidersHorizontal,
} from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import { CopyButton, copyTextToClipboard } from "../components/CopyButton.js";
import { RouteHero } from "../components/RouteHero.js";
import { PortalLink, usePortalRouter } from "../router.js";
import { TCO_DICTIONARY } from "../tco/i18n.js";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  SEASONAL_LOGISTICS_PRESET,
  TCO_DEFAULT_SEASONAL_MONTHS,
  TCO_MAX_ESCALATION_PERCENT,
  TCO_MAX_IT_MAINT_ANNUAL_EUR,
  TCO_MAX_PART11_ANNUAL_EUR,
  TCO_MAX_PER_PRINTER_ANNUAL_EUR,
  TCO_MAX_PRINTERS,
  TCO_MAX_SEASONAL_MONTHS,
  TCO_MAX_SEASONAL_PRINTERS,
  TCO_MAX_SITES,
  TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
  TCO_MIN_ESCALATION_PERCENT,
  TCO_MIN_EUR_ASSUMPTION,
  TCO_MIN_PRINTERS,
  TCO_MIN_SEASONAL_MONTHS,
  TCO_MIN_SEASONAL_PRINTERS,
  TCO_MIN_SITES,
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  calculateTco36Months,
  formatEuroCents,
  formatPercentBps,
  type CompetitorAssumptions,
  type ZetikTcoTierSelection,
} from "../tco/tco-model.js";
import {
  TCO_METHODOLOGY_BASES,
  TCO_METHODOLOGY_DATE,
  buildTcoMethodology,
  formatMonths,
  formatWholePercent,
  zetikTierLabel,
  type TcoMethodologyBasis,
} from "../tco/tco-methodology.js";
import { generateTcoBudgetPdf } from "../tco/tco-pdf.js";
import {
  buildTcoShareUrl,
  hasCustomTcoAssumptions,
  mergeTcoShareSearch,
  parseTcoShareSearch,
  serializeTcoShareSearch,
} from "../tco/tco-share-url.js";
import type { PortalPageProps } from "./types.js";

function parseBoundedEuroToCents(raw: string, maxEur: number): number {
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed) || parsed <= TCO_MIN_EUR_ASSUMPTION) {
    return TCO_MIN_EUR_ASSUMPTION * 100;
  }
  return Math.min(maxEur, parsed) * 100;
}

function parseBoundedIntInput(raw: string, min: number, max: number, fallback: number): number {
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed)) {
    return fallback;
  }
  return Math.min(max, Math.max(min, parsed));
}

const TCO_PRESETS = [
  { testId: "tco-preset-scenario-a", labelKey: "presetSingleSite", preset: SCENARIO_A_PRESET },
  { testId: "tco-preset-seasonal", labelKey: "presetSeasonal", preset: SEASONAL_LOGISTICS_PRESET },
  { testId: "tco-preset-scenario-b", labelKey: "presetRegulated", preset: SCENARIO_B_PRESET },
] as const;

const METHODOLOGY_GROUP_KEYS = {
  list_price: "methodGroupListPrice",
  assumption: "methodGroupAssumption",
  rule: "methodGroupRule",
} as const satisfies Record<TcoMethodologyBasis, string>;

/**
 * 36-Month TCO & ROI Simulator (`/tco`, `/fr/tco`).
 * Pure integer euro-cent financial model with horizontal comparison bars, three
 * neutral fleet presets, editable assumptions, a dated methodology disclosure,
 * shareable query-parameter URLs, and client-side PDF export.
 */
export function TcoPage({ referenceDate, onDownloadFile }: PortalPageProps) {
  const { locale, t } = useI18n(TCO_DICTIONARY);
  const { location, navigate } = usePortalRouter();

  const [initialState] = useState(() => parseTcoShareSearch(location.search));

  const [sites, setSites] = useState<number>(initialState.sites);
  const [printers, setPrinters] = useState<number>(initialState.printers);
  const [seasonalPrinters, setSeasonalPrinters] = useState<number>(initialState.seasonalPrinters);
  const [seasonalMonths, setSeasonalMonths] = useState<number>(initialState.seasonalMonths);
  const [hasDedicatedWindowsSql, setHasDedicatedWindowsSql] = useState<boolean>(
    initialState.hasDedicatedWindowsSql,
  );
  const [requiresPart11, setRequiresPart11] = useState<boolean>(initialState.requiresPart11);
  const [tierOverride, setTierOverride] = useState<ZetikTcoTierSelection>(
    initialState.tierOverride,
  );
  const [annualBillingDiscount, setAnnualBillingDiscount] = useState<boolean>(
    initialState.annualBillingDiscount,
  );
  const [assumptionsOpen, setAssumptionsOpen] = useState<boolean>(() =>
    hasCustomTcoAssumptions(initialState.assumptions),
  );
  const [assumptions, setAssumptions] = useState<CompetitorAssumptions>(initialState.assumptions);
  const [isGeneratingPdf, setIsGeneratingPdf] = useState<boolean>(false);
  const [pdfError, setPdfError] = useState<string | null>(null);
  const [linkCopied, setLinkCopied] = useState<boolean>(false);
  const [copyLinkError, setCopyLinkError] = useState<boolean>(false);

  const hasUserEditedRef = useRef<boolean>(false);
  const lastWrittenSearchRef = useRef<string>(location.search);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const resetCopyFeedback = () => {
    if (copyTimerRef.current !== null) {
      clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    setLinkCopied(false);
    setCopyLinkError(false);
  };

  const markEdited = () => {
    hasUserEditedRef.current = true;
    resetCopyFeedback();
  };

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const result = useMemo(
    () =>
      calculateTco36Months({
        sites,
        printers,
        seasonalPrinters,
        seasonalMonths,
        hasDedicatedWindowsSql,
        requiresPart11,
        tierOverride,
        annualBillingDiscount,
        assumptions,
        referenceDate,
      }),
    [
      sites,
      printers,
      seasonalPrinters,
      seasonalMonths,
      hasDedicatedWindowsSql,
      requiresPart11,
      tierOverride,
      annualBillingDiscount,
      assumptions,
      referenceDate,
    ],
  );

  const canonicalShareState = useMemo(
    () => ({
      sites: result.input.sites,
      printers: result.input.printers,
      seasonalPrinters: result.input.seasonalPrinters,
      seasonalMonths: result.input.seasonalMonths,
      hasDedicatedWindowsSql: result.input.hasDedicatedWindowsSql,
      requiresPart11: result.input.requiresPart11,
      tierOverride: result.input.tierOverride,
      annualBillingDiscount: result.input.annualBillingDiscount,
      assumptions: result.assumptions,
    }),
    [result],
  );
  const canonicalSearchKey = useMemo(
    () => serializeTcoShareSearch(canonicalShareState),
    [canonicalShareState],
  );

  // Restore state when browser navigation (Back/Forward or link) changes `location.search`.
  useEffect(() => {
    if (location.search === lastWrittenSearchRef.current) {
      return;
    }
    lastWrittenSearchRef.current = location.search;
    hasUserEditedRef.current = false;
    const parsed = parseTcoShareSearch(location.search);
    setSites(parsed.sites);
    setPrinters(parsed.printers);
    setSeasonalPrinters(parsed.seasonalPrinters);
    setSeasonalMonths(parsed.seasonalMonths);
    setHasDedicatedWindowsSql(parsed.hasDedicatedWindowsSql);
    setRequiresPart11(parsed.requiresPart11);
    setTierOverride(parsed.tierOverride);
    setAnnualBillingDiscount(parsed.annualBillingDiscount);
    setAssumptions(parsed.assumptions);
    if (hasCustomTcoAssumptions(parsed.assumptions)) {
      setAssumptionsOpen(true);
    }
    resetCopyFeedback();
  }, [location.search]);

  // Replace history state cleanly when user edits any TCO input (zero extra history entries).
  useEffect(() => {
    if (!hasUserEditedRef.current) {
      return;
    }
    const nextSearch = mergeTcoShareSearch(lastWrittenSearchRef.current, canonicalShareState);
    if (nextSearch === lastWrittenSearchRef.current) {
      return;
    }
    lastWrittenSearchRef.current = nextSearch;
    const currentHash = typeof window !== "undefined" ? window.location.hash : "";
    navigate(location.route, {
      search: nextSearch,
      hash: currentHash,
      replace: true,
      skipHashScroll: true,
    });
  }, [canonicalSearchKey, canonicalShareState, location.route, navigate]);

  const annualDiscountPercent = formatWholePercent(ZETIK_ANNUAL_DISCOUNT_PERCENT, locale);
  const methodology = buildTcoMethodology(locale, {
    assumptions: result.assumptions,
    surge: result.input,
  });

  const applyPreset = (preset: typeof SCENARIO_A_PRESET) => {
    markEdited();
    setSites(preset.sites);
    setPrinters(preset.printers);
    setSeasonalPrinters(preset.seasonalPrinters ?? TCO_MIN_SEASONAL_PRINTERS);
    setSeasonalMonths(preset.seasonalMonths ?? TCO_DEFAULT_SEASONAL_MONTHS);
    setHasDedicatedWindowsSql(preset.hasDedicatedWindowsSql);
    setRequiresPart11(preset.requiresPart11);
    setTierOverride("auto");
    setAnnualBillingDiscount(false);
  };

  const handleCopyShareLink = async () => {
    resetCopyFeedback();
    const origin = typeof window !== "undefined" ? window.location.origin : "";
    const shareUrl = buildTcoShareUrl(origin, locale, canonicalShareState);
    const copied = await copyTextToClipboard(shareUrl);
    if (!copied) {
      setCopyLinkError(true);
      return;
    }
    setLinkCopied(true);
    copyTimerRef.current = setTimeout(() => {
      setLinkCopied(false);
      copyTimerRef.current = null;
    }, 2_000);
  };

  const handleDownloadPdf = async () => {
    setIsGeneratingPdf(true);
    setPdfError(null);
    try {
      const pdfBytes = await generateTcoBudgetPdf(result, locale);
      const copyBuffer = new Uint8Array(pdfBytes.byteLength);
      copyBuffer.set(pdfBytes);
      const blob = new Blob([copyBuffer], { type: "application/pdf" });
      const fileName = `zetik-tco-budget-summary-${result.referenceDate}-${locale}.pdf`;
      onDownloadFile(fileName, blob);
    } catch (error: unknown) {
      setPdfError(error instanceof Error ? error.message : String(error));
    } finally {
      setIsGeneratingPdf(false);
    }
  };

  const [y1, y2, y3] = result.competitorSoftwareYearlyCents;
  const maxBarCents = Math.max(result.competitorTotal36mCents, result.zetikTotal36mCents, 1);
  const legacyBarPct = Math.round((result.competitorTotal36mCents / maxBarCents) * 100);
  const zetikBarPct = Math.round((result.zetikTotal36mCents / maxBarCents) * 100);

  return (
    <div data-testid="tco-page" className="flex flex-col gap-5">
      <RouteHero
        testId="tco-hero"
        eyebrow={t("eyebrow")}
        title={t("title")}
        subtitle={t("subtitle")}
        meta={
          <span className="font-mono text-xs text-[var(--text-muted)]">{result.referenceDate}</span>
        }
      >
        <div
          role="group"
          aria-labelledby="tco-presets-label"
          className="flex w-full flex-wrap items-center justify-center gap-2"
        >
          <span
            id="tco-presets-label"
            className="mr-1 font-mono text-[11px] font-semibold uppercase text-[var(--text-muted)]"
          >
            {t("presetsLabel")}
          </span>
          {TCO_PRESETS.map(({ testId, labelKey, preset }) => (
            <button
              key={testId}
              type="button"
              data-testid={testId}
              onClick={() => applyPreset(preset)}
              className="zetik-transition-fast zetik-press min-h-[44px] max-w-full cursor-pointer rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3.5 py-2 text-center text-xs font-medium leading-tight text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[34px] sm:py-1.5"
            >
              {t(labelKey, {
                sites: preset.sites,
                printers: preset.printers,
                seasonal: preset.seasonalPrinters ?? 0,
                months: preset.seasonalMonths ?? TCO_DEFAULT_SEASONAL_MONTHS,
              })}
            </button>
          ))}
        </div>
      </RouteHero>

      <div className="grid gap-5 lg:grid-cols-[minmax(0,400px)_minmax(0,1fr)]">
        {/* Left Column: Fleet Parameters + Collapsible Assumptions Drawer */}
        <div className="flex min-w-0 flex-col gap-4">
          <SurfaceCard elevation={1} className="flex min-w-0 flex-col gap-4">
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("inputsTitle")}
            </h2>

            {/* Slider 1: Sites (1..50) */}
            <label className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className="font-medium text-[var(--text-primary)]">{t("sitesLabel")}</span>
                <span
                  data-testid="tco-sites-value"
                  className="font-mono font-semibold text-[var(--color-thermal-orange-text)]"
                >
                  {result.input.sites}
                </span>
              </div>
              <input
                type="range"
                data-testid="tco-sites-slider"
                min={TCO_MIN_SITES}
                max={TCO_MAX_SITES}
                step={1}
                value={sites}
                onChange={(e) => {
                  markEdited();
                  setSites(
                    parseBoundedIntInput(
                      e.target.value,
                      TCO_MIN_SITES,
                      TCO_MAX_SITES,
                      SCENARIO_A_PRESET.sites,
                    ),
                  );
                }}
                className="min-h-[32px] w-full cursor-pointer accent-[var(--color-thermal-orange)]"
              />
            </label>

            {/* Slider 2: Printers (1..500) */}
            <label className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className="font-medium text-[var(--text-primary)]">{t("printersLabel")}</span>
                <span
                  data-testid="tco-printers-value"
                  className="font-mono font-semibold text-[var(--color-thermal-orange-text)]"
                >
                  {result.input.printers}
                </span>
              </div>
              <input
                type="range"
                data-testid="tco-printers-slider"
                min={TCO_MIN_PRINTERS}
                max={TCO_MAX_PRINTERS}
                step={1}
                value={printers}
                onChange={(e) => {
                  markEdited();
                  setPrinters(
                    parseBoundedIntInput(
                      e.target.value,
                      TCO_MIN_PRINTERS,
                      TCO_MAX_PRINTERS,
                      SCENARIO_A_PRESET.printers,
                    ),
                  );
                }}
                className="min-h-[32px] w-full cursor-pointer accent-[var(--color-thermal-orange)]"
              />
            </label>

            {/* Seasonal surge: extra printers (0..500), then the length of the peak (1..12 months) */}
            <div className="flex flex-col gap-1.5">
              <label className="flex flex-col gap-1.5">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-medium text-[var(--text-primary)]">
                    {t("seasonalPrintersLabel")}
                  </span>
                  <span
                    data-testid="tco-seasonal-printers-value"
                    className="font-mono font-semibold text-[var(--color-thermal-orange-text)]"
                  >
                    {result.input.seasonalPrinters}
                  </span>
                </div>
                <input
                  type="range"
                  data-testid="tco-seasonal-printers-slider"
                  aria-describedby="tco-seasonal-help"
                  min={TCO_MIN_SEASONAL_PRINTERS}
                  max={TCO_MAX_SEASONAL_PRINTERS}
                  step={1}
                  value={seasonalPrinters}
                  onChange={(e) => {
                    markEdited();
                    setSeasonalPrinters(
                      parseBoundedIntInput(
                        e.target.value,
                        TCO_MIN_SEASONAL_PRINTERS,
                        TCO_MAX_SEASONAL_PRINTERS,
                        TCO_MIN_SEASONAL_PRINTERS,
                      ),
                    );
                  }}
                  className="min-h-[32px] w-full cursor-pointer accent-[var(--color-thermal-orange)]"
                />
              </label>
              <span id="tco-seasonal-help" className="text-[11px] text-[var(--text-muted)]">
                {t("seasonalHelp")}
              </span>
            </div>

            {result.input.seasonalPrinters > 0 && (
              <label className="flex flex-col gap-1.5">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-medium text-[var(--text-primary)]">
                    {t("seasonalMonthsLabel")}
                  </span>
                  <span
                    data-testid="tco-seasonal-months-value"
                    className="font-mono font-semibold text-[var(--color-thermal-orange-text)]"
                  >
                    {formatMonths(result.input.seasonalMonths, locale)}
                  </span>
                </div>
                <input
                  type="range"
                  data-testid="tco-seasonal-months-slider"
                  aria-valuetext={formatMonths(result.input.seasonalMonths, locale)}
                  min={TCO_MIN_SEASONAL_MONTHS}
                  max={TCO_MAX_SEASONAL_MONTHS}
                  step={1}
                  value={seasonalMonths}
                  onChange={(e) => {
                    markEdited();
                    setSeasonalMonths(
                      parseBoundedIntInput(
                        e.target.value,
                        TCO_MIN_SEASONAL_MONTHS,
                        TCO_MAX_SEASONAL_MONTHS,
                        TCO_DEFAULT_SEASONAL_MONTHS,
                      ),
                    );
                  }}
                  className="min-h-[32px] w-full cursor-pointer accent-[var(--color-thermal-orange)]"
                />
              </label>
            )}

            {/* Toggle 3: Dedicated Windows Server / SQL */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <input
                type="checkbox"
                data-testid="tco-windows-sql-toggle"
                checked={hasDedicatedWindowsSql}
                onChange={(e) => {
                  markEdited();
                  setHasDedicatedWindowsSql(e.target.checked);
                }}
                className="mt-0.5 h-4 w-4 shrink-0 accent-[var(--color-thermal-orange)]"
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("windowsSqlLabel")}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("windowsSqlHelp")}
                </span>
              </span>
            </label>

            {/* Toggle 4: FDA 21 CFR Part 11 */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <input
                type="checkbox"
                data-testid="tco-part11-toggle"
                checked={requiresPart11}
                onChange={(e) => {
                  markEdited();
                  setRequiresPart11(e.target.checked);
                }}
                className="mt-0.5 h-4 w-4 shrink-0 accent-[var(--color-thermal-orange)]"
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("part11Label")}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">{t("part11Help")}</span>
              </span>
            </label>

            {/* Tier Selector */}
            <label className="flex flex-col gap-1.5">
              <span className="text-xs font-semibold text-[var(--text-primary)]">
                {t("tierLabel")}
              </span>
              <select
                data-testid="tco-tier-select"
                value={tierOverride}
                onChange={(e) => {
                  markEdited();
                  setTierOverride(e.target.value as ZetikTcoTierSelection);
                }}
                className="h-10 w-full min-w-0 max-w-full rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)] sm:h-9"
              >
                <option value="auto">
                  {t("tierAuto", { tier: zetikTierLabel(result.autoSelectedTier, locale) })}
                </option>
                <option value="pro">{zetikTierLabel("pro", locale)}</option>
                <option value="enterprise_490">{zetikTierLabel("enterprise_490", locale)}</option>
                <option value="enterprise_590">{zetikTierLabel("enterprise_590", locale)}</option>
                <option value="enterprise_890">{zetikTierLabel("enterprise_890", locale)}</option>
              </select>
            </label>

            {/* Optional 15% Annual Billing Discount */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <input
                type="checkbox"
                data-testid="tco-annual-discount-toggle"
                checked={annualBillingDiscount}
                onChange={(e) => {
                  markEdited();
                  setAnnualBillingDiscount(e.target.checked);
                }}
                className="mt-0.5 h-4 w-4 shrink-0 accent-[var(--color-thermal-orange)]"
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("annualDiscountLabel", { percent: annualDiscountPercent })}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("annualDiscountHelp", { percent: annualDiscountPercent })}
                </span>
              </span>
            </label>
          </SurfaceCard>

          {/* Collapsed-by-Default Editable Legacy Suite Assumptions Drawer */}
          <SurfaceCard elevation={1} className="flex flex-col gap-3">
            <button
              type="button"
              data-testid="tco-assumptions-toggle"
              aria-expanded={assumptionsOpen}
              onClick={() => setAssumptionsOpen((open) => !open)}
              className="flex min-h-[44px] w-full cursor-pointer items-center justify-between gap-2 text-left text-xs font-semibold text-[var(--text-primary)] sm:min-h-[28px]"
            >
              <span className="flex items-center gap-2">
                <SlidersHorizontal
                  aria-hidden="true"
                  className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                />
                {t("assumptionsToggle")}
              </span>
              {assumptionsOpen ? (
                <ChevronUp aria-hidden="true" className="h-4 w-4 text-[var(--text-muted)]" />
              ) : (
                <ChevronDown aria-hidden="true" className="h-4 w-4 text-[var(--text-muted)]" />
              )}
            </button>

            {assumptionsOpen && (
              <div data-testid="tco-assumptions-drawer" className="flex flex-col gap-3 pt-2">
                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionPerPrinter")}
                  </span>
                  <input
                    type="number"
                    min={TCO_MIN_EUR_ASSUMPTION}
                    max={TCO_MAX_PER_PRINTER_ANNUAL_EUR}
                    step={10}
                    data-testid="tco-assumption-per-printer"
                    value={Math.trunc(assumptions.perPrinterAnnualLicenseCents / 100)}
                    onChange={(e) => {
                      markEdited();
                      setAssumptions((prev) => ({
                        ...prev,
                        perPrinterAnnualLicenseCents: parseBoundedEuroToCents(
                          e.target.value,
                          TCO_MAX_PER_PRINTER_ANNUAL_EUR,
                        ),
                      }));
                    }}
                    className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionEscalation")}
                  </span>
                  <input
                    type="number"
                    min={TCO_MIN_ESCALATION_PERCENT}
                    max={TCO_MAX_ESCALATION_PERCENT}
                    step={1}
                    data-testid="tco-assumption-escalation"
                    value={assumptions.annualEscalationPercent}
                    onChange={(e) => {
                      markEdited();
                      setAssumptions((prev) => ({
                        ...prev,
                        annualEscalationPercent: parseBoundedIntInput(
                          e.target.value,
                          TCO_MIN_ESCALATION_PERCENT,
                          TCO_MAX_ESCALATION_PERCENT,
                          0,
                        ),
                      }));
                    }}
                    className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionWinSql")}
                  </span>
                  <input
                    type="number"
                    min={TCO_MIN_EUR_ASSUMPTION}
                    max={TCO_MAX_WIN_SQL_PER_SITE_36M_EUR}
                    step={100}
                    data-testid="tco-assumption-winsql"
                    value={Math.trunc(assumptions.windowsSqlInfraPerSite36mCents / 100)}
                    onChange={(e) => {
                      markEdited();
                      setAssumptions((prev) => ({
                        ...prev,
                        windowsSqlInfraPerSite36mCents: parseBoundedEuroToCents(
                          e.target.value,
                          TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
                        ),
                      }));
                    }}
                    className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionItMaint")}
                  </span>
                  <input
                    type="number"
                    min={TCO_MIN_EUR_ASSUMPTION}
                    max={TCO_MAX_IT_MAINT_ANNUAL_EUR}
                    step={100}
                    data-testid="tco-assumption-it-maint"
                    value={Math.trunc(assumptions.annualItMaintenancePerSiteCents / 100)}
                    onChange={(e) => {
                      markEdited();
                      setAssumptions((prev) => ({
                        ...prev,
                        annualItMaintenancePerSiteCents: parseBoundedEuroToCents(
                          e.target.value,
                          TCO_MAX_IT_MAINT_ANNUAL_EUR,
                        ),
                      }));
                    }}
                    className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionPart11")}
                  </span>
                  <input
                    type="number"
                    min={TCO_MIN_EUR_ASSUMPTION}
                    max={TCO_MAX_PART11_ANNUAL_EUR}
                    step={100}
                    data-testid="tco-assumption-part11"
                    value={Math.trunc(assumptions.part11GovernanceAnnualPerSiteCents / 100)}
                    onChange={(e) => {
                      markEdited();
                      setAssumptions((prev) => ({
                        ...prev,
                        part11GovernanceAnnualPerSiteCents: parseBoundedEuroToCents(
                          e.target.value,
                          TCO_MAX_PART11_ANNUAL_EUR,
                        ),
                      }));
                    }}
                    className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs text-[var(--text-primary)]"
                  />
                </label>

                <button
                  type="button"
                  data-testid="tco-assumptions-reset"
                  onClick={() => {
                    markEdited();
                    setAssumptions({ ...DEFAULT_COMPETITOR_ASSUMPTIONS });
                  }}
                  className="inline-flex min-h-[44px] w-fit cursor-pointer items-center gap-1.5 text-xs font-medium text-[var(--text-secondary)] hover:text-[var(--color-thermal-orange-text)] sm:min-h-[28px]"
                >
                  <RotateCcw aria-hidden="true" className="h-3.5 w-3.5" />
                  {t("assumptionsReset")}
                </button>
              </div>
            )}
          </SurfaceCard>
        </div>

        {/* Right Column: Net Savings Highlight + Horizontal Comparison Bars + Export */}
        <SurfaceCard elevation={1} className="flex min-w-0 flex-col gap-5">
          {/* Net Savings Card */}
          <div className="flex min-w-0 flex-col gap-2 rounded-[var(--radius-inner)] border border-[#10b981]/35 bg-[#10b981]/8 p-5">
            <span className="font-mono text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              {t("summaryNetSavingsLabel")}
            </span>
            <div className="flex flex-wrap items-baseline gap-3">
              <span
                data-testid="tco-net-savings"
                className={`font-mono text-3xl font-bold tracking-tight sm:text-4xl ${
                  result.netSavings36mCents >= 0
                    ? "text-[var(--color-optical-text)]"
                    : "text-[var(--color-safety-red-text)]"
                }`}
              >
                {formatEuroCents(result.netSavings36mCents, locale)}
              </span>
              <Badge
                data-testid="tco-savings-percent"
                variant={result.netSavings36mCents >= 0 ? "optical" : "safety"}
              >
                {formatPercentBps(result.savingsPercentBps, locale)}
              </Badge>
            </div>
            <p data-testid="tco-savings-note" className="text-xs text-[var(--text-secondary)]">
              {t("summaryAssumptionsNote")}
            </p>
            <div className="mt-1 flex flex-wrap gap-2">
              <Badge variant="neutral" className="max-w-full whitespace-normal text-left">
                {t("summaryAnnualAvg", {
                  amount: formatEuroCents(result.annualAverageSavingsCents, locale),
                })}
              </Badge>
              <Badge variant="neutral">{t("badgeUnlimitedPrinters")}</Badge>
              <Badge variant="neutral">{t("badgeZeroWindows")}</Badge>
            </div>
          </div>

          {/* Horizontal Comparison Bars */}
          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-4">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("summaryLegacyLabel")}
                </span>
                <span
                  data-testid="tco-legacy-total"
                  className="font-mono text-lg font-bold text-[var(--text-primary)]"
                >
                  {formatEuroCents(result.competitorTotal36mCents, locale)}
                </span>
              </div>
              <div
                aria-hidden="true"
                className="h-3 w-full overflow-hidden rounded-full bg-[var(--surface-2)]"
              >
                <div
                  data-testid="tco-bar-legacy"
                  className="zetik-transition-slow h-full rounded-full bg-[#dc2626] dark:bg-[#ef4444]"
                  style={{ width: `${legacyBarPct}%` }}
                />
              </div>
              <span className="font-mono text-[11px] text-[var(--text-muted)]">
                {result.input.printers} ×{" "}
                {formatEuroCents(result.assumptions.perPrinterAnnualLicenseCents, locale)}
                {result.input.seasonalPrinters > 0 &&
                  ` + ${result.input.seasonalPrinters} × ${formatMonths(result.input.seasonalMonths, locale)}`}
              </span>
            </div>

            <div className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-4">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("summaryZetikLabel")}
                </span>
                <span
                  data-testid="tco-zetik-total"
                  className="font-mono text-lg font-bold text-[var(--color-thermal-orange-text)]"
                >
                  {formatEuroCents(result.zetikTotal36mCents, locale)}
                </span>
              </div>
              <div
                aria-hidden="true"
                className="h-3 w-full overflow-hidden rounded-full bg-[var(--surface-2)]"
              >
                <div
                  data-testid="tco-bar-zetik"
                  className="zetik-transition-slow h-full rounded-full bg-[var(--color-thermal-orange)]"
                  style={{ width: `${zetikBarPct}%` }}
                />
              </div>
              <span data-testid="tco-selected-tier" className="font-mono text-[11px] text-[var(--text-muted)]">
                {t("summaryEffectiveRate", {
                  rate: formatEuroCents(result.zetikEffectiveMonthlyPerSiteCents, locale),
                })}
              </span>
            </div>
          </div>

          {/* Primary Action Row */}
          <div className="mt-auto flex flex-wrap items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-4">
            <div className="flex flex-col gap-1">
              <Button
                type="button"
                variant="primary"
                size="md"
                className="zetik-transition-fast zetik-press min-h-[44px] w-full max-w-full whitespace-normal py-2 text-center leading-tight sm:w-auto sm:whitespace-nowrap"
                disabled={isGeneratingPdf}
                data-testid="tco-download-pdf-button"
                onClick={() => void handleDownloadPdf()}
              >
                <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
                {isGeneratingPdf ? t("downloadingPdf") : t("downloadPdfButton")}
              </Button>
              <span className="text-[11px] text-[var(--text-muted)]">{t("pdfHint")}</span>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <CopyButton
                testId="tco-copy-link-button"
                copied={linkCopied}
                label={t("copyLinkButton")}
                copiedLabel={t("copyLinkCopied")}
                onCopy={() => void handleCopyShareLink()}
                size="md"
                touchTarget="always"
              />
              <span
                data-testid="tco-copy-link-status"
                role="status"
                aria-live="polite"
                className="sr-only"
              >
                {linkCopied ? t("copyLinkCopied") : ""}
              </span>

              <PortalLink
                to="pricing"
                data-testid="tco-link-pricing"
                className="zetik-transition-fast inline-flex min-h-[44px] items-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                {t("ctaPricing")}
                <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" />
              </PortalLink>
            </div>
          </div>

          {copyLinkError && (
            <p
              role="alert"
              data-testid="tco-copy-link-error"
              className="font-mono text-xs text-[var(--color-safety-red-text)]"
            >
              {t("copyLinkError")}
            </p>
          )}

          {pdfError && (
            <p role="alert" className="font-mono text-xs text-[var(--color-safety-red-text)]">
              {t("pdfErrorPrefix")}: {pdfError}
            </p>
          )}
        </SurfaceCard>
      </div>

      {/* Full-Width 36-Month Cost Breakdown Table (plain matte surface, zero drafting grid) */}
      <SurfaceCard elevation={1} data-testid="tco-breakdown-card" className="flex flex-col gap-3">
        <h2 className="text-sm font-semibold text-[var(--text-primary)]">{t("tableTitle")}</h2>
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                <th className="py-2.5 pr-3 font-semibold">{t("colItem")}</th>
                <th className="py-2.5 pr-3 font-semibold">{t("colLegacy")}</th>
                <th className="py-2.5 font-semibold">{t("colZetik")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              <tr>
                <td className="py-3 pr-3">
                  <div className="font-medium text-[var(--text-primary)]">{t("rowSoftware")}</div>
                  <div className="font-mono text-[11px] text-[var(--text-muted)]">
                    {t("rowSoftwareSub", {
                      y1: formatEuroCents(y1, locale),
                      y2: formatEuroCents(y2, locale),
                      y3: formatEuroCents(y3, locale),
                    })}
                  </div>
                </td>
                <td className="py-3 pr-3 font-mono text-[var(--color-safety-red-text)]">
                  {formatEuroCents(result.competitorSoftware36mCents, locale)}
                </td>
                <td className="py-3 font-mono font-semibold text-[var(--color-optical-text)]">
                  {formatEuroCents(result.zetikTotal36mCents, locale)}
                </td>
              </tr>
              <tr>
                <td className="py-3 pr-3 font-medium text-[var(--text-primary)]">
                  {t("rowSeasonal")}
                </td>
                <td
                  data-testid="tco-seasonal-legacy"
                  className="py-3 pr-3 font-mono text-[var(--text-secondary)]"
                >
                  {formatEuroCents(result.competitorSeasonalYearlyCents, locale)}
                </td>
                <td className="py-3 font-mono font-semibold text-[var(--color-optical-text)]">
                  {t("rowSeasonalZetik")}
                </td>
              </tr>
              <tr>
                <td className="py-3 pr-3 font-medium text-[var(--text-primary)]">
                  {t("rowWinSql")}
                </td>
                <td className="py-3 pr-3 font-mono text-[var(--text-secondary)]">
                  {formatEuroCents(result.competitorWindowsSql36mCents, locale)}
                </td>
                <td className="py-3 font-mono font-semibold text-[var(--color-optical-text)]">
                  {formatEuroCents(0, locale)}
                </td>
              </tr>
              <tr>
                <td className="py-3 pr-3 font-medium text-[var(--text-primary)]">
                  {t("rowItMaint")}
                </td>
                <td className="py-3 pr-3 font-mono text-[var(--text-secondary)]">
                  {formatEuroCents(result.competitorItMaintenance36mCents, locale)}
                </td>
                <td className="py-3 font-mono font-semibold text-[var(--color-optical-text)]">
                  {formatEuroCents(0, locale)}
                </td>
              </tr>
              <tr className="border-t-2 border-[var(--border-strong)] bg-[var(--surface-0)] font-semibold">
                <td className="py-3 pr-3 text-[var(--text-primary)]">{t("rowTotal")}</td>
                <td className="py-3 pr-3 font-mono text-[var(--text-primary)]">
                  {formatEuroCents(result.competitorTotal36mCents, locale)}
                </td>
                <td className="py-3 font-mono text-[var(--color-thermal-orange-text)]">
                  {formatEuroCents(result.zetikTotal36mCents, locale)}
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </SurfaceCard>

      {/* Dated Methodology & Assumptions Disclosure (same entries as the PDF export) */}
      <SurfaceCard
        elevation={1}
        data-testid="tco-methodology"
        role="region"
        aria-labelledby="tco-methodology-title"
        className="flex flex-col gap-5"
      >
        <div className="flex flex-col gap-1.5">
          <h2
            id="tco-methodology-title"
            className="text-sm font-semibold text-[var(--text-primary)]"
          >
            {t("methodTitle")}
          </h2>
          <p className="font-mono text-[11px] text-[var(--text-muted)]">
            {t("methodDateLabel")}{" "}
            <time dateTime={TCO_METHODOLOGY_DATE}>{TCO_METHODOLOGY_DATE}</time>
          </p>
          <p className="max-w-3xl text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("methodIntro")}
          </p>
        </div>

        {TCO_METHODOLOGY_BASES.map((basis) => (
          <div key={basis} className="flex flex-col gap-2">
            <h3 className="text-xs font-semibold text-[var(--text-primary)]">
              {t(METHODOLOGY_GROUP_KEYS[basis])}
            </h3>
            <dl className="divide-y divide-[var(--border-subtle)] border-y border-[var(--border-subtle)]">
              {methodology
                .filter((entry) => entry.basis === basis)
                .map((entry) => (
                  <div
                    key={entry.id}
                    data-testid={`tco-method-${entry.id}`}
                    className="grid gap-x-5 gap-y-1 py-3 text-xs md:grid-cols-[minmax(0,2fr)_minmax(0,1fr)_minmax(0,3fr)]"
                  >
                    <dt className="font-medium text-[var(--text-primary)]">{entry.label}</dt>
                    <dd className="font-mono font-semibold text-[var(--text-primary)]">
                      {entry.value}
                      {entry.valueInUse !== null && (
                        <span className="block text-[var(--color-thermal-orange-text)]">
                          {t("methodInUse", { value: entry.valueInUse })}
                        </span>
                      )}
                    </dd>
                    <dd className="leading-relaxed text-[var(--text-secondary)]">{entry.detail}</dd>
                  </div>
                ))}
            </dl>
          </div>
        ))}
      </SurfaceCard>

      {/* Bottom Shadow Mode / Checker CTA */}
      <section className="flex flex-wrap items-center justify-between gap-4 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] border-l-2 border-l-[var(--color-thermal-orange)] bg-[var(--surface-1)] px-5 py-4">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            {t("shadowCtaTitle")}
          </h2>
          <p className="text-xs text-[var(--text-secondary)]">{t("shadowCtaBody")}</p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <PortalLink
            to="checker"
            className="zetik-transition-fast zetik-press inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
          >
            <ScanBarcode aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("shadowCtaChecker")}
          </PortalLink>

          <PortalLink
            to="downloads"
            className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
          >
            <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("shadowCtaDownloads")}
          </PortalLink>
        </div>
      </section>
    </div>
  );
}
