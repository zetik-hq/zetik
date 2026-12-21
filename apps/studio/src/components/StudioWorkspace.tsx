import { useEffect, useState, type DragEvent, type ReactNode } from "react";
import { ArrowLeft, ShieldCheck } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import type { LabelDocument, WasmClient } from "@zetik/wasm-client";
import { useStudioPersistence } from "../hooks/use-studio-persistence.js";
import { GOVERNANCE_DICTIONARY } from "../i18n/governance-dictionary.js";
import { GovernanceScreen } from "./governance/GovernanceScreen.js";
import { useStudioWasm } from "../hooks/use-studio-wasm.js";
import type { BinaryDownloader } from "../lib/exporters.js";
import type { StudioPersistenceAdapter } from "../lib/indexeddb.js";
import { readFileAsText } from "../lib/zetik-file.js";
import { useStudioStoreApi } from "../store/StudioStoreProvider.js";
import { StudioLeftPanel } from "./left-panel/StudioLeftPanel.js";
import { RightInspectorPanel } from "./right-inspector/RightInspectorPanel.js";
import { StudioStatusBar } from "./StudioStatusBar.js";
import { StudioToolbar } from "./StudioToolbar.js";
import { StudioTopBar } from "./StudioTopBar.js";
import { ThermalCanvasViewport } from "./ThermalCanvasViewport.js";
import { StudioFileDropOverlay } from "./persistence/StudioFileDropOverlay.js";
import { StudioPersistenceActions } from "./persistence/StudioPersistenceActions.js";

export interface StudioWorkspaceProps {
  client: WasmClient;
  /** Optional IndexedDB persistence adapter override for testing. */
  persistence?: StudioPersistenceAdapter;
  /** Optional binary download hook override for testing. */
  binaryDownloader?: BinaryDownloader;
  /** Optional documentation site origin from `VITE_DOCS_URL` (hidden when unset). */
  docsUrl?: string;
  /** Optional top-bar action slot override (defaults to #41 persistence & export controls). */
  topBarActions?: ReactNode;
  /** Optional left panel replacement for #39 (Component library & 25-template gallery). */
  leftPanel?: ReactNode;
  /** Optional right inspector replacement for #40 (Geometry editor, INCO floor, SKU stepping). */
  rightPanel?: ReactNode;
  /**
   * Stable factory for the worker client Screen 2 owns while it is open.
   * Without it, Screen 2 shares `client`.
   */
  createGovernanceClient?: () => WasmClient;
}

export type StudioScreen = "design" | "governance";

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    target.isContentEditable
  );
}

