import { createStore, type StoreApi } from "zustand/vanilla";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type CanvasSpec,
  type CompileTarget,
  type EpcOutcome,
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
import type { DatasetRecord } from "../lib/indexeddb.js";
import {
  DEFAULT_MASTER_FRAGMENTS,
  type MasterFragmentRecord,
} from "../lib/master-fragments.js";
import { buildSkuRowsFromRecords, type SkuRow } from "../lib/sku-dataset.js";

export const MAX_HISTORY_SNAPSHOTS = 50;
export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 4.0;
export const ZOOM_STEP = 0.25;

export type DocumentStatus = "draft_local";
export type RightPanelTab = "inspector" | "audit" | "zpl";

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
  variableRequiredFlags: Record<string, boolean>;
  masterFragments: MasterFragmentRecord[];
  lockedFragmentAliases: string[];
  datasets: DatasetRecord[];
  activeDatasetId: string | null;
  skuRows: SkuRow[];
  activeSkuIndex: number;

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
  rightPanelTab: RightPanelTab;
  /** Live EPC resolved from `document.rfid`; `null` when the document has no RFID block. */
  rfidEpc: EpcOutcome | null;
  /** Live pointer coordinates over the label surface in integer micrometers. */
  pointerCoordsUm: { x_um: number; y_um: number } | null;
  /** Active printer/output target shared between ExportDialog and StudioStatusBar. */
  exportTarget: CompileTarget;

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
  setRightPanelTab: (tab: RightPanelTab) => void;

  // External UI metadata (kept outside LabelDocument for serde deny_unknown_fields)
  setVariableRequired: (name: string, required: boolean) => void;
  removeVariableRequired: (name: string) => void;
  setVariableRequiredFlags: (flags: Record<string, boolean>) => void;
  setMasterFragments: (fragments: MasterFragmentRecord[]) => void;
  upsertMasterFragment: (fragment: MasterFragmentRecord) => void;
  removeMasterFragment: (fragmentId: string) => void;
  toggleMasterFragmentLock: (fragmentId: string) => void;
  setLockedFragmentAliases: (aliases: string[]) => void;
  setDatasets: (datasets: DatasetRecord[]) => void;
  upsertDataset: (dataset: DatasetRecord) => void;
  removeDataset: (datasetId: string) => void;
  loadDatasetIntoStepper: (dataset: DatasetRecord) => void;
  setActiveSkuIndex: (index: number) => void;

  // Live Wasm result sync
  setEngineRendering: (isRendering: boolean) => void;
  setEngineResult: (frame: PreviewFrameResult, audit: LabelAuditReport) => void;
  setEngineError: (message: string | null, audit?: LabelAuditReport) => void;
  setRfidEpc: (outcome: EpcOutcome | null) => void;
  setPointerCoordsUm: (coords: { x_um: number; y_um: number } | null) => void;
  setExportTarget: (target: CompileTarget) => void;
}

