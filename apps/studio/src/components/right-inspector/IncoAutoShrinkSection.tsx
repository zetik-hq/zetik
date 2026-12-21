import { useId } from "react";
import { ShieldAlert } from "lucide-react";
import { useI18n } from "@zetik/ui";
import type {
  IncoEmphasis,
  IncoLanguage,
  RichTextLayer,
  ValidationProfile,
} from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { extractIncoFloorViolations } from "../../lib/sku-dataset.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { MmNumberInput } from "./MmNumberInput.js";

const INCO_LANGUAGES: readonly { code: IncoLanguage; label: string }[] = [
  { code: "fr", label: "Français (fr)" },
  { code: "en", label: "English (en)" },
  { code: "de", label: "Deutsch (de)" },
  { code: "es", label: "Español (es)" },
  { code: "it", label: "Italiano (it)" },
  { code: "nl", label: "Nederlands (nl)" },
];

const INCO_EMPHASIS_STYLES: readonly IncoEmphasis[] = [
  "bold",
  "underline",
  "bold_underline",
  "uppercase",
];

export interface IncoAutoShrinkSectionProps {
  layer: RichTextLayer;
}

/**
 * Auto-shrink and EU INCO 1169/2011 legal font-floor controls for Rich Text layers.
 * Enforces the 1.2 mm (1,200 µm) standard or 0.9 mm (900 µm) small-package floor.
 */
