import { useMemo, useState } from "react";
import {
  ArrowRight,
  ChevronDown,
  ChevronUp,
  Download,
  RotateCcw,
  SlidersHorizontal,
} from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import { PortalLink } from "../router.js";
import { TCO_DICTIONARY } from "../tco/i18n.js";
import {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  TCO_MAX_ESCALATION_PERCENT,
  TCO_MAX_PRINTERS,
  TCO_MAX_SITES,
  TCO_MIN_ESCALATION_PERCENT,
  TCO_MIN_PRINTERS,
  TCO_MIN_SITES,
  calculateTco36Months,
  formatEuroCents,
  formatPercentBps,
  type CompetitorAssumptions,
  type ZetikTcoTier,
  type ZetikTcoTierSelection,
} from "../tco/tco-model.js";
import { generateTcoBudgetPdf } from "../tco/tco-pdf.js";
import type { PortalPageProps } from "./types.js";

function parseNonNegativeEuroToCents(raw: string): number {
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed) || parsed < 0) {
    return 0;
  }
  return parsed * 100;
}

/**
 * 36-Month TCO & ROI Simulator (`/tco`, `/fr/tco`).
 * Pure integer euro-cent financial model with editable PRD 09 competitor assumptions
 * and 100% client-side lazy-loaded `pdf-lib` Budget Executive Summary PDF export.
 */
