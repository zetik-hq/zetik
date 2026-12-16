import { useState } from "react";
import { Blocks, Database, LayoutTemplate, Layers, Puzzle } from "lucide-react";
import { useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { DomainComponentsTab } from "./DomainComponentsTab.js";
import { ErpVariablesTab } from "./ErpVariablesTab.js";
import { MasterFragmentsTab } from "./MasterFragmentsTab.js";
import { TemplatesGalleryTab } from "./TemplatesGalleryTab.js";

type LeftPanelTabId = "components" | "templates" | "fragments" | "variables";

const TABS: readonly {
  id: LeftPanelTabId;
  labelKey: "tabComponents" | "tabTemplates" | "tabFragments" | "tabVariables";
  Icon: typeof Blocks;
}[] = [
  { id: "components", labelKey: "tabComponents", Icon: Blocks },
  { id: "templates", labelKey: "tabTemplates", Icon: LayoutTemplate },
  { id: "fragments", labelKey: "tabFragments", Icon: Puzzle },
  { id: "variables", labelKey: "tabVariables", Icon: Database },
];

/**
 * Zetik Studio Left Panel:
 * - Domain Components palette (click & drag-and-drop) + Active Layers stack
 * - 25 Pre-Certified Templates Gallery (family filters & search)
 * - Master Fragments library (author, lock, inspect, insert)
 * - ERP Variables manager (define, edit, remove, quick-bind)
 */
export function StudioLeftPanel() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const [activeTab, setActiveTab] = useState<LeftPanelTabId>("components");

  return (
    <aside
      data-testid="studio-left-panel"
      className="flex h-full w-72 shrink-0 flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="flex items-center gap-2 border-b border-[var(--border-subtle)] px-3 py-2.5">
        <Layers className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
        <h2 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
          {t("leftPanelTitle")}
        </h2>
      </div>

      {/* Section tabs */}
      <div
        role="tablist"
        aria-label={t("leftPanelTitle")}
        className="grid grid-cols-4 border-b border-[var(--border-subtle)] bg-[var(--surface-2)] p-1"
      >
        {TABS.map(({ id, labelKey, Icon }) => {
          const isActive = activeTab === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={isActive}
              data-testid={`left-panel-tab-${id}`}
              onClick={() => setActiveTab(id)}
              className={`flex cursor-pointer flex-col items-center gap-0.5 rounded-[var(--radius-control)] px-1 py-1.5 text-[10px] font-medium transition-colors ${
                isActive
                  ? "bg-[var(--surface-1)] text-[var(--color-thermal-orange)] shadow-xs"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5" strokeWidth={1.75} />
              <span className="truncate">{t(labelKey)}</span>
            </button>
          );
        })}
      </div>

      {/* Active tab content */}
      {activeTab === "components" && <DomainComponentsTab />}
      {activeTab === "templates" && <TemplatesGalleryTab />}
      {activeTab === "fragments" && <MasterFragmentsTab />}
      {activeTab === "variables" && <ErpVariablesTab />}
    </aside>
  );
}
