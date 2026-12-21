import { useId, useState } from "react";
import { ChevronDown, ChevronRight, Lock } from "lucide-react";
import { Badge, Tabs, TabsContent, TabsList, TabsTrigger, useI18n } from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { isLayerLocked, type RightPanelTab } from "../../store/studio-store.js";
import { DlcFormulaWizardSection } from "./DlcFormulaWizardSection.js";
import { GeometryTypographySection } from "./GeometryTypographySection.js";
import { Gs1AuditTab } from "./Gs1AuditTab.js";
import { IncoAutoShrinkSection, IncoLegalFloorBanner } from "./IncoAutoShrinkSection.js";
import { RfidSection } from "./RfidSection.js";
import { SkuCatalogStepperSection } from "./SkuCatalogStepperSection.js";
import { ZplCodeTab } from "./ZplCodeTab.js";

export interface RightInspectorPanelProps {
  client?: WasmClient;
}

const UNDERLINE_TAB_CLASS =
  "whitespace-nowrap rounded-none border-b-2 border-transparent px-3 py-2.5 text-[11px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)] data-[state=active]:border-[var(--color-thermal-orange)] data-[state=active]:bg-transparent data-[state=active]:text-[var(--color-thermal-orange-text)] data-[state=active]:shadow-none";

/**
 * Full Zetik Studio Right Panel exposing three tabs:
 * - Inspector (geometry, typography, EU INCO floor, RFID, collapsible DLC Formula Wizard & SKU Data Stepping)
 * - GS1 Audit (live inline normative diagnostics replacing the floating drawer)
 * - ZPL Code (live local zetik-wasm ZPL II compilation with copy confirmation)
 */
