import { Copy, Lock, Trash2 } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { isLayerLocked } from "../../store/studio-store.js";
import { LiveVariablesSection } from "./LiveVariablesSection.js";

/** Active Layers stack with pinned Live Variables directly beneath it. */
export function DomainComponentsTab() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const masterFragments = useStudioStore((s) => s.masterFragments);
  const lockedFragmentAliases = useStudioStore((s) => s.lockedFragmentAliases);
  const layers = document.layers;
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const selectLayer = useStudioStore((s) => s.selectLayer);
  const duplicateSelectedLayers = useStudioStore((s) => s.duplicateSelectedLayers);
  const deleteSelectedLayers = useStudioStore((s) => s.deleteSelectedLayers);

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto p-3">
        <section className="flex flex-col gap-1.5" aria-label={t("leftPanelLayersHeading")}>
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-1.5">
              <span className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
                {t("leftPanelLayersHeading")}
              </span>
              <Badge variant="neutral">{layers.length}</Badge>
            </div>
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
              const locked = isLayerLocked(
                { document, masterFragments, lockedFragmentAliases },
                layer.layer_id,
              );
              return (
                <li key={layer.layer_id}>
                  <button
                    type="button"
                    data-testid={`layer-list-item-${layer.layer_id}`}
                    data-locked={locked ? "true" : "false"}
                    aria-pressed={isSelected}
                    onClick={(event) => selectLayer(layer.layer_id, event.shiftKey)}
                    className={`zetik-transition-fast flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-control)] border px-2.5 py-1.5 text-left text-xs ${
                      isSelected
                        ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10 text-[var(--text-primary)]"
                        : "border-transparent bg-[var(--surface-2)] text-[var(--text-secondary)] hover:border-[var(--border-subtle)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      {locked && (
                        <Lock
                          aria-label={t("layerLockedLabel")}
                          className="h-3 w-3 shrink-0 text-[var(--color-amber-text)]"
                          strokeWidth={1.75}
                        />
                      )}
                      <span className="truncate font-mono font-medium">{layer.layer_id}</span>
                    </span>
                    <span className="shrink-0 font-mono text-[10px] text-[var(--text-muted)]">
                      {locked ? t("fragmentsLockedBadge") : layer.type}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        </section>

        <p className="mt-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 py-1.5 text-[11px] leading-snug text-[var(--text-muted)]">
          {t("insertFromToolbarHint")}
        </p>
      </div>

      <LiveVariablesSection />
    </div>
  );
}
