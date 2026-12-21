import { useId, useMemo, useState } from "react";
import { Check, Sparkles } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import type { LabelLayer } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import {
  HOLIDAY_COUNTRIES,
  evaluateWizardPreview,
  type DlcBaseSource,
  type DlcDateUnit,
  type DlcRollMode,
  type DlcWizardConfig,
  type DlcWizardMode,
  type HolidayCountryCode,
} from "../../lib/dlc-wizard.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

export interface DlcFormulaWizardSectionProps {
  selectedLayer: LabelLayer | undefined;
}

function defaultConfigForMode(mode: DlcWizardMode): DlcWizardConfig {
  switch (mode) {
    case "dlc_date":
      return {
        mode: "dlc_date",
        baseSource: "today",
        baseVariable: "production_date",
        baseDateLiteral: "2026-12-07",
        offsetAmount: 30,
        offsetUnit: "days",
        endOfMonth: false,
        rollMode: "none",
        holidayCountry: "FR",
        prefix: "DLC: ",
      };
    case "net_weight":
      return {
        mode: "net_weight",
        netWeightVar: "net_weight_g",
        includeDrainedWeight: false,
        drainedWeightVar: "drained_weight_g",
        unit: "g",
        decimals: 0,
        netLabel: "Net: ",
        drainedLabel: "Drained: ",
      };
    case "price_per_kg":
      return {
        mode: "price_per_kg",
        priceVar: "price_eur",
        weightVar: "net_weight_g",
        weightUnit: "g",
        currency: "EUR",
        decimals: 2,
      };
    case "conditional_concat":
      return {
        mode: "conditional_concat",
        conditionVar: "origin",
        prefix: "Origin: ",
        suffix: "",
        fallback: "Origin: N/A",
      };
  }
}

