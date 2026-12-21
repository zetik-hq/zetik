import { useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import { getTargetSpec } from "../lib/exporters.js";
import { useStudioStore } from "../store/StudioStoreProvider.js";

/** Formats an integer micrometer coordinate with space thousands separators (locale-stable). */
export function formatUmCoords(um: number): string {
  const rounded = Math.round(um);
  const absFormatted = Math.abs(rounded)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  return rounded < 0 ? `-${absFormatted}` : absFormatted;
}

type EngineIndicatorState = "ready" | "rendering" | "initializing" | "error";

/**
 * Full-width bottom Studio IDE status bar reporting:
 * - Local zetik-wasm engine state
 * - Live pointer coordinates over the label surface in integer micrometers (µm)
 * - Target printer profile (synced with ExportDialog and DPI switcher) & honest offline odometer metadata
 */
export function StudioStatusBar() {
  const { locale, t } = useI18n(STUDIO_DICTIONARY);
  const colon = locale === "fr" ? "\u00a0:" : ":";
  const dpi = useStudioStore((s) => s.dpi);
  const exportTarget = useStudioStore((s) => s.exportTarget);
  const previewFrame = useStudioStore((s) => s.previewFrame);
  const engineError = useStudioStore((s) => s.engineError);
  const isRendering = useStudioStore((s) => s.isRendering);
  const pointerCoordsUm = useStudioStore((s) => s.pointerCoordsUm);

  const engineState: EngineIndicatorState = engineError
    ? "error"
    : previewFrame
      ? isRendering
        ? "rendering"
        : "ready"
      : "initializing";

  const engineLabel =
    engineState === "error"
      ? t("engineErrorStatus")
      : engineState === "ready"
        ? t("engineReady")
        : engineState === "rendering"
          ? t("engineRendering")
          : t("engineStandby");

  const dotClass =
    engineState === "error"
      ? "bg-[var(--color-safety-red)]"
      : engineState === "ready"
        ? "bg-[var(--color-optical-green)]"
        : "bg-[var(--color-industrial-amber)]";

  const targetSpec = getTargetSpec(exportTarget);
  const coordsText = pointerCoordsUm
    ? t("cursorCoords", {
        x: formatUmCoords(pointerCoordsUm.x_um),
        y: formatUmCoords(pointerCoordsUm.y_um),
      })
    : t("cursorUnset");

  return (
    <footer
      data-testid="studio-status-bar"
      className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 border-t border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-1 font-mono text-[11px] text-[var(--text-secondary)]"
    >
      <span
        data-testid="studio-engine-status"
        data-state={engineState}
        className="inline-flex items-center gap-2 whitespace-nowrap"
      >
        <span aria-hidden="true" className={`h-2 w-2 rounded-full ${dotClass}`} />
        <span>{engineLabel}</span>
      </span>

      <span
        data-testid="studio-cursor-coords"
        className="whitespace-nowrap text-[var(--text-primary)]"
      >
        {t("cursorLabel")}
        {colon} {coordsText}
      </span>

      <div className="flex flex-wrap items-center gap-2 whitespace-nowrap">
        <span data-testid="studio-target-printer">
          {t("targetPrinterLabel")}
          {colon} {targetSpec.label} ({dpi} DPI)
        </span>
        <span aria-hidden="true" className="text-[var(--border-strong)]">
          ·
        </span>
        <span data-testid="studio-odometer">
          {t("odometerLabel")}
          {colon} {t("odometerOffline")}
        </span>
      </div>
    </footer>
  );
}
