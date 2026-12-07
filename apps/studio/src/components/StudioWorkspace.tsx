import { useEffect, useState, type DragEvent, type ReactNode } from "react";
import type { WasmClient } from "@zetik/wasm-client";
import { useStudioPersistence } from "../hooks/use-studio-persistence.js";
import { useStudioWasm } from "../hooks/use-studio-wasm.js";
import type { BinaryDownloader } from "../lib/exporters.js";
import type { StudioPersistenceAdapter } from "../lib/indexeddb.js";
import { readFileAsText } from "../lib/zetik-file.js";
import { useStudioStoreApi } from "../store/StudioStoreProvider.js";
import { DiagnosticsDrawer } from "./DiagnosticsDrawer.js";
import { StudioLeftPanel } from "./left-panel/StudioLeftPanel.js";
import { RightInspectorPanel } from "./right-inspector/RightInspectorPanel.js";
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
  /** Optional top-bar action slot override (defaults to #41 persistence & export controls). */
  topBarActions?: ReactNode;
  /** Optional left panel replacement for #39 (Component library & 25-template gallery). */
  leftPanel?: ReactNode;
  /** Optional right inspector replacement for #40 (Geometry editor, INCO floor, SKU stepping). */
  rightPanel?: ReactNode;
}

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
  topBarActions,
  leftPanel,
  rightPanel,
}: StudioWorkspaceProps) {
  useStudioWasm(client);
  const persistenceController = useStudioPersistence(persistence, binaryDownloader);
  const [isDraggingFile, setIsDraggingFile] = useState(false);
  const storeApi = useStudioStoreApi();

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (isEditableTarget(event.target)) {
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
        if (state.diagnosticsOpen) {
          state.setDiagnosticsOpen(false);
        } else if (state.selectedLayerIds.length > 0) {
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
  }, [storeApi]);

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

  const resolvedTopBarActions = topBarActions ?? (
    <StudioPersistenceActions
      client={client}
      controller={persistenceController}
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
      <StudioTopBar extraActions={resolvedTopBarActions} />
      <StudioFileDropOverlay
        isDraggingFile={isDraggingFile}
        notice={persistenceController.notice}
        error={persistenceController.error}
        onDismissNotice={persistenceController.dismissNotice}
        onDismissError={persistenceController.dismissError}
      />
      <main className="flex min-h-0 flex-1 overflow-hidden">
        {leftPanel ?? <StudioLeftPanel />}
        <ThermalCanvasViewport />
        {rightPanel ?? <RightInspectorPanel client={client} />}
      </main>
      <DiagnosticsDrawer />
    </div>
  );
}