export function TcoPage({ referenceDate, onDownloadFile }: PortalPageProps) {
  const { locale, t } = useI18n(TCO_DICTIONARY);

  const [sites, setSites] = useState<number>(SCENARIO_A_PRESET.sites);
  const [printers, setPrinters] = useState<number>(SCENARIO_A_PRESET.printers);
  const [hasDedicatedWindowsSql, setHasDedicatedWindowsSql] = useState<boolean>(
    SCENARIO_A_PRESET.hasDedicatedWindowsSql,
  );
  const [requiresPart11, setRequiresPart11] = useState<boolean>(SCENARIO_A_PRESET.requiresPart11);
  const [tierOverride, setTierOverride] = useState<ZetikTcoTierSelection>("auto");
  const [annualBillingDiscount, setAnnualBillingDiscount] = useState<boolean>(false);
  const [assumptionsOpen, setAssumptionsOpen] = useState<boolean>(false);
  const [assumptions, setAssumptions] = useState<CompetitorAssumptions>({
    ...DEFAULT_COMPETITOR_ASSUMPTIONS,
  });
  const [isGeneratingPdf, setIsGeneratingPdf] = useState<boolean>(false);
  const [pdfError, setPdfError] = useState<string | null>(null);

  const result = useMemo(
    () =>
      calculateTco36Months({
        sites,
        printers,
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
      hasDedicatedWindowsSql,
      requiresPart11,
      tierOverride,
      annualBillingDiscount,
      assumptions,
      referenceDate,
    ],
  );

  const tierLabelMap: Record<ZetikTcoTier, string> = {
    pro: t("tierPro"),
    enterprise_490: t("tierEnt490"),
    enterprise_590: t("tierEnt590"),
    enterprise_890: t("tierEnt890"),
  };

  const applyPreset = (preset: typeof SCENARIO_A_PRESET) => {
    setSites(preset.sites);
    setPrinters(preset.printers);
    setHasDedicatedWindowsSql(preset.hasDedicatedWindowsSql);
    setRequiresPart11(preset.requiresPart11);
    setTierOverride("auto");
    setAnnualBillingDiscount(false);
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

  return (
    <div data-testid="tco-page" className="flex flex-col gap-5">
      {/* Header & PRD 09 Benchmark Presets */}
      <section className="flex flex-col gap-3 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Badge variant="optical">{t("eyebrow")}</Badge>
          <span className="font-mono text-xs text-[var(--text-muted)]">
            {result.referenceDate}
          </span>
        </div>
        <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">{t("title")}</h1>
        <p className="max-w-3xl text-sm text-[var(--text-secondary)]">{t("subtitle")}</p>

        <div className="flex flex-wrap items-center gap-2 pt-1">
          <span className="font-mono text-[11px] font-semibold uppercase text-[var(--text-muted)]">
            {t("presetsLabel")}:
          </span>
          <button
            type="button"
            data-testid="tco-preset-scenario-a"
            onClick={() => applyPreset(SCENARIO_A_PRESET)}
            className="cursor-pointer rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
          >
            {t("presetScenarioA")}
          </button>
          <button
            type="button"
            data-testid="tco-preset-scenario-b"
            onClick={() => applyPreset(SCENARIO_B_PRESET)}
            className="cursor-pointer rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
          >
            {t("presetScenarioB")}
          </button>
        </div>
      </section>

      <div className="grid gap-5 lg:grid-cols-[minmax(0,400px)_minmax(0,1fr)]">
        {/* Left Column: 4 Primary Sliders/Toggles + Tier Override + Collapsible Assumptions Drawer */}
        <div className="flex flex-col gap-4">
          <SurfaceCard elevation={1} className="flex flex-col gap-4">
            <h2 className="text-sm font-semibold">{t("inputsTitle")}</h2>

            {/* Slider 1: Sites (1..50) */}
            <label className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className="font-medium text-[var(--text-primary)]">{t("sitesLabel")}</span>
                <span
                  data-testid="tco-sites-value"
                  className="font-mono font-semibold text-[var(--color-thermal-orange)]"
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
                onChange={(e) => setSites(Number.parseInt(e.target.value, 10))}
                className="w-full accent-[var(--color-thermal-orange)]"
              />
            </label>

            {/* Slider 2: Printers (1..500) */}
            <label className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className="font-medium text-[var(--text-primary)]">{t("printersLabel")}</span>
                <span
                  data-testid="tco-printers-value"
                  className="font-mono font-semibold text-[var(--color-thermal-orange)]"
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
                onChange={(e) => setPrinters(Number.parseInt(e.target.value, 10))}
                className="w-full accent-[var(--color-thermal-orange)]"
              />
            </label>

            {/* Toggle 3: Dedicated Windows Server / SQL */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <input
                type="checkbox"
                data-testid="tco-windows-sql-toggle"
                checked={hasDedicatedWindowsSql}
                onChange={(e) => setHasDedicatedWindowsSql(e.target.checked)}
                className="mt-0.5 h-4 w-4 accent-[var(--color-thermal-orange)]"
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
                onChange={(e) => setRequiresPart11(e.target.checked)}
                className="mt-0.5 h-4 w-4 accent-[var(--color-thermal-orange)]"
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("part11Label")}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">{t("part11Help")}</span>
              </span>
            </label>

            {/* Tier Selector (Auto + Manual €490/€590/€890 Override) */}
            <label className="flex flex-col gap-1.5">
              <span className="text-xs font-semibold text-[var(--text-primary)]">
                {t("tierLabel")}
              </span>
              <select
                data-testid="tco-tier-select"
                value={tierOverride}
                onChange={(e) => setTierOverride(e.target.value as ZetikTcoTierSelection)}
                className="h-9 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 text-xs text-[var(--text-primary)] outline-none focus:border-[var(--color-thermal-orange)]"
              >
                <option value="auto">
                  {t("tierAuto", { tier: tierLabelMap[result.autoSelectedTier] })}
                </option>
                <option value="pro">{t("tierPro")}</option>
                <option value="enterprise_490">{t("tierEnt490")}</option>
                <option value="enterprise_590">{t("tierEnt590")}</option>
                <option value="enterprise_890">{t("tierEnt890")}</option>
              </select>
            </label>

            {/* Optional 15% Annual Billing Discount */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <input
                type="checkbox"
                data-testid="tco-annual-discount-toggle"
                checked={annualBillingDiscount}
                onChange={(e) => setAnnualBillingDiscount(e.target.checked)}
                className="mt-0.5 h-4 w-4 accent-[var(--color-thermal-orange)]"
              />
              <span className="flex flex-col gap-0.5">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("annualDiscountLabel")}
                </span>
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("annualDiscountHelp")}
                </span>
              </span>
            </label>
          </SurfaceCard>

          {/* Collapsed-by-Default Editable Competitor Assumptions Drawer */}
          <SurfaceCard elevation={1} className="flex flex-col gap-3">
            <button
              type="button"
              data-testid="tco-assumptions-toggle"
              aria-expanded={assumptionsOpen}
              onClick={() => setAssumptionsOpen((open) => !open)}
              className="flex w-full cursor-pointer items-center justify-between gap-2 text-left text-xs font-semibold text-[var(--text-primary)]"
            >
              <span className="flex items-center gap-2">
                <SlidersHorizontal className="h-4 w-4 text-[var(--color-thermal-orange)]" />
                {t("assumptionsToggle")}
              </span>
              {assumptionsOpen ? (
                <ChevronUp className="h-4 w-4 text-[var(--text-muted)]" />
              ) : (
                <ChevronDown className="h-4 w-4 text-[var(--text-muted)]" />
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
                    min={0}
                    step={10}
                    data-testid="tco-assumption-per-printer"
                    value={Math.trunc(assumptions.perPrinterAnnualLicenseCents / 100)}
                    onChange={(e) =>
                      setAssumptions((prev) => ({
                        ...prev,
                        perPrinterAnnualLicenseCents: parseNonNegativeEuroToCents(e.target.value),
                      }))
                    }
                    className="h-8 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs"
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
                      const val = Number.parseInt(e.target.value, 10);
                      setAssumptions((prev) => ({
                        ...prev,
                        annualEscalationPercent: Number.isFinite(val) ? val : 0,
                      }));
                    }}
                    className="h-8 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionWinSql")}
                  </span>
                  <input
                    type="number"
                    min={0}
                    step={100}
                    data-testid="tco-assumption-winsql"
                    value={Math.trunc(assumptions.windowsSqlInfraPerSite36mCents / 100)}
                    onChange={(e) =>
                      setAssumptions((prev) => ({
                        ...prev,
                        windowsSqlInfraPerSite36mCents: parseNonNegativeEuroToCents(e.target.value),
                      }))
                    }
                    className="h-8 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionItMaint")}
                  </span>
                  <input
                    type="number"
                    min={0}
                    step={100}
                    data-testid="tco-assumption-it-maint"
                    value={Math.trunc(assumptions.annualItMaintenancePerSiteCents / 100)}
                    onChange={(e) =>
                      setAssumptions((prev) => ({
                        ...prev,
                        annualItMaintenancePerSiteCents: parseNonNegativeEuroToCents(
                          e.target.value,
                        ),
                      }))
                    }
                    className="h-8 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs"
                  />
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[11px] font-medium text-[var(--text-secondary)]">
                    {t("assumptionPart11")}
                  </span>
                  <input
                    type="number"
                    min={0}
                    step={100}
                    data-testid="tco-assumption-part11"
                    value={Math.trunc(assumptions.part11GovernanceAnnualPerSiteCents / 100)}
                    onChange={(e) =>
                      setAssumptions((prev) => ({
                        ...prev,
                        part11GovernanceAnnualPerSiteCents: parseNonNegativeEuroToCents(
                          e.target.value,
                        ),
                      }))
                    }
                    className="h-8 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 font-mono text-xs"
                  />
                </label>

                <button
                  type="button"
                  data-testid="tco-assumptions-reset"
                  onClick={() => setAssumptions({ ...DEFAULT_COMPETITOR_ASSUMPTIONS })}
                  className="inline-flex w-fit cursor-pointer items-center gap-1.5 text-xs font-medium text-[var(--text-secondary)] hover:text-[var(--color-thermal-orange)]"
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  {t("assumptionsReset")}
                </button>
              </div>
            )}
          </SurfaceCard>
        </div>

        {/* Right Column: KPI Summary + 36-Month Breakdown Table + Client-Side PDF Export */}
        <div className="flex flex-col gap-4">
          <div className="grid gap-3 sm:grid-cols-3">
            <SurfaceCard elevation={1} className="flex flex-col gap-1">
              <span className="text-[11px] font-medium uppercase text-[var(--text-muted)]">
                {t("summaryNetSavingsLabel")}
              </span>
              <span
                data-testid="tco-net-savings"
                className={`font-mono text-xl font-bold ${
                  result.netSavings36mCents >= 0
                    ? "text-[#047857] dark:text-[#34d399]"
                    : "text-[#b91c1c] dark:text-[#f87171]"
                }`}
              >
                {formatEuroCents(result.netSavings36mCents, locale)}
              </span>
              <span data-testid="tco-savings-percent" className="font-mono text-xs font-semibold">
                {formatPercentBps(result.savingsPercentBps, locale)}
              </span>
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("summaryAnnualAvg", {
                  amount: formatEuroCents(result.annualAverageSavingsCents, locale),
                })}
              </span>
            </SurfaceCard>

            <SurfaceCard elevation={1} className="flex flex-col gap-1">
              <span className="text-[11px] font-medium uppercase text-[var(--text-muted)]">
                {t("summaryLegacyLabel")}
              </span>
              <span data-testid="tco-legacy-total" className="font-mono text-xl font-bold">
                {formatEuroCents(result.competitorTotal36mCents, locale)}
              </span>
              <span className="text-[11px] text-[var(--text-muted)]">
                {result.input.printers} × {formatEuroCents(result.assumptions.perPrinterAnnualLicenseCents, locale)}
              </span>
            </SurfaceCard>

            <SurfaceCard elevation={1} className="flex flex-col gap-1">
              <span className="text-[11px] font-medium uppercase text-[var(--text-muted)]">
                {t("summaryZetikLabel")}
              </span>
              <span
                data-testid="tco-zetik-total"
                className="font-mono text-xl font-bold text-[var(--color-thermal-orange)]"
              >
                {formatEuroCents(result.zetikTotal36mCents, locale)}
              </span>
              <span data-testid="tco-selected-tier" className="text-[11px] text-[var(--text-muted)]">
                {t("summaryEffectiveRate", {
                  rate: formatEuroCents(result.zetikEffectiveMonthlyPerSiteCents, locale),
                })}
              </span>
            </SurfaceCard>
          </div>

          <SurfaceCard elevation={1} className="flex flex-col gap-3">
            <h2 className="text-sm font-semibold">{t("tableTitle")}</h2>
            <div className="overflow-x-auto">
              <table className="w-full border-collapse text-left text-xs">
                <thead>
                  <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                    <th className="py-2 pr-3 font-semibold">{t("colItem")}</th>
                    <th className="py-2 pr-3 font-semibold">{t("colLegacy")}</th>
                    <th className="py-2 font-semibold">{t("colZetik")}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]">
                  <tr>
                    <td className="py-2.5 pr-3">
                      <div className="font-medium text-[var(--text-primary)]">
                        {t("rowSoftware")}
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("rowSoftwareSub", {
                          y1: formatEuroCents(y1, locale),
                          y2: formatEuroCents(y2, locale),
                          y3: formatEuroCents(y3, locale),
                        })}
                      </div>
                    </td>
                    <td className="py-2.5 pr-3 font-mono">
                      {formatEuroCents(result.competitorSoftware36mCents, locale)}
                    </td>
                    <td className="py-2.5 font-mono font-semibold text-[#047857] dark:text-[#34d399]">
                      {formatEuroCents(result.zetikTotal36mCents, locale)}
                    </td>
                  </tr>
                  <tr>
                    <td className="py-2.5 pr-3 font-medium">{t("rowWinSql")}</td>
                    <td className="py-2.5 pr-3 font-mono">
                      {formatEuroCents(result.competitorWindowsSql36mCents, locale)}
                    </td>
                    <td className="py-2.5 font-mono font-semibold text-[#047857] dark:text-[#34d399]">
                      {formatEuroCents(0, locale)}
                    </td>
                  </tr>
                  <tr>
                    <td className="py-2.5 pr-3 font-medium">{t("rowItMaint")}</td>
                    <td className="py-2.5 pr-3 font-mono">
                      {formatEuroCents(result.competitorItMaintenance36mCents, locale)}
                    </td>
                    <td className="py-2.5 font-mono font-semibold text-[#047857] dark:text-[#34d399]">
                      {formatEuroCents(0, locale)}
                    </td>
                  </tr>
                  <tr>
                    <td className="py-2.5 pr-3 font-medium">{t("rowSeasonal")}</td>
                    <td className="py-2.5 pr-3 text-[var(--text-secondary)]">
                      {t("rowSeasonalLegacy")}
                    </td>
                    <td className="py-2.5 font-mono font-semibold text-[#047857] dark:text-[#34d399]">
                      {t("rowSeasonalZetik")}
                    </td>
                  </tr>
                  <tr className="border-t-2 border-[var(--border-strong)] bg-[var(--surface-0)] font-semibold">
                    <td className="py-3 pr-3">{t("rowTotal")}</td>
                    <td className="py-3 pr-3 font-mono">
                      {formatEuroCents(result.competitorTotal36mCents, locale)}
                    </td>
                    <td className="py-3 font-mono text-[var(--color-thermal-orange)]">
                      {formatEuroCents(result.zetikTotal36mCents, locale)}
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-3">
              <div className="flex flex-col gap-1">
                <Button
                  type="button"
                  variant="primary"
                  size="md"
                  disabled={isGeneratingPdf}
                  data-testid="tco-download-pdf-button"
                  onClick={() => void handleDownloadPdf()}
                >
                  <Download className="h-4 w-4" strokeWidth={1.75} />
                  {isGeneratingPdf ? t("downloadingPdf") : t("downloadPdfButton")}
                </Button>
                <span className="text-[11px] text-[var(--text-muted)]">{t("pdfHint")}</span>
              </div>

              <PortalLink
                to="pricing"
                data-testid="tco-link-pricing"
                className="inline-flex items-center gap-1.5 text-xs font-semibold text-[var(--color-thermal-orange)] hover:underline"
              >
                {t("ctaPricing")}
                <ArrowRight className="h-3.5 w-3.5" />
              </PortalLink>
            </div>

            {pdfError && (
              <p role="alert" className="font-mono text-xs text-[#b91c1c] dark:text-[#f87171]">
                {t("pdfErrorPrefix")}: {pdfError}
              </p>
            )}
          </SurfaceCard>
        </div>
      </div>
    </div>
  );
}
