import { useMemo, useState } from "react";
import { Tabs, TabsContent, TabsList, TabsTrigger, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { getTemplatesCatalog } from "../../lib/templates-catalog.js";
import { DomainComponentsTab } from "./DomainComponentsTab.js";
import { ErpVariablesTab } from "./ErpVariablesTab.js";
import { MasterFragmentsTab } from "./MasterFragmentsTab.js";
import { TemplatesGalleryTab } from "./TemplatesGalleryTab.js";

type LeftPanelTabId = "layers" | "fragments" | "variables" | "templates";

const UNDERLINE_TAB_CLASS =
  "whitespace-nowrap rounded-none border-b-2 border-transparent px-2 py-2.5 text-[11px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)] data-[state=active]:border-[var(--color-thermal-orange)] data-[state=active]:bg-transparent data-[state=active]:text-[var(--color-thermal-orange-text)] data-[state=active]:shadow-none";

/**
 * Zetik Studio Left Panel:
 * - Layers stack with pinned Live Variables panel beneath it
 * - Master Fragments library (author, lock, inspect, insert)
 * - ERP Variables manager (define, edit, remove, quick-bind)
 * - 25 Pre-Certified Templates Gallery (family filters & search)
 */
export function StudioLeftPanel() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const [activeTab, setActiveTab] = useState<LeftPanelTabId>("layers");
  const templateCount = useMemo(() => getTemplatesCatalog().templates.length, []);

  return (
    <aside
      data-testid="studio-left-panel"
      aria-label={t("leftPanelTitle")}
      className="flex h-full w-80 shrink-0 flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as LeftPanelTabId)}
        className="flex min-h-0 flex-1 flex-col"
      >
        <TabsList
          aria-label={t("leftPanelTitle")}
          className="flex w-full shrink-0 items-stretch justify-between gap-0 rounded-none border-0 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] p-0 px-2"
        >
          <TabsTrigger
            value="layers"
            data-testid="left-panel-tab-layers"
            className={UNDERLINE_TAB_CLASS}
          >
            {t("tabLayers")}
          </TabsTrigger>
          <TabsTrigger
            value="fragments"
            data-testid="left-panel-tab-fragments"
            className={UNDERLINE_TAB_CLASS}
          >
            {t("tabFragments")}
          </TabsTrigger>
          <TabsTrigger
            value="variables"
            data-testid="left-panel-tab-variables"
            className={UNDERLINE_TAB_CLASS}
          >
            {t("tabVariables")}
          </TabsTrigger>
          <TabsTrigger
            value="templates"
            data-testid="left-panel-tab-templates"
            className={UNDERLINE_TAB_CLASS}
          >
            {t("tabTemplatesCount", { count: templateCount })}
          </TabsTrigger>
        </TabsList>

        <TabsContent
          value="layers"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <DomainComponentsTab />
        </TabsContent>
        <TabsContent
          value="fragments"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <MasterFragmentsTab />
        </TabsContent>
        <TabsContent
          value="variables"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <ErpVariablesTab />
        </TabsContent>
        <TabsContent
          value="templates"
          className="flex min-h-0 flex-1 flex-col overflow-hidden data-[state=inactive]:hidden"
        >
          <TemplatesGalleryTab />
        </TabsContent>
      </Tabs>
    </aside>
  );
}
