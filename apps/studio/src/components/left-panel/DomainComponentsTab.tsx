import {
  Barcode,
  Copy,
  Minus,
  QrCode,
  Radio,
  ShieldAlert,
  Square,
  Trash2,
  Type,
  Utensils,
} from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import {
  DOMAIN_COMPONENTS,
  ZETIK_COMPONENT_MIME,
  buildDomainComponentInsertion,
  type DomainComponentGroup,
  type DomainComponentId,
} from "../../lib/domain-components.js";
import { useStudioStore, useStudioStoreApi } from "../../store/StudioStoreProvider.js";

const COMPONENT_GROUPS: readonly {
  id: DomainComponentGroup;
  titleKey: "groupBarcodes" | "groupRegulatory" | "groupLayout";
}[] = [
  { id: "barcodes", titleKey: "groupBarcodes" },
  { id: "regulatory", titleKey: "groupRegulatory" },
  { id: "layout", titleKey: "groupLayout" },
];

function ComponentIcon({ id }: { id: DomainComponentId }) {
  const cls = "h-3.5 w-3.5 shrink-0 text-[var(--color-thermal-orange)]";
  switch (id) {
    case "gs1_datamatrix":
    case "qr_digital_link":
      return <QrCode className={cls} strokeWidth={1.75} />;
    case "pallet_gs1_128":
    case "itf14":
      return <Barcode className={cls} strokeWidth={1.75} />;
    case "inco_ingredients":
      return <Utensils className={cls} strokeWidth={1.75} />;
    case "ghs_pictogram":
      return <ShieldAlert className={cls} strokeWidth={1.75} />;
    case "rfid_zone":
      return <Radio className={cls} strokeWidth={1.75} />;
    case "rich_text":
      return <Type className={cls} strokeWidth={1.75} />;
    case "shape_box":
      return <Square className={cls} strokeWidth={1.75} />;
    case "line":
      return <Minus className={cls} strokeWidth={1.75} />;
  }
}

/** Domain Components palette (click-to-insert & drag-and-drop) plus Active Layers stack. */
export function DomainComponentsTab() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const layers = useStudioStore((s) => s.document.layers);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const selectLayer = useStudioStore((s) => s.selectLayer);
  const duplicateSelectedLayers = useStudioStore((s) => s.duplicateSelectedLayers);
  const deleteSelectedLayers = useStudioStore((s) => s.deleteSelectedLayers);

  const handleInsertComponent = (componentId: DomainComponentId) => {
    const state = storeApi.getState();
    const result = buildDomainComponentInsertion(componentId, state.document, state.sampleData);
    state.setSampleData(result.nextSampleData);
    state.setDocument(result.nextDocument);
    state.selectLayer(result.layer.layer_id);
  };

  return (
    <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-3">
      <p className="text-[11px] text-[var(--text-muted)]">{t("componentsDragHint")}</p>

      {COMPONENT_GROUPS.map((group) => {
        const items = DOMAIN_COMPONENTS.filter((c) => c.group === group.id);
        return (
          <section key={group.id} className="flex flex-col gap-1.5">
            <h3 className="text-[10px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
              {t(group.titleKey)}
            </h3>
            <div className="grid grid-cols-2 gap-1.5">
              {items.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  draggable
                  data-testid={`domain-component-${item.id}`}
                  onClick={() => handleInsertComponent(item.id)}
                  onDragStart={(event) => {
                    event.dataTransfer.setData(ZETIK_COMPONENT_MIME, item.id);
                    event.dataTransfer.setData("text/plain", item.id);
                    event.dataTransfer.effectAllowed = "copy";
                  }}
                  className="flex cursor-grab flex-col items-start gap-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-2 text-left transition-colors hover:border-[var(--color-thermal-orange)] active:cursor-grabbing"
                >
                  <div className="flex w-full items-center justify-between gap-1">
                    <ComponentIcon id={item.id} />
                    <span className="rounded bg-[var(--surface-1)] px-1 py-0.5 font-mono text-[9px] font-semibold text-[var(--text-muted)]">
                      {item.badge}
                    </span>
                  </div>
                  <span className="line-clamp-2 text-[11px] font-medium leading-tight text-[var(--text-primary)]">
                    {t(item.labelKey)}
                  </span>
                </button>
              ))}
            </div>
          </section>
        );
      })}

      {/* Active Layers stack (kept visible for quick selection, duplication, and deletion) */}
      <section className="mt-1 flex flex-col gap-1.5 border-t border-[var(--border-subtle)] pt-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1.5">
            <span className="text-[11px] font-medium text-[var(--text-muted)]">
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
      </section>
    </div>
  );
}
