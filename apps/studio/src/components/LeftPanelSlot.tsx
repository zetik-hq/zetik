import { Copy, Layers, Trash2 } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import { useStudioStore } from "../store/StudioStoreProvider.js";

/** Default left panel displaying the active layer stack; extensible by #39 (library & templates). */
export function LeftPanelSlot() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const layers = useStudioStore((s) => s.document.layers);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const selectLayer = useStudioStore((s) => s.selectLayer);
  const duplicateSelectedLayers = useStudioStore((s) => s.duplicateSelectedLayers);
  const deleteSelectedLayers = useStudioStore((s) => s.deleteSelectedLayers);

  return (
    <aside
      data-testid="studio-left-panel"
      className="flex h-full w-64 shrink-0 flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-3 py-2.5">
        <div className="flex items-center gap-2">
          <Layers className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
          <h2 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
            {t("leftPanelTitle")}
          </h2>
        </div>
        <Badge variant="neutral">{layers.length}</Badge>
      </div>

      <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-3">
        <div className="flex items-center justify-between">
          <span className="text-[11px] font-medium text-[var(--text-muted)]">
            {t("leftPanelLayersHeading")}
          </span>
          <div className="flex items-center gap-1">
            <Button
              type="button"
              size="sm"
              variant="ghost"
              aria-label={t("duplicateLayer")}
              title={t("duplicateLayer")}
              disabled={selectedLayerIds.length === 0}
              onClick={duplicateSelectedLayers}
              className="h-6 w-6 p-0"
            >
              <Copy className="h-3.5 w-3.5" strokeWidth={1.75} />
            </Button>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              aria-label={t("deleteLayer")}
              title={t("deleteLayer")}
              disabled={selectedLayerIds.length === 0}
              onClick={deleteSelectedLayers}
              className="h-6 w-6 p-0"
            >
              <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
            </Button>
          </div>
        </div>

        <ul className="flex flex-col gap-1" role="list">
          {layers.map((layer) => {
            const isSelected = selectedLayerIds.includes(layer.layer_id);
            return (
              <li key={layer.layer_id}>
                <button
                  type="button"
                  data-testid={`layer-list-item-${layer.layer_id}`}
                  aria-pressed={isSelected}
                  onClick={(event) => selectLayer(layer.layer_id, event.shiftKey)}
                  className={`flex w-full cursor-pointer items-center justify-between rounded-[var(--radius-control)] border px-2.5 py-1.5 text-left text-xs transition-colors ${
                    isSelected
                      ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10 text-[var(--text-primary)]"
                      : "border-transparent bg-[var(--surface-2)] text-[var(--text-secondary)] hover:border-[var(--border-subtle)]"
                  }`}
                >
                  <span className="truncate font-mono font-medium">{layer.layer_id}</span>
                  <span className="ml-2 shrink-0 font-mono text-[10px] text-[var(--text-muted)]">
                    {layer.type}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>

        <div className="mt-auto rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-[11px] text-[var(--text-muted)]">
          {t("leftPanelSlotHint")}
        </div>
      </div>
    </aside>
  );
}