export function IncoAutoShrinkSection({ layer }: IncoAutoShrinkSectionProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const validationProfile = useStudioStore((s) => s.validationProfile);
  const setValidationProfile = useStudioStore((s) => s.setValidationProfile);
  const updateLayer = useStudioStore((s) => s.updateLayer);

  const autoShrinkId = useId();
  const profileId = useId();
  const incoToggleId = useId();
  const languageId = useId();
  const emphasisId = useId();

  const legalFloorUm = validationProfile === "small_package_inco_900um" ? 900 : 1_200;
  const autoShrinkEnabled = layer.auto_shrink_min_um !== undefined;
  const incoEnabled = layer.inco_formatter !== undefined;

  const toggleAutoShrink = (enabled: boolean) => {
    updateLayer(layer.layer_id, (current) => {
      if (current.type !== "rich_text") {
        return current;
      }
      if (enabled) {
        return {
          ...current,
          auto_shrink_min_um: Math.max(current.auto_shrink_min_um ?? legalFloorUm, legalFloorUm),
        };
      }
      const { auto_shrink_min_um: _omitted, ...rest } = current;
      void _omitted;
      return rest;
    });
  };

  const handleProfileChange = (nextProfile: ValidationProfile) => {
    setValidationProfile(nextProfile);
    const nextFloorUm = nextProfile === "small_package_inco_900um" ? 900 : 1_200;
    if (layer.auto_shrink_min_um !== undefined && layer.auto_shrink_min_um < nextFloorUm) {
      updateLayer(layer.layer_id, (current) =>
        current.type === "rich_text"
          ? { ...current, auto_shrink_min_um: nextFloorUm }
          : current,
      );
    }
  };

  const toggleIncoFormatter = (enabled: boolean) => {
    updateLayer(layer.layer_id, (current) => {
      if (current.type !== "rich_text") {
        return current;
      }
      if (enabled) {
        return {
          ...current,
          inco_formatter: current.inco_formatter ?? { language: "fr", emphasis: "bold" },
        };
      }
      const { inco_formatter: _omitted, ...rest } = current;
      void _omitted;
      return rest;
    });
  };

  return (
    <section className="flex flex-col gap-2">
      <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
        {t("sectionIncoFloor")}
      </h3>

      <div className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
        <label htmlFor={profileId} className="flex flex-col gap-1">
          <span className="text-[11px] text-[var(--text-muted)]">{t("labelIncoProfile")}</span>
          <select
            id={profileId}
            value={validationProfile}
            onChange={(e) => handleProfileChange(e.target.value as ValidationProfile)}
            className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
          >
            <option value="standard">{t("profileStandard")}</option>
            <option value="small_package_inco_900um">{t("profileSmallPackage")}</option>
          </select>
        </label>

        <label htmlFor={autoShrinkId} className="flex items-center gap-2 text-xs">
          <input
            id={autoShrinkId}
            type="checkbox"
            checked={autoShrinkEnabled}
            onChange={(e) => toggleAutoShrink(e.target.checked)}
          />
          <span>{t("labelEnableAutoShrink")}</span>
        </label>

        {autoShrinkEnabled && (
          <MmNumberInput
            label={t("labelMinFontFloorMm")}
            valueUm={layer.auto_shrink_min_um ?? legalFloorUm}
            minUm={legalFloorUm}
            stepMm="0.1"
            testId="inspector-input-auto-shrink-mm"
            onCommitUm={(auto_shrink_min_um) =>
              updateLayer(layer.layer_id, (current) =>
                current.type === "rich_text"
                  ? { ...current, auto_shrink_min_um }
                  : current,
              )
            }
          />
        )}

        <div className="border-t border-[var(--border-subtle)] pt-2">
          <label htmlFor={incoToggleId} className="flex items-center gap-2 text-xs">
            <input
              id={incoToggleId}
              type="checkbox"
              checked={incoEnabled}
              onChange={(e) => toggleIncoFormatter(e.target.checked)}
            />
            <span>{t("labelEnableIncoFormatter")}</span>
          </label>
        </div>

        {incoEnabled && layer.inco_formatter && (
          <div className="grid grid-cols-2 gap-2">
            <label htmlFor={languageId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("labelIncoLanguage")}
              </span>
              <select
                id={languageId}
                value={layer.inco_formatter.language}
                onChange={(e) => {
                  const language = e.target.value as IncoLanguage;
                  updateLayer(layer.layer_id, (current) =>
                    current.type === "rich_text" && current.inco_formatter
                      ? {
                          ...current,
                          inco_formatter: { ...current.inco_formatter, language },
                        }
                      : current,
                  );
                }}
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 text-xs text-[var(--text-primary)]"
              >
                {INCO_LANGUAGES.map((lang) => (
                  <option key={lang.code} value={lang.code}>
                    {lang.label}
                  </option>
                ))}
              </select>
            </label>

            <label htmlFor={emphasisId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">
                {t("labelIncoEmphasis")}
              </span>
              <select
                id={emphasisId}
                value={layer.inco_formatter.emphasis}
                onChange={(e) => {
                  const emphasis = e.target.value as IncoEmphasis;
                  updateLayer(layer.layer_id, (current) =>
                    current.type === "rich_text" && current.inco_formatter
                      ? {
                          ...current,
                          inco_formatter: { ...current.inco_formatter, emphasis },
                        }
                      : current,
                  );
                }}
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 text-xs text-[var(--text-primary)]"
              >
                {INCO_EMPHASIS_STYLES.map((style) => (
                  <option key={style} value={style}>
                    {style}
                  </option>
                ))}
              </select>
            </label>
          </div>
        )}
      </div>
    </section>
  );
}

/** Persistent Safety Red blocking alert surfaced whenever WasmClient reports an EU INCO floor violation. */
export function IncoLegalFloorBanner() {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const auditReport = useStudioStore((s) => s.auditReport);
  const violations = extractIncoFloorViolations(auditReport);

  if (violations.length === 0) {
    return null;
  }

  return (
    <div
      role="alert"
      data-testid="inco-legal-floor-alert"
      className="mx-3 mt-3 flex flex-col gap-1 rounded-[var(--radius-inner)] border border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/12 p-2.5 text-xs text-[var(--color-safety-red-text)]"
    >
      <div className="flex items-center gap-1.5 font-semibold">
        <ShieldAlert className="h-4 w-4 shrink-0" strokeWidth={2} />
        <span>{t("incoBlockingTitle")}</span>
      </div>
      <p className="text-[11px] opacity-90">{t("incoBlockingSubtitle")}</p>
      <ul className="mt-0.5 list-disc pl-4 font-mono text-[11px]">
        {violations.map((msg, idx) => (
          <li key={`${idx}-${msg}`}>{msg}</li>
        ))}
      </ul>
    </div>
  );
}