/** True when the document's RFID block cannot resolve to an EPC, which blocks export. */
export function isRfidEpcBlocking(state: Pick<StudioState, "rfidEpc">): boolean {
  return state.rfidEpc?.status === "invalid";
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

/**
 * Returns true if `layerId` belongs to a locked Master Fragment inclusion (either listed
 * explicitly in `lockedFragmentAliases` or referenced by a locked fragment in `masterFragments`).
 */
export function isLayerLocked(
  state: Pick<StudioState, "document" | "masterFragments" | "lockedFragmentAliases">,
  layerId: string,
): boolean {
  const slashIdx = layerId.indexOf("/");
  if (slashIdx <= 0) {
    return false;
  }
  const alias = layerId.slice(0, slashIdx);
  if (state.lockedFragmentAliases.includes(alias)) {
    return true;
  }
  const inclusion = (state.document.fragments ?? []).find((f) => f.alias === alias);
  if (!inclusion) {
    return false;
  }
  const fragmentId = inclusion.fragment.split("@")[0];
  const fragment = state.masterFragments.find((f) => f.id === fragmentId);
  return Boolean(fragment?.locked);
}

function syncLockedAliasesForFragment(
  state: Pick<StudioState, "document" | "lockedFragmentAliases">,
  fragmentId: string,
  locked: boolean,
): string[] {
  const matchingAliases = (state.document.fragments ?? [])
    .filter((f) => f.fragment.split("@")[0] === fragmentId)
    .map((f) => f.alias);
  if (matchingAliases.length === 0) {
    return state.lockedFragmentAliases;
  }
  const nextSet = new Set(state.lockedFragmentAliases);
  for (const alias of matchingAliases) {
    if (locked) {
      nextSet.add(alias);
    } else {
      nextSet.delete(alias);
    }
  }
  return Array.from(nextSet);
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
    variableRequiredFlags: {},
    masterFragments: [...DEFAULT_MASTER_FRAGMENTS],
    lockedFragmentAliases: [],
    datasets: [],
    activeDatasetId: null,
    skuRows: [],
    activeSkuIndex: 0,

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
    rightPanelTab: "inspector",
    rfidEpc: null,
    pointerCoordsUm: null,
    exportTarget: "zpl2",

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
        if (isLayerLocked(state, layerId)) {
          return state;
        }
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
        const movableSet = new Set(
          state.selectedLayerIds.filter((id) => !isLayerLocked(state, id)),
        );
        if (movableSet.size === 0) {
          return state;
        }
        const nextLayers = state.document.layers.map((layer) =>
          movableSet.has(layer.layer_id) ? translateLayer(layer, dxUm, dyUm) : layer,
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
        const deletableSet = new Set(
          state.selectedLayerIds.filter((id) => !isLayerLocked(state, id)),
        );
        if (deletableSet.size === 0) {
          return state;
        }
        const nextLayers = state.document.layers.filter(
          (layer) => !deletableSet.has(layer.layer_id),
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
          selectedLayerIds: state.selectedLayerIds.filter((id) => !deletableSet.has(id)),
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
        const movableSet = new Set(
          state.selectedLayerIds.filter((id) => !isLayerLocked(state, id)),
        );
        if (movableSet.size === 0) {
          return state;
        }
        const nextLayers = state.document.layers.map((layer) =>
          movableSet.has(layer.layer_id) ? translateLayer(layer, dxUm, dyUm) : layer,
        );
        return {
          document: { ...state.document, layers: nextLayers },
        };
      }),

    resizeLayerTransient: (layerId, handle, dxUm, dyUm) =>
      set((state) => {
        if (isLayerLocked(state, layerId)) {
          return state;
        }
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
    setRightPanelTab: (rightPanelTab) => set({ rightPanelTab }),

    setVariableRequired: (name, required) =>
      set((state) => ({
        variableRequiredFlags: { ...state.variableRequiredFlags, [name]: required },
      })),

    removeVariableRequired: (name) =>
      set((state) => {
        if (!(name in state.variableRequiredFlags)) {
          return state;
        }
        const next = Object.fromEntries(
          Object.entries(state.variableRequiredFlags).filter(([key]) => key !== name),
        );
        return { variableRequiredFlags: next };
      }),

    setVariableRequiredFlags: (flags) =>
      set({ variableRequiredFlags: { ...flags } }),

    setMasterFragments: (fragments) =>
      set({ masterFragments: structuredClone(fragments) }),

    upsertMasterFragment: (fragment) =>
      set((state) => {
        const cloned = structuredClone(fragment);
        const exists = state.masterFragments.some((f) => f.id === cloned.id);
        const nextFragments = exists
          ? state.masterFragments.map((f) => (f.id === cloned.id ? cloned : f))
          : [cloned, ...state.masterFragments];
        return {
          masterFragments: nextFragments,
          lockedFragmentAliases: syncLockedAliasesForFragment(state, cloned.id, cloned.locked),
        };
      }),

    removeMasterFragment: (fragmentId) =>
      set((state) => ({
        masterFragments: state.masterFragments.filter((f) => f.id !== fragmentId),
      })),

    toggleMasterFragmentLock: (fragmentId) =>
      set((state) => {
        const target = state.masterFragments.find((f) => f.id === fragmentId);
        if (!target) {
          return state;
        }
        const nextLocked = !target.locked;
        const nextFragments = state.masterFragments.map((item) =>
          item.id === fragmentId
            ? { ...item, locked: nextLocked, updatedAt: Date.now() }
            : item,
        );
        return {
          masterFragments: nextFragments,
          lockedFragmentAliases: syncLockedAliasesForFragment(state, fragmentId, nextLocked),
        };
      }),

    setLockedFragmentAliases: (aliases) =>
      set({ lockedFragmentAliases: Array.from(new Set(aliases)) }),

    setDatasets: (datasets) => set({ datasets: structuredClone(datasets) }),

    upsertDataset: (dataset) =>
      set((state) => {
        const cloned = structuredClone(dataset);
        const exists = state.datasets.some((d) => d.id === cloned.id);
        const nextDatasets = exists
          ? state.datasets.map((d) => (d.id === cloned.id ? cloned : d))
          : [cloned, ...state.datasets];
        return { datasets: nextDatasets };
      }),

    removeDataset: (datasetId) =>
      set((state) => ({
        datasets: state.datasets.filter((d) => d.id !== datasetId),
        ...(state.activeDatasetId === datasetId
          ? { activeDatasetId: null, skuRows: [], activeSkuIndex: 0 }
          : {}),
      })),

    loadDatasetIntoStepper: (dataset) =>
      set((state) => {
        const rows = buildSkuRowsFromRecords(dataset.rows);
        const firstRow = rows[0];
        return {
          activeDatasetId: dataset.id,
          skuRows: rows,
          activeSkuIndex: 0,
          ...(firstRow ? { sampleData: structuredClone(firstRow.data) } : { sampleData: state.sampleData }),
        };
      }),

    setActiveSkuIndex: (index) =>
      set((state) => {
        if (state.skuRows.length === 0) {
          return state;
        }
        const clamped = Math.min(Math.max(0, index), state.skuRows.length - 1);
        const target = state.skuRows[clamped];
        if (!target) {
          return state;
        }
        return {
          activeSkuIndex: clamped,
          sampleData: structuredClone(target.data),
        };
      }),

    setEngineRendering: (isRendering) => set({ isRendering }),
    setEngineResult: (previewFrame, auditReport) =>
      set({ previewFrame, auditReport, engineError: null, isRendering: false }),
    setEngineError: (engineError, auditReport) =>
      set({
        engineError,
        ...(auditReport !== undefined ? { auditReport } : {}),
        isRendering: false,
      }),
    setRfidEpc: (rfidEpc) => set({ rfidEpc }),
    setPointerCoordsUm: (pointerCoordsUm) => set({ pointerCoordsUm }),
    setExportTarget: (exportTarget) => set({ exportTarget }),
  }));
}
