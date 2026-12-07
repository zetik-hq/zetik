import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { createStudioStore, MAX_HISTORY_SNAPSHOTS } from "./studio-store.js";

describe("StudioStore", () => {
  it("initializes with sample document, 300 dpi, empty selection, and snap enabled", () => {
    const store = createStudioStore();
    const state = store.getState();

    expect(state.document.id).toBe(SAMPLE_LABEL_DOCUMENT.id);
    expect(state.dpi).toBe(300);
    expect(state.selectedLayerIds).toEqual([]);
    expect(state.snapToGrid).toBe(true);
    expect(state.gridSizeUm).toBe(1_000);
    expect(state.zoom).toBe(1);
    expect(state.past).toHaveLength(0);
    expect(state.future).toHaveLength(0);
  });

  it("coalesces continuous drag updates into a single Undo/Redo history entry on commitGesture", () => {
    const store = createStudioStore();
    store.getState().selectLayer("inco_text");

    const originalLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(originalLayer?.type).toBe("rich_text");
    const initialX = originalLayer && originalLayer.type === "rich_text" ? originalLayer.x_um : 0;

    // Simulate a 3-step pointer drag gesture.
    store.getState().beginGesture();
    store.getState().translateSelectedLayersTransient(1_000, 0);
    store.getState().translateSelectedLayersTransient(2_000, 0);
    store.getState().translateSelectedLayersTransient(3_000, 1_000);
    expect(store.getState().past).toHaveLength(0);

    store.getState().commitGesture();

    expect(store.getState().past).toHaveLength(1);
    const movedLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(movedLayer && movedLayer.type === "rich_text" ? movedLayer.x_um : 0).toBe(
      initialX + 6_000,
    );

    // A single undo reverts the entire drag gesture.
    store.getState().undo();
    const undoneLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(undoneLayer && undoneLayer.type === "rich_text" ? undoneLayer.x_um : 0).toBe(initialX);
    expect(store.getState().future).toHaveLength(1);

    // Redo restores the committed position.
    store.getState().redo();
    const redoneLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(redoneLayer && redoneLayer.type === "rich_text" ? redoneLayer.x_um : 0).toBe(
      initialX + 6_000,
    );
  });

  it("bounds the Undo/Redo stack to 50 immutable snapshots", () => {
    const store = createStudioStore();
    store.getState().selectLayer("inco_text");

    for (let i = 0; i < MAX_HISTORY_SNAPSHOTS + 15; i += 1) {
      store.getState().nudgeSelectedLayers(1_000, 0);
    }

    expect(store.getState().past).toHaveLength(MAX_HISTORY_SNAPSHOTS);

    for (let i = 0; i < MAX_HISTORY_SNAPSHOTS + 5; i += 1) {
      store.getState().undo();
    }

    expect(store.getState().past).toHaveLength(0);
    expect(store.getState().future).toHaveLength(MAX_HISTORY_SNAPSHOTS);
  });

  it("supports duplicating and deleting selected layers with Undo recovery", () => {
    const store = createStudioStore();
    const initialCount = store.getState().document.layers.length;

    store.getState().selectLayer("inco_text");
    store.getState().duplicateSelectedLayers();

    expect(store.getState().document.layers).toHaveLength(initialCount + 1);
    expect(store.getState().selectedLayerIds).toEqual(["inco_text_copy"]);

    store.getState().deleteSelectedLayers();
    expect(store.getState().document.layers).toHaveLength(initialCount);
    expect(store.getState().selectedLayerIds).toEqual([]);

    store.getState().undo();
    expect(store.getState().document.layers).toHaveLength(initialCount + 1);
  });
});
