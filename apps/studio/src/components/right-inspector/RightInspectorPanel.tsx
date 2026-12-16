import { useState } from "react";
import { Lock, SlidersHorizontal } from "lucide-react";
import { Badge, Tabs, TabsContent, TabsList, TabsTrigger, useI18n } from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { isLayerLocked } from "../../store/studio-store.js";
import { DlcFormulaWizardSection } from "./DlcFormulaWizardSection.js";
import { GeometryTypographySection } from "./GeometryTypographySection.js";
import { IncoAutoShrinkSection, IncoLegalFloorBanner } from "./IncoAutoShrinkSection.js";
import { RfidSection } from "./RfidSection.js";
import { SkuCatalogStepperSection } from "./SkuCatalogStepperSection.js";

export interface RightInspectorPanelProps {
  client?: WasmClient;
}

type InspectorTab = "properties" | "formula" | "data";

/**
 * Full Zetik Studio Right Inspector combining Exact Millimeter Geometry & Typography,
 * Auto-Shrink & EU INCO 1169/2011 Legal Floor enforcement, Visual DLC Formula Wizard,
 * and CSV/JSON ERP SKU Catalog stepping.
 */
export function RightInspectorPanel({ client }: RightInspectorPanelProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const masterFragments = useStudioStore((s) => s.masterFragments);
  const lockedFragmentAliases = useStudioStore((s) => s.lockedFragmentAliases);
  const layers = document.layers;
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const [activeTab, setActiveTab] = useState<InspectorTab>("properties");

  const selectedLayer =
    selectedLayerIds.length === 1
      ? layers.find((layer) => layer.layer_id === selectedLayerIds[0])
      : undefined;

  const isSelectedLocked =
    selectedLayerIds.length > 0 &&
    selectedLayerIds.every((id) =>
      isLayerLocked({ document, masterFragments, lockedFragmentAliases }, id),
    );

  return (
    <aside
      data-testid="studio-right-panel"
      className="flex h-full w-80 shrink-0 flex-col border-l border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-3 py-2.5">
        <div className="flex items-center gap-2">
          <SlidersHorizontal className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
          <h2 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
            {t("inspectorTitle")}
          </h2>
        </div>
        {selectedLayer && (
          <Badge variant={isSelectedLocked ? "amber" : "thermal"}>
            {isSelectedLocked ? "locked" : selectedLayer.type}
          </Badge>
        )}
      </div>

      {/* Persistent blocking Safety Red EU INCO 1169/2011 legal-floor banner */}
      <IncoLegalFloorBanner />

      {isSelectedLocked && (
        <div
          data-testid="inspector-locked-fragment-banner"
          className="mx-3 mt-2 flex items-center gap-2 rounded-[var(--radius-inner)] border border-[var(--color-industrial-amber)]/50 bg-[var(--color-industrial-amber)]/10 px-2.5 py-1.5 text-[11px] text-[var(--text-primary)]"
        >
          <Lock className="h-3.5 w-3.5 shrink-0 text-[var(--color-industrial-amber)]" strokeWidth={1.75} />
          <span>Locked Master Fragment layer. Unlock the fragment in the Fragments tab to edit.</span>
        </div>
      )}

      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as InspectorTab)}
        className="flex min-h-0 flex-1 flex-col"
      >
        <div className="border-b border-[var(--border-subtle)] px-3 py-2">
          <TabsList className="grid w-full grid-cols-3">
            <TabsTrigger value="properties">{t("tabProperties")}</TabsTrigger>
            <TabsTrigger value="formula">{t("tabFormula")}</TabsTrigger>
            <TabsTrigger value="data">{t("tabDataSkus")}</TabsTrigger>
          </TabsList>
        </div>

        <TabsContent
          value="properties"
          className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
        >
          <fieldset
            disabled={isSelectedLocked}
            className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0 disabled:opacity-60"
          >
            <GeometryTypographySection
              selectedLayer={selectedLayer}
              selectedCount={selectedLayerIds.length}
              onOpenFormulaWizard={() => setActiveTab("formula")}
            />
            {selectedLayer?.type === "rich_text" && (
              <IncoAutoShrinkSection layer={selectedLayer} />
            )}
          </fieldset>
          <RfidSection {...(client !== undefined ? { client } : {})} />
        </TabsContent>

        <TabsContent
          value="formula"
          className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
        >
          <fieldset
            disabled={isSelectedLocked}
            className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0 disabled:opacity-60"
          >
            <DlcFormulaWizardSection selectedLayer={selectedLayer} />
          </fieldset>
        </TabsContent>

        <TabsContent
          value="data"
          className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
        >
          <SkuCatalogStepperSection {...(client !== undefined ? { client } : {})} />
        </TabsContent>
      </Tabs>
    </aside>
  );
}