/** Visual DLC / DDM, Weight, Price/kg, and Conditional Concatenation `zetik-expr` wizard. */
export function DlcFormulaWizardSection({ selectedLayer }: DlcFormulaWizardSectionProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const sampleData = useStudioStore((s) => s.sampleData);
  const updateLayer = useStudioStore((s) => s.updateLayer);
  const setComputedExpression = useStudioStore((s) => s.setComputedExpression);

  const [config, setConfig] = useState<DlcWizardConfig>(() => defaultConfigForMode("dlc_date"));
  const [computedVarName, setComputedVarName] = useState("dlc_formula");

  const modeId = useId();
  const baseSourceId = useId();
  const baseVarId = useId();
  const baseLiteralId = useId();
  const offsetId = useId();
  const unitId = useId();
  const eomId = useId();
  const rollId = useId();
  const holidayId = useId();
  const prefixId = useId();
  const suffixId = useId();
  const fallbackId = useId();
  const netVarId = useId();
  const drainedToggleId = useId();
  const drainedVarId = useId();
  const weightUnitId = useId();
  const decimalsId = useId();
  const priceVarId = useId();
  const currencyId = useId();
  const condVarId = useId();
  const computedNameId = useId();

  const { expression, preview } = useMemo(
    () => evaluateWizardPreview(config, sampleData, "2026-12-07"),
    [config, sampleData],
  );

  const canApplyToLayer = selectedLayer?.type === "rich_text";

  const handleApplyToLayer = () => {
    if (!selectedLayer || selectedLayer.type !== "rich_text") {
      return;
    }
    updateLayer(selectedLayer.layer_id, (layer) =>
      layer.type === "rich_text" ? { ...layer, text_expr: expression } : layer,
    );
  };

  const handleSaveComputed = () => {
    const cleanName = computedVarName.trim() || "dlc_formula";
    setComputedExpression(cleanName, expression);
  };

  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center gap-1.5">
        <Sparkles className="h-3.5 w-3.5 text-[var(--color-thermal-orange-text)]" strokeWidth={1.75} />
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
          {t("sectionFormulaWizard")}
        </h3>
      </div>

      <div className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
        <label htmlFor={modeId} className="flex flex-col gap-1">
          <span className="text-[11px] text-[var(--text-muted)]">{t("labelFormulaType")}</span>
          <select
            id={modeId}
            value={config.mode}
            onChange={(e) => setConfig(defaultConfigForMode(e.target.value as DlcWizardMode))}
            className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
          >
            <option value="dlc_date">{t("formulaModeDlcDate")}</option>
            <option value="net_weight">{t("formulaModeNetWeight")}</option>
            <option value="price_per_kg">{t("formulaModePricePerKg")}</option>
            <option value="conditional_concat">{t("formulaModeConditionalConcat")}</option>
          </select>
        </label>

        {config.mode === "dlc_date" && (
          <>
            <label htmlFor={baseSourceId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("labelBaseDateSource")}
              </span>
              <select
                id={baseSourceId}
                value={config.baseSource}
                onChange={(e) =>
                  setConfig({ ...config, baseSource: e.target.value as DlcBaseSource })
                }
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              >
                <option value="today">{t("baseSourceToday")}</option>
                <option value="variable">{t("baseSourceVariable")}</option>
                <option value="date_literal">{t("baseSourceLiteral")}</option>
              </select>
            </label>

            {config.baseSource === "variable" && (
              <label htmlFor={baseVarId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelBaseDateVar")}
                </span>
                <input
                  id={baseVarId}
                  type="text"
                  value={config.baseVariable}
                  onChange={(e) => setConfig({ ...config, baseVariable: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            )}

            {config.baseSource === "date_literal" && (
              <label htmlFor={baseLiteralId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelBaseDateLiteral")}
                </span>
                <input
                  id={baseLiteralId}
                  type="text"
                  value={config.baseDateLiteral}
                  onChange={(e) => setConfig({ ...config, baseDateLiteral: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            )}

            <div className="grid grid-cols-2 gap-2">
              <label htmlFor={offsetId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelOffsetAmount")}
                </span>
                <input
                  id={offsetId}
                  type="number"
                  value={config.offsetAmount}
                  onChange={(e) => {
                    const parsed = Number.parseInt(e.target.value, 10);
                    setConfig({ ...config, offsetAmount: Number.isNaN(parsed) ? 0 : parsed });
                  }}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>

              <label htmlFor={unitId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelOffsetUnit")}
                </span>
                <select
                  id={unitId}
                  value={config.offsetUnit}
                  onChange={(e) =>
                    setConfig({ ...config, offsetUnit: e.target.value as DlcDateUnit })
                  }
                  className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                >
                  <option value="days">{t("unitDays")}</option>
                  <option value="months">{t("unitMonths")}</option>
                  <option value="years">{t("unitYears")}</option>
                </select>
              </label>
            </div>

            <label htmlFor={eomId} className="flex items-center gap-2 text-xs">
              <input
                id={eomId}
                type="checkbox"
                checked={config.endOfMonth}
                onChange={(e) => setConfig({ ...config, endOfMonth: e.target.checked })}
              />
              <span>{t("labelEndOfMonth")}</span>
            </label>

            <label htmlFor={rollId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelRollRule")}</span>
              <select
                id={rollId}
                value={config.rollMode}
                onChange={(e) =>
                  setConfig({ ...config, rollMode: e.target.value as DlcRollMode })
                }
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              >
                <option value="none">{t("rollNone")}</option>
                <option value="previous_business_day">{t("rollPrevious")}</option>
                <option value="next_business_day">{t("rollNext")}</option>
              </select>
            </label>

            {config.rollMode !== "none" && (
              <label htmlFor={holidayId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelHolidayCalendar")}
                </span>
                <select
                  id={holidayId}
                  value={config.holidayCountry}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      holidayCountry: e.target.value as HolidayCountryCode,
                    })
                  }
                  className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                >
                  {HOLIDAY_COUNTRIES.map((country) => (
                    <option key={country.code || "weekend"} value={country.code}>
                      {country.label}
                    </option>
                  ))}
                </select>
              </label>
            )}

            <label htmlFor={prefixId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelPrefix")}</span>
              <input
                id={prefixId}
                type="text"
                value={config.prefix}
                onChange={(e) => setConfig({ ...config, prefix: e.target.value })}
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              />
            </label>
          </>
        )}

        {config.mode === "net_weight" && (
          <>
            <label htmlFor={netVarId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelNetWeightVar")}</span>
              <input
                id={netVarId}
                type="text"
                value={config.netWeightVar}
                onChange={(e) => setConfig({ ...config, netWeightVar: e.target.value })}
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              />
            </label>

            <label htmlFor={drainedToggleId} className="flex items-center gap-2 text-xs">
              <input
                id={drainedToggleId}
                type="checkbox"
                checked={config.includeDrainedWeight}
                onChange={(e) => setConfig({ ...config, includeDrainedWeight: e.target.checked })}
              />
              <span>{t("labelIncludeDrained")}</span>
            </label>

            {config.includeDrainedWeight && (
              <label htmlFor={drainedVarId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelDrainedWeightVar")}
                </span>
                <input
                  id={drainedVarId}
                  type="text"
                  value={config.drainedWeightVar}
                  onChange={(e) => setConfig({ ...config, drainedWeightVar: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            )}

            <div className="grid grid-cols-2 gap-2">
              <label htmlFor={weightUnitId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelWeightUnit")}</span>
                <select
                  id={weightUnitId}
                  value={config.unit}
                  onChange={(e) =>
                    setConfig({ ...config, unit: e.target.value as "g" | "kg" })
                  }
                  className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                >
                  <option value="g">g</option>
                  <option value="kg">kg</option>
                </select>
              </label>

              <label htmlFor={decimalsId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelDecimals")}</span>
                <input
                  id={decimalsId}
                  type="number"
                  min={0}
                  max={4}
                  value={config.decimals}
                  onChange={(e) => {
                    const parsed = Number.parseInt(e.target.value, 10);
                    setConfig({ ...config, decimals: Number.isNaN(parsed) ? 0 : parsed });
                  }}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>
          </>
        )}

        {config.mode === "price_per_kg" && (
          <>
            <div className="grid grid-cols-2 gap-2">
              <label htmlFor={priceVarId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelPriceVar")}</span>
                <input
                  id={priceVarId}
                  type="text"
                  value={config.priceVar}
                  onChange={(e) => setConfig({ ...config, priceVar: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>

              <label htmlFor={netVarId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelNetWeightVar")}
                </span>
                <input
                  id={netVarId}
                  type="text"
                  value={config.weightVar}
                  onChange={(e) => setConfig({ ...config, weightVar: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <label htmlFor={weightUnitId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelWeightUnit")}</span>
                <select
                  id={weightUnitId}
                  value={config.weightUnit}
                  onChange={(e) =>
                    setConfig({ ...config, weightUnit: e.target.value as "g" | "kg" })
                  }
                  className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                >
                  <option value="g">g</option>
                  <option value="kg">kg</option>
                </select>
              </label>

              <label htmlFor={currencyId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelCurrency")}</span>
                <input
                  id={currencyId}
                  type="text"
                  value={config.currency}
                  onChange={(e) => setConfig({ ...config, currency: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>
          </>
        )}

        {config.mode === "conditional_concat" && (
          <>
            <label htmlFor={condVarId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("labelConditionVar")}
              </span>
              <input
                id={condVarId}
                type="text"
                value={config.conditionVar}
                onChange={(e) => setConfig({ ...config, conditionVar: e.target.value })}
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              />
            </label>

            <div className="grid grid-cols-2 gap-2">
              <label htmlFor={prefixId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelPrefix")}</span>
                <input
                  id={prefixId}
                  type="text"
                  value={config.prefix}
                  onChange={(e) => setConfig({ ...config, prefix: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>

              <label htmlFor={suffixId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">{t("labelSuffix")}</span>
                <input
                  id={suffixId}
                  type="text"
                  value={config.suffix}
                  onChange={(e) => setConfig({ ...config, suffix: e.target.value })}
                  className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>

            <label htmlFor={fallbackId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelFallback")}</span>
              <input
                id={fallbackId}
                type="text"
                value={config.fallback}
                onChange={(e) => setConfig({ ...config, fallback: e.target.value })}
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              />
            </label>
          </>
        )}
      </div>

      {/* Generated DSL & Live Preview */}
      <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
        <div className="flex flex-col gap-1">
          <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("generatedDslHeading")}
          </span>
          <code
            data-testid="dlc-wizard-expression"
            className="block break-all rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2 font-mono text-[11px] text-[var(--text-primary)]"
          >
            {expression}
          </code>
        </div>

        <div className="flex flex-col gap-1">
          <span className="text-[10px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("livePreviewHeading")}
          </span>
          <div
            data-testid="dlc-wizard-preview"
            className="rounded-[var(--radius-control)] border border-[var(--color-optical-green)]/40 bg-[var(--color-optical-green)]/10 px-2 py-1.5 font-mono text-xs font-semibold text-[var(--text-primary)]"
          >
            {preview}
          </div>
        </div>

        <label htmlFor={computedNameId} className="flex flex-col gap-1">
          <span className="text-[11px] text-[var(--text-muted)]">{t("labelComputedVarName")}</span>
          <input
            id={computedNameId}
            type="text"
            value={computedVarName}
            onChange={(e) => setComputedVarName(e.target.value)}
            className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
          />
        </label>

        <div className="flex gap-2 pt-1">
          <Button
            type="button"
            size="sm"
            variant="primary"
            disabled={!canApplyToLayer}
            onClick={handleApplyToLayer}
            className="flex-1"
          >
            <Check className="h-3.5 w-3.5" strokeWidth={2} />
            {t("applyToLayer")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="secondary"
            onClick={handleSaveComputed}
            className="flex-1"
          >
            {t("saveComputed")}
          </Button>
        </div>

        {!canApplyToLayer && (
          <p className="text-[11px] text-[var(--text-muted)]">{t("selectTextLayerHint")}</p>
        )}
      </div>
    </section>
  );
}
