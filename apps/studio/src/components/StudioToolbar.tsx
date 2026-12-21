import { Fragment, useRef, type KeyboardEvent, type ReactNode } from "react";
import {
  Barcode,
  Grid2x2,
  Minus,
  QrCode,
  Radio,
  ScanBarcode,
  ShieldAlert,
  Square,
  Type,
  Utensils,
} from "lucide-react";
import {
  Badge,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  useI18n,
} from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import {
  DOMAIN_COMPONENTS,
  ZETIK_COMPONENT_MIME,
  buildDomainComponentInsertion,
  type DomainComponentGroup,
  type DomainComponentId,
} from "../lib/domain-components.js";
import { useStudioStore, useStudioStoreApi } from "../store/StudioStoreProvider.js";

const COMPONENT_GROUPS: readonly DomainComponentGroup[] = [
  "barcodes",
  "regulatory",
  "layout",
];

function ComponentGlyph({ id }: { id: DomainComponentId }) {
  const cls = "h-4 w-4 shrink-0";
  switch (id) {
    case "gs1_datamatrix":
      return <Grid2x2 className={cls} strokeWidth={1.75} />;
    case "qr_digital_link":
      return <QrCode className={cls} strokeWidth={1.75} />;
    case "pallet_gs1_128":
      return <Barcode className={cls} strokeWidth={1.75} />;
    case "itf14":
      return <ScanBarcode className={cls} strokeWidth={1.75} />;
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

export interface StudioToolbarProps {
  /** When true (Four-Eyes governance view), insertion buttons are disabled. */
  isGovernance: boolean;
  /** Right-aligned action cluster (Drafts/Import/.zetik.json, Four-Eyes toggle, Print/Export). */
  actions?: ReactNode;
}

/**
 * Secondary Studio IDE toolbar hosting:
 * - Left: active document filename + real IR version/local-draft badge
 * - Center: keyboard-navigable domain-component insertion strip with tooltips and drag-and-drop
 * - Right: persistence, Four-Eyes validation, and Print/Export actions
 */
export function StudioToolbar({ isGovernance, actions }: StudioToolbarProps) {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const documentName = useStudioStore((s) => s.documentName);
  const irVersion = useStudioStore((s) => s.document.ir_version);
  const toolbarRef = useRef<HTMLDivElement | null>(null);

  const handleInsertComponent = (componentId: DomainComponentId) => {
    if (isGovernance) {
      return;
    }
    const state = storeApi.getState();
    const result = buildDomainComponentInsertion(componentId, state.document, state.sampleData);
    state.setSampleData(result.nextSampleData);
    state.setDocument(result.nextDocument);
    state.selectLayer(result.layer.layer_id);
  };

  const handleToolbarKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (
      event.key !== "ArrowRight" &&
      event.key !== "ArrowLeft" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    const buttons = Array.from(
      toolbarRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [],
    );
    if (buttons.length === 0) {
      return;
    }
    const currentIndex = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (currentIndex === -1) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    let nextIndex = currentIndex;
    if (event.key === "ArrowRight") {
      nextIndex = (currentIndex + 1) % buttons.length;
    } else if (event.key === "ArrowLeft") {
      nextIndex = (currentIndex - 1 + buttons.length) % buttons.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = buttons.length - 1;
    }
    buttons[nextIndex]?.focus();
  };

  return (
    <TooltipProvider delayDuration={180}>
      <div
        data-testid="studio-secondary-toolbar"
        className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-1.5"
      >
        {/* Left: document name and real IR version badge */}
        <div className="flex min-w-0 items-center gap-2">
          <span
            data-testid="studio-document-name"
            title={documentName}
            className="max-w-[180px] truncate font-mono text-xs font-medium text-[var(--text-primary)]"
          >
            {documentName}
          </span>
          <Badge
            data-testid="studio-status-badge"
            variant="neutral"
            className="shrink-0 whitespace-nowrap text-[11px]"
          >
            {t("statusDraftVersion", { version: irVersion })}
          </Badge>
        </div>

        {/* Center: domain-component insertion strip */}
        <div
          ref={toolbarRef}
          role="toolbar"
          aria-label={t("componentToolbarLabel")}
          data-testid="studio-component-toolbar"
          onKeyDown={handleToolbarKeyDown}
          className="inline-flex flex-wrap items-center gap-0.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-0.5"
        >
          {COMPONENT_GROUPS.map((groupId, groupIndex) => {
            const items = DOMAIN_COMPONENTS.filter((item) => item.group === groupId);
            return (
              <Fragment key={groupId}>
                {groupIndex > 0 && (
                  <span
                    aria-hidden="true"
                    className="mx-0.5 h-5 w-px bg-[var(--border-subtle)]"
                  />
                )}
                {items.map((item) => {
                  const label = t(item.labelKey);
                  return (
                    <Tooltip key={item.id}>
                      <TooltipTrigger asChild>
                        <button
                          type="button"
                          draggable={!isGovernance}
                          disabled={isGovernance}
                          data-testid={`domain-component-${item.id}`}
                          aria-label={label}
                          onClick={() => handleInsertComponent(item.id)}
                          onDragStart={(event) => {
                            if (isGovernance) {
                              event.preventDefault();
                              return;
                            }
                            event.dataTransfer.setData(ZETIK_COMPONENT_MIME, item.id);
                            event.dataTransfer.setData("text/plain", item.id);
                            event.dataTransfer.effectAllowed = "copy";
                          }}
                          className="zetik-transition-fast zetik-press inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-[var(--radius-control)] border border-transparent text-[var(--text-secondary)] hover:border-[var(--color-thermal-orange)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-40"
                        >
                          <ComponentGlyph id={item.id} />
                        </button>
                      </TooltipTrigger>
                      <TooltipContent side="bottom">
                        <span className="font-medium">{label}</span>
                        <span className="ml-1.5 font-mono text-[10px] text-[var(--text-muted)]">
                          {item.badge}
                        </span>
                      </TooltipContent>
                    </Tooltip>
                  );
                })}
              </Fragment>
            );
          })}
        </div>

        {/* Right: persistence actions, Four-Eyes Validation, and Print / Export */}
        <div className="flex flex-wrap items-center gap-1.5">{actions}</div>
      </div>
    </TooltipProvider>
  );
}