/** Main 3-column Zetik Studio workspace with keyboard shortcuts and extensible panel slots. */
export function StudioWorkspace({
  client,
  persistence,
  binaryDownloader,
  docsUrl,
  topBarActions,
  leftPanel,
  rightPanel,
  createGovernanceClient,
}: StudioWorkspaceProps) {
  useStudioWasm(client);
  const { locale, t } = useI18n(GOVERNANCE_DICTIONARY);
  const persistenceController = useStudioPersistence(persistence, binaryDownloader, locale);
  const [isDraggingFile, setIsDraggingFile] = useState(false);
  const [activeScreen, setActiveScreen] = useState<StudioScreen>("design");
  const [baseline, setBaseline] = useState<LabelDocument | null>(null);
  const storeApi = useStudioStoreApi();

  useEffect(() => {
    if (activeScreen !== "design") {
      // Layer shortcuts would edit a label the reviewer cannot see on Screen 2.
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || isEditableTarget(event.target)) {
        return;
      }

      const state = storeApi.getState();
      const mod = event.metaKey || event.ctrlKey;

      if (mod && event.key.toLowerCase() === "z") {
        event.preventDefault();
        if (event.shiftKey) {
          state.redo();
        } else {
          state.undo();
        }
        return;
      }

      if (mod && event.key.toLowerCase() === "y") {
        event.preventDefault();
        state.redo();
        return;
      }

      if (mod && event.key.toLowerCase() === "d") {
        if (state.selectedLayerIds.length > 0) {
          event.preventDefault();
          state.duplicateSelectedLayers();
        }
        return;
      }

      if (event.key === "Escape") {
        if (state.selectedLayerIds.length > 0) {
          state.clearSelection();
        }
        return;
      }

      if (state.selectedLayerIds.length === 0) {
        return;
      }

      if (event.key === "Delete" || event.key === "Backspace") {
        event.preventDefault();
        state.deleteSelectedLayers();
        return;
      }

      const stepUm = event.shiftKey ? state.gridSizeUm * 5 : state.gridSizeUm;
      switch (event.key) {
        case "ArrowLeft":
          event.preventDefault();
          state.nudgeSelectedLayers(-stepUm, 0);
          break;
        case "ArrowRight":
          event.preventDefault();
          state.nudgeSelectedLayers(stepUm, 0);
          break;
        case "ArrowUp":
          event.preventDefault();
          state.nudgeSelectedLayers(0, -stepUm);
          break;
        case "ArrowDown":
          event.preventDefault();
          state.nudgeSelectedLayers(0, stepUm);
          break;
        default:
          break;
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [storeApi, activeScreen]);

  const isGovernance = activeScreen === "governance";

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    const types = event.dataTransfer?.types;
    if (types && Array.from(types).includes("Files")) {
      event.preventDefault();
      setIsDraggingFile(true);
    }
  };

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (event.currentTarget === event.target) {
      setIsDraggingFile(false);
    }
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    setIsDraggingFile(false);
    const file = event.dataTransfer?.files?.[0];
    if (!file) {
      return;
    }
    event.preventDefault();
    void readFileAsText(file).then((text) =>
      persistenceController.importZetikJsonText(text, file.name),
    );
  };

  const governanceButton = (
    <Button
      type="button"
      size="sm"
      variant={isGovernance ? "outline" : "secondary"}
      data-testid="studio-governance-button"
      onClick={() => setActiveScreen(isGovernance ? "design" : "governance")}
      className={
        isGovernance
          ? "zetik-transition-fast zetik-press h-7 border-[var(--color-thermal-orange)] px-2.5 text-[var(--text-primary)]"
          : "zetik-transition-fast zetik-press h-7 px-2.5"
      }
    >
      {isGovernance ? (
        <ArrowLeft className="h-3.5 w-3.5" strokeWidth={1.75} />
      ) : (
        <ShieldCheck className="h-3.5 w-3.5" strokeWidth={1.75} />
      )}
      <span>{isGovernance ? t("backToDesignButton") : t("openGovernanceButton")}</span>
    </Button>
  );

  const toolbarActions = (
    <StudioPersistenceActions
      client={client}
      controller={persistenceController}
      compact
      governanceAction={governanceButton}
      {...(binaryDownloader !== undefined ? { binaryDownloader } : {})}
    />
  );

  return (
    <div
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className="flex h-screen flex-col overflow-hidden bg-[var(--surface-0)] text-[var(--text-primary)]"
    >
      <StudioTopBar
        isGovernance={isGovernance}
        onOpenAudit={() => {
          setActiveScreen("design");
          storeApi.getState().setRightPanelTab("audit");
        }}
        {...(topBarActions !== undefined ? { extraActions: topBarActions } : {})}
        {...(docsUrl !== undefined ? { docsUrl } : {})}
      />
      <StudioToolbar isGovernance={isGovernance} actions={toolbarActions} />
      <StudioFileDropOverlay
        isDraggingFile={isDraggingFile}
        notice={persistenceController.notice}
        error={persistenceController.error}
        templateWarning={persistenceController.templateWarning}
        onDismissNotice={persistenceController.dismissNotice}
        onDismissError={persistenceController.dismissError}
        onDismissTemplateWarning={persistenceController.dismissTemplateWarning}
      />
      {!isGovernance ? (
        <main
          id="studio-screen-design"
          aria-label={t("screenDesign")}
          className="flex min-h-0 flex-1 overflow-hidden"
        >
          {leftPanel ?? <StudioLeftPanel />}
          <ThermalCanvasViewport />
          {rightPanel ?? <RightInspectorPanel client={client} />}
        </main>
      ) : (
        <main
          id="studio-screen-governance"
          aria-labelledby="governance-title"
          className="flex min-h-0 flex-1 overflow-hidden"
        >
          <GovernanceScreen
            client={client}
            {...(createGovernanceClient !== undefined ? { createClient: createGovernanceClient } : {})}
            baseline={baseline}
            onCaptureBaseline={() => setBaseline(structuredClone(storeApi.getState().document))}
          />
        </main>
      )}
      <StudioStatusBar />
    </div>
  );
}
