import { useEffect, type ReactNode } from "react";
import type { WasmClient } from "@zetik/wasm-client";
import { useStudioWasm } from "../hooks/use-studio-wasm.js";
import { useStudioStoreApi } from "../store/StudioStoreProvider.js";
import { DiagnosticsDrawer } from "./DiagnosticsDrawer.js";
import { LeftPanelSlot } from "./LeftPanelSlot.js";
import { RightInspectorSlot } from "./RightInspectorSlot.js";
import { StudioTopBar } from "./StudioTopBar.js";
import { ThermalCanvasViewport } from "./ThermalCanvasViewport.js";

export interface StudioWorkspaceProps {
  client: WasmClient;
  /** Optional top-bar action slot for #41 (Save, Import/Export, Printer downloads). */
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
  topBarActions,
  leftPanel,
  rightPanel,
}: StudioWorkspaceProps) {
  useStudioWasm(client);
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

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-[var(--surface-0)] text-[var(--text-primary)]">
      <StudioTopBar extraActions={topBarActions} />
      <main className="flex min-h-0 flex-1 overflow-hidden">
        {leftPanel ?? <LeftPanelSlot />}
        <ThermalCanvasViewport />
        {rightPanel ?? <RightInspectorSlot client={client} />}
      </main>
      <DiagnosticsDrawer />
    </div>
  );
}
