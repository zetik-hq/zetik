import { createStore, type StoreApi } from "zustand/vanilla";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type CanvasSpec,
  type LabelAuditReport,
  type LabelDocument,
  type LabelLayer,
  type PreviewFrameResult,
  type SupportedDpi,
  type ValidationProfile,
} from "@zetik/wasm-client";
import {
  duplicateLayer,
  resizeLayer,
  translateLayer,
  type ResizeHandle,
} from "../lib/geometry.js";

export const MAX_HISTORY_SNAPSHOTS = 50;
export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 4.0;
export const ZOOM_STEP = 0.25;

export type DocumentStatus = "draft_local";

export interface StudioInitialState {
  document?: LabelDocument;
  sampleData?: Record<string, unknown>;
  documentName?: string;
  dpi?: SupportedDpi;
}

export interface StudioState {
  // Active IR document & external UI metadata (kept outside LabelDocument for serde deny_unknown_fields)
  document: LabelDocument;
  sampleData: Record<string, unknown>;
  documentName: string;
  documentStatus: DocumentStatus;
  isDirty: boolean;

  // Selection
  selectedLayerIds: string[];

  // Thermal preview & viewport controls
  dpi: SupportedDpi;
  validationProfile: ValidationProfile;
  zoom: number;
  panX: number;
  panY: number;
  snapToGrid: boolean;
  gridSizeUm: number;

  // Live Wasm engine state
  previewFrame: PreviewFrameResult | null;
  auditReport: LabelAuditReport | null;
  engineError: string | null;
  isRendering: boolean;
  diagnosticsOpen: boolean;

  // Bounded immutable Undo/Redo stack + gesture coalescing
  past: LabelDocument[];
  future: LabelDocument[];
  gestureBaseDocument: LabelDocument | null;

  // Selection actions
  selectLayer: (layerId: string, additive?: boolean) => void;
  selectLayers: (layerIds: string[]) => void;
  clearSelection: () => void;

  // Atomic document mutations (push to Undo stack)
  setDocument: (nextDocument: LabelDocument) => void;
  loadDocument: (
    nextDocument: LabelDocument,
    nextSampleData?: Record<string, unknown>,
    nextName?: string,
  ) => void;
  updateCanvas: (patch: Partial<CanvasSpec>) => void;
  addLayer: (layer: LabelLayer, selectNew?: boolean) => void;
  updateLayer: (layerId: string, updater: (layer: LabelLayer) => LabelLayer) => void;
  nudgeSelectedLayers: (dxUm: number, dyUm: number) => void;
  duplicateSelectedLayers: () => void;
  deleteSelectedLayers: () => void;

  // Continuous pointer gesture coalescing
  beginGesture: () => void;
  updateDocumentTransient: (updater: (doc: LabelDocument) => LabelDocument) => void;
  translateSelectedLayersTransient: (dxUm: number, dyUm: number) => void;
  resizeLayerTransient: (
    layerId: string,
    handle: ResizeHandle,
    dxUm: number,
    dyUm: number,
  ) => void;
  commitGesture: () => void;
  cancelGesture: () => void;

  // History actions
  undo: () => void;
  redo: () => void;

  // Viewport, DPI & data actions
  setDpi: (dpi: SupportedDpi) => void;
  setValidationProfile: (profile: ValidationProfile) => void;
  setComputedExpression: (name: string, expression: string) => void;
  setZoom: (zoom: number) => void;
  zoomIn: () => void;
  zoomOut: () => void;
  resetViewport: () => void;
  setPan: (panX: number, panY: number) => void;
  toggleSnapToGrid: () => void;
  setGridSizeUm: (gridSizeUm: number) => void;
  setSampleData: (data: Record<string, unknown>) => void;
  setDocumentName: (name: string) => void;
  setDiagnosticsOpen: (open: boolean) => void;

  // Live Wasm result sync
  setEngineRendering: (isRendering: boolean) => void;
  setEngineResult: (frame: PreviewFrameResult, audit: LabelAuditReport) => void;
  setEngineError: (message: string | null, audit?: LabelAuditReport) => void;
}

export type StudioStore = StoreApi<StudioState>;

function clampZoom(value: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, Math.round(value * 100) / 100));
}

function pushBounded(stack: readonly LabelDocument[], snapshot: LabelDocument): LabelDocument[] {
  const next = [...stack, structuredClone(snapshot)];
  if (next.length > MAX_HISTORY_SNAPSHOTS) {
    return next.slice(next.length - MAX_HISTORY_SNAPSHOTS);
  }
  return next;
}

function pruneSelection(selectedIds: readonly string[], doc: LabelDocument): string[] {
  const validIds = new Set(doc.layers.map((layer) => layer.layer_id));
  return selectedIds.filter((id) => validIds.has(id));
}

