import { useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { Badge, Tabs, TabsContent, TabsList, TabsTrigger, useI18n } from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { DlcFormulaWizardSection } from "./DlcFormulaWizardSection.js";
import { GeometryTypographySection } from "./GeometryTypographySection.js";
import { IncoAutoShrinkSection, IncoLegalFloorBanner } from "./IncoAutoShrinkSection.js";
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
  const layers = useStudioStore((s) => s.document.layers);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const [activeTab, setActiveTab] = useState<InspectorTab>("properties");

  const selectedLayer =
    selectedLayerIds.length === 1
      ? layers.find((layer) => layer.layer_id === selectedLayerIds[0])
      : undefined;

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
        {selectedLayer && <Badge variant="thermal">{selectedLayer.type}</Badge>}
      </div>

      {/* Persistent blocking Safety Red EU INCO 1169/2011 legal-floor banner */}
      <IncoLegalFloorBanner />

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
          <GeometryTypographySection
            selectedLayer={selectedLayer}
            selectedCount={selectedLayerIds.length}
            onOpenFormulaWizard={() => setActiveTab("formula")}
          />
          {selectedLayer?.type === "rich_text" && (
            <IncoAutoShrinkSection layer={selectedLayer} />
          )}
        </TabsContent>

        <TabsContent
          value="formula"
          className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
        >
          <DlcFormulaWizardSection selectedLayer={selectedLayer} />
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
