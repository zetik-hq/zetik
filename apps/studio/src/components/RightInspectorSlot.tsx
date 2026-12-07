import { SlidersHorizontal } from "lucide-react";
import { Badge, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import { formatUmAsMm, getLayerBoundsUm } from "../lib/geometry.js";
import { useStudioStore } from "../store/StudioStoreProvider.js";

/** Default right inspector displaying millimeter geometry summary; extensible by #40. */
export function RightInspectorSlot() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const canvas = useStudioStore((s) => s.document.canvas);
  const layers = useStudioStore((s) => s.document.layers);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);

  const selectedLayer =
    selectedLayerIds.length === 1
      ? layers.find((layer) => layer.layer_id === selectedLayerIds[0])
      : undefined;
  const bounds = selectedLayer ? getLayerBoundsUm(selectedLayer) : null;

  return (
    <aside
      data-testid="studio-right-panel"
      className="flex h-full w-72 shrink-0 flex-col border-l border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-3 py-2.5">
        <div className="flex items-center gap-2">
          <SlidersHorizontal className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
          <h2 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
            {t("rightPanelTitle")}
          </h2>
        </div>
        {selectedLayer && <Badge variant="thermal">{selectedLayer.type}</Badge>}
      </div>

      <div className="flex flex-1 flex-col gap-4 overflow-y-auto p-3 text-xs">
        {selectedLayer && bounds ? (
          <section className="flex flex-col gap-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
              {t("rightPanelSelectionHeading")}
            </h3>
            <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 font-mono">
              <div className="mb-2 text-xs font-semibold text-[var(--text-primary)]">
                {selectedLayer.layer_id}
              </div>
              <dl
                data-testid="inspector-layer-geometry"
                className="grid grid-cols-2 gap-x-3 gap-y-1.5 text-[11px]"
              >
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldX")}</dt>
                  <dd data-testid="inspector-x-mm">{formatUmAsMm(bounds.x_um)} mm</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldY")}</dt>
                  <dd data-testid="inspector-y-mm">{formatUmAsMm(bounds.y_um)} mm</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldWidth")}</dt>
                  <dd data-testid="inspector-w-mm">{formatUmAsMm(bounds.width_um)} mm</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldHeight")}</dt>
                  <dd data-testid="inspector-h-mm">{formatUmAsMm(bounds.height_um)} mm</dd>
                </div>
              </dl>
            </div>
          </section>
        ) : (
          <section className="flex flex-col gap-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
              {t("rightPanelCanvasHeading")}
            </h3>
            <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 font-mono text-[11px]">
              <dl className="flex flex-col gap-1.5">
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldSize")}</dt>
                  <dd>
                    {formatUmAsMm(canvas.width_um)} × {formatUmAsMm(canvas.height_um)} mm
                  </dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-[var(--text-muted)]">{t("fieldMedia")}</dt>
                  <dd>{canvas.media_type}</dd>
                </div>
              </dl>
            </div>
          </section>
        )}

        <div className="mt-auto rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-[11px] text-[var(--text-muted)]">
          {t("rightPanelSlotHint")}
        </div>
      </div>
    </aside>
  );
}