function documentsEqual(a: LabelDocument, b: LabelDocument): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** Creates an isolated Zustand v5 Studio store instance. */
export function createStudioStore(initial: StudioInitialState = {}): StudioStore {
  const initialDoc = structuredClone(initial.document ?? SAMPLE_LABEL_DOCUMENT);
  const initialData: Record<string, unknown> = structuredClone(
    initial.sampleData ?? { ...SAMPLE_LABEL_DATA },
  );

  return createStore<StudioState>((set, get) => ({
    document: initialDoc,
    sampleData: initialData,
    documentName: initial.documentName ?? "GS1-128 Logistics Label",
    documentStatus: "draft_local",
    isDirty: false,

    selectedLayerIds: [],

    dpi: initial.dpi ?? 300,
    validationProfile: "standard",
    zoom: 1,
    panX: 0,
    panY: 0,
    snapToGrid: true,
    gridSizeUm: 1_000,

    previewFrame: null,
    auditReport: null,
    engineError: null,
    isRendering: false,
    diagnosticsOpen: false,

    past: [],
    future: [],
    gestureBaseDocument: null,

    selectLayer: (layerId, additive = false) =>
      set((state) => {
        const exists = state.document.layers.some((layer) => layer.layer_id === layerId);
        if (!exists) {
          return state;
        }
        if (!additive) {
          return { selectedLayerIds: [layerId] };
        }
        const alreadySelected = state.selectedLayerIds.includes(layerId);
        return {
          selectedLayerIds: alreadySelected
            ? state.selectedLayerIds.filter((id) => id !== layerId)
            : [...state.selectedLayerIds, layerId],
        };
      }),

    selectLayers: (layerIds) =>
      set((state) => ({
        selectedLayerIds: pruneSelection(layerIds, state.document),
      })),

    clearSelection: () => set({ selectedLayerIds: [] }),

    setDocument: (nextDocument) =>
      set((state) => {
        const clonedNext = structuredClone(nextDocument);
        if (documentsEqual(state.document, clonedNext)) {
          return state;
        }
        return {
          document: clonedNext,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
          selectedLayerIds: pruneSelection(state.selectedLayerIds, clonedNext),
        };
      }),

    loadDocument: (nextDocument, nextSampleData, nextName) =>
      set((state) => ({
        document: structuredClone(nextDocument),
        sampleData: nextSampleData ? structuredClone(nextSampleData) : state.sampleData,
        documentName: nextName ?? state.documentName,
        selectedLayerIds: [],
        past: [],
        future: [],
        gestureBaseDocument: null,
        isDirty: false,
      })),

    updateCanvas: (patch) =>
      set((state) => {
        const nextDoc: LabelDocument = {
          ...state.document,
          canvas: {
            ...state.document.canvas,
            ...patch,
          },
        };
        if (documentsEqual(state.document, nextDoc)) {
          return state;
        }
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
        };
      }),

    addLayer: (layer, selectNew = true) =>
      set((state) => {
        const nextDoc: LabelDocument = {
          ...state.document,
          layers: [...state.document.layers, structuredClone(layer)],
        };
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
          selectedLayerIds: selectNew ? [layer.layer_id] : state.selectedLayerIds,
        };
      }),

    updateLayer: (layerId, updater) =>
      set((state) => {
        const nextLayers = state.document.layers.map((layer) =>
          layer.layer_id === layerId ? updater(layer) : layer,
        );
        const nextDoc: LabelDocument = { ...state.document, layers: nextLayers };
        if (documentsEqual(state.document, nextDoc)) {
          return state;
        }
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
        };
      }),

    nudgeSelectedLayers: (dxUm, dyUm) =>
      set((state) => {
        if (state.selectedLayerIds.length === 0 || (dxUm === 0 && dyUm === 0)) {
          return state;
        }
        const selectedSet = new Set(state.selectedLayerIds);
        const nextLayers = state.document.layers.map((layer) =>
          selectedSet.has(layer.layer_id) ? translateLayer(layer, dxUm, dyUm) : layer,
        );
        const nextDoc: LabelDocument = { ...state.document, layers: nextLayers };
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
        };
      }),

    duplicateSelectedLayers: () =>
      set((state) => {
        if (state.selectedLayerIds.length === 0) {
          return state;
        }
        const selectedSet = new Set(state.selectedLayerIds);
        const existingIds = new Set(state.document.layers.map((layer) => layer.layer_id));
        const duplicates: LabelLayer[] = [];

        for (const layer of state.document.layers) {
          if (selectedSet.has(layer.layer_id)) {
            const copy = duplicateLayer(layer, existingIds);
            existingIds.add(copy.layer_id);
            duplicates.push(copy);
          }
        }

        if (duplicates.length === 0) {
          return state;
        }

        const nextDoc: LabelDocument = {
          ...state.document,
          layers: [...state.document.layers, ...duplicates],
        };
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
          selectedLayerIds: duplicates.map((layer) => layer.layer_id),
        };
      }),

    deleteSelectedLayers: () =>
      set((state) => {
        if (state.selectedLayerIds.length === 0) {
          return state;
        }
        const selectedSet = new Set(state.selectedLayerIds);
        const nextLayers = state.document.layers.filter(
          (layer) => !selectedSet.has(layer.layer_id),
        );
        if (nextLayers.length === state.document.layers.length) {
          return state;
        }
        const nextDoc: LabelDocument = { ...state.document, layers: nextLayers };
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
          selectedLayerIds: [],
        };
      }),

    beginGesture: () =>
      set((state) => {
        if (state.gestureBaseDocument !== null) {
          return state;
        }
        return {
          gestureBaseDocument: structuredClone(state.document),
        };
      }),

    updateDocumentTransient: (updater) =>
      set((state) => ({
        document: updater(state.document),
      })),

    translateSelectedLayersTransient: (dxUm, dyUm) =>
      set((state) => {
        if (state.selectedLayerIds.length === 0) {
          return state;
        }
        const selectedSet = new Set(state.selectedLayerIds);
        const nextLayers = state.document.layers.map((layer) =>
          selectedSet.has(layer.layer_id) ? translateLayer(layer, dxUm, dyUm) : layer,
        );
        return {
          document: { ...state.document, layers: nextLayers },
        };
      }),

    resizeLayerTransient: (layerId, handle, dxUm, dyUm) =>
      set((state) => {
        const nextLayers = state.document.layers.map((layer) =>
          layer.layer_id === layerId ? resizeLayer(layer, handle, dxUm, dyUm) : layer,
        );
        return {
          document: { ...state.document, layers: nextLayers },
        };
      }),

    commitGesture: () =>
      set((state) => {
        const base = state.gestureBaseDocument;
        if (!base) {
          return state;
        }
        if (documentsEqual(base, state.document)) {
          return { gestureBaseDocument: null };
        }
        return {
          gestureBaseDocument: null,
          past: pushBounded(state.past, base),
          future: [],
          isDirty: true,
        };
      }),

    cancelGesture: () =>
      set((state) => {
        const base = state.gestureBaseDocument;
        if (!base) {
          return state;
        }
        return {
          document: base,
          gestureBaseDocument: null,
        };
      }),

    undo: () => {
      const state = get();
      if (state.past.length === 0) {
        return;
      }
      const previous = state.past[state.past.length - 1];
      if (!previous) {
        return;
      }
      const nextPast = state.past.slice(0, -1);
      const restored = structuredClone(previous);
      set({
        document: restored,
        past: nextPast,
        future: pushBounded(state.future, state.document),
        gestureBaseDocument: null,
        selectedLayerIds: pruneSelection(state.selectedLayerIds, restored),
        isDirty: true,
      });
    },

    redo: () => {
      const state = get();
      if (state.future.length === 0) {
        return;
      }
      const next = state.future[state.future.length - 1];
      if (!next) {
        return;
      }
      const nextFuture = state.future.slice(0, -1);
      const restored = structuredClone(next);
      set({
        document: restored,
        past: pushBounded(state.past, state.document),
        future: nextFuture,
        gestureBaseDocument: null,
        selectedLayerIds: pruneSelection(state.selectedLayerIds, restored),
        isDirty: true,
      });
    },

    setDpi: (dpi) => set({ dpi }),
    setValidationProfile: (validationProfile) => set({ validationProfile }),
    setComputedExpression: (name, expression) =>
      set((state) => {
        const key = name.trim();
        if (key === "") {
          return state;
        }
        const nextComputed = {
          ...(state.document.computed ?? {}),
          [key]: expression,
        };
        const nextDoc: LabelDocument = {
          ...state.document,
          computed: nextComputed,
        };
        if (documentsEqual(state.document, nextDoc)) {
          return state;
        }
        return {
          document: nextDoc,
          past: pushBounded(state.past, state.document),
          future: [],
          isDirty: true,
        };
      }),
    setZoom: (zoom) => set({ zoom: clampZoom(zoom) }),
    zoomIn: () => set((state) => ({ zoom: clampZoom(state.zoom + ZOOM_STEP) })),
    zoomOut: () => set((state) => ({ zoom: clampZoom(state.zoom - ZOOM_STEP) })),
    resetViewport: () => set({ zoom: 1, panX: 0, panY: 0 }),
    setPan: (panX, panY) => set({ panX, panY }),
    toggleSnapToGrid: () => set((state) => ({ snapToGrid: !state.snapToGrid })),
    setGridSizeUm: (gridSizeUm) => set({ gridSizeUm: Math.max(100, Math.round(gridSizeUm)) }),
    setSampleData: (sampleData) => set({ sampleData: structuredClone(sampleData) }),
    setDocumentName: (documentName) => set({ documentName }),
    setDiagnosticsOpen: (diagnosticsOpen) => set({ diagnosticsOpen }),

    setEngineRendering: (isRendering) => set({ isRendering }),
    setEngineResult: (previewFrame, auditReport) =>
      set({ previewFrame, auditReport, engineError: null, isRendering: false }),
    setEngineError: (engineError, auditReport) =>
      set({
        engineError,
        ...(auditReport !== undefined ? { auditReport } : {}),
        isRendering: false,
      }),
  }));
}