export function RightInspectorPanel({ client }: RightInspectorPanelProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const masterFragments = useStudioStore((s) => s.masterFragments);
  const lockedFragmentAliases = useStudioStore((s) => s.lockedFragmentAliases);
  const activeTab = useStudioStore((s) => s.rightPanelTab);
  const setActiveTab = useStudioStore((s) => s.setRightPanelTab);
  const layers = document.layers;
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);

  const [formulaOpen, setFormulaOpen] = useState(false);
  const [dataOpen, setDataOpen] = useState(false);

  const formulaTriggerId = useId();
  const formulaPanelId = useId();
  const dataTriggerId = useId();
  const dataPanelId = useId();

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
      aria-label={t("inspectorTitle")}
      className="flex h-full w-80 shrink-0 flex-col border-l border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as RightPanelTab)}
        className="flex min-h-0 flex-1 flex-col"
      >
        <TabsList
          aria-label={t("inspectorTitle")}
          className="flex w-full shrink-0 items-stretch justify-between gap-0 rounded-none border-0 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] p-0 px-2"
        >
          <TabsTrigger
            value="inspector"
            data-testid="right-panel-tab-inspector"
            className={`flex-1 ${UNDERLINE_TAB_CLASS}`}
          >
            {t("tabInspector")}
          </TabsTrigger>
          <TabsTrigger
            value="audit"
            data-testid="right-panel-tab-audit"
            className={`flex-1 ${UNDERLINE_TAB_CLASS}`}
          >
            {t("tabGs1Audit")}
          </TabsTrigger>
          <TabsTrigger
            value="zpl"
            data-testid="right-panel-tab-zpl"
            className={`flex-1 ${UNDERLINE_TAB_CLASS}`}
          >
            {t("tabZplCode")}
          </TabsTrigger>
        </TabsList>

        {/* Persistent blocking Safety Red EU INCO 1169/2011 legal-floor banner */}
        <IncoLegalFloorBanner />

        {isSelectedLocked && (
          <div
            data-testid="inspector-locked-fragment-banner"
            className="mx-3 mt-2 flex items-center gap-2 rounded-[var(--radius-inner)] border border-[var(--color-industrial-amber)]/50 bg-[var(--color-industrial-amber)]/10 px-2.5 py-1.5 text-[11px] text-[var(--text-primary)]"
          >
            <Lock
              className="h-3.5 w-3.5 shrink-0 text-[var(--color-amber-text)]"
              strokeWidth={1.75}
            />
            <span>{t("lockedLayerBanner")}</span>
          </div>
        )}

        <TabsContent
          value="inspector"
          className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs data-[state=inactive]:hidden"
        >
          {selectedLayer && (
            <div className="flex items-center justify-between gap-2 border-b border-[var(--border-subtle)] pb-2">
              <span className="truncate font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                {selectedLayer.layer_id}
              </span>
              <Badge variant={isSelectedLocked ? "amber" : "thermal"}>
                {isSelectedLocked ? t("lockedBadge") : selectedLayer.type}
              </Badge>
            </div>
          )}

          <fieldset
            disabled={isSelectedLocked}
            className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0 disabled:opacity-60"
          >
            <GeometryTypographySection
              selectedLayer={selectedLayer}
              selectedCount={selectedLayerIds.length}
              onOpenFormulaWizard={() => setFormulaOpen(true)}
            />
            {selectedLayer?.type === "rich_text" && (
              <IncoAutoShrinkSection layer={selectedLayer} />
            )}
          </fieldset>

          <RfidSection {...(client !== undefined ? { client } : {})} />

          {/* Collapsible DLC Formula Wizard (keyboard & ARIA disclosure) */}
          <div
            data-testid="inspector-section-formula"
            className="flex flex-col rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)]/40"
          >
            <button
              id={formulaTriggerId}
              type="button"
              data-testid="inspector-toggle-formula"
              aria-expanded={formulaOpen}
              aria-controls={formulaPanelId}
              onClick={() => setFormulaOpen((open) => !open)}
              className="zetik-transition-fast flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-inner)] px-2.5 py-2 text-left text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
            >
              <span>{t("collapsibleFormulaTitle")}</span>
              {formulaOpen ? (
                <ChevronDown className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              ) : (
                <ChevronRight className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              )}
            </button>
            {formulaOpen && (
              <div
                id={formulaPanelId}
                role="region"
                aria-labelledby={formulaTriggerId}
                className="border-t border-[var(--border-subtle)] p-2.5"
              >
                <fieldset
                  disabled={isSelectedLocked}
                  className="m-0 flex min-w-0 flex-col gap-3 border-0 p-0 disabled:opacity-60"
                >
                  <DlcFormulaWizardSection selectedLayer={selectedLayer} />
                </fieldset>
              </div>
            )}
          </div>

          {/* Collapsible SKU Data Stepping (keyboard & ARIA disclosure) */}
          <div
            data-testid="inspector-section-data"
            className="flex flex-col rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)]/40"
          >
            <button
              id={dataTriggerId}
              type="button"
              data-testid="inspector-toggle-data"
              aria-expanded={dataOpen}
              aria-controls={dataPanelId}
              onClick={() => setDataOpen((open) => !open)}
              className="zetik-transition-fast flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-inner)] px-2.5 py-2 text-left text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
            >
              <span>{t("collapsibleDataTitle")}</span>
              {dataOpen ? (
                <ChevronDown className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              ) : (
                <ChevronRight className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              )}
            </button>
            {dataOpen && (
              <div
                id={dataPanelId}
                role="region"
                aria-labelledby={dataTriggerId}
                className="border-t border-[var(--border-subtle)] p-2.5"
              >
                <SkuCatalogStepperSection {...(client !== undefined ? { client } : {})} />
              </div>
            )}
          </div>
        </TabsContent>

        <TabsContent
          value="audit"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <Gs1AuditTab />
        </TabsContent>

        <TabsContent
          value="zpl"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <ZplCodeTab {...(client !== undefined ? { client } : {})} />
        </TabsContent>
      </Tabs>
    </aside>
  );
}
