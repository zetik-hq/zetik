/** Entry exports for Zetik Studio and downstream Wave 3 slots (#39, #40, #41). */
export const STUDIO_APP_NAME = "Zetik Studio";
export { StudioApp, type StudioAppProps } from "./App.js";
export {
  StudioWorkspace,
  type StudioWorkspaceProps,
} from "./components/StudioWorkspace.js";
export {
  StudioTopBar,
  resolveComplianceSeverity,
  type ComplianceSeverity,
  type StudioTopBarProps,
} from "./components/StudioTopBar.js";
export { DiagnosticsDrawer } from "./components/DiagnosticsDrawer.js";
export { LeftPanelSlot } from "./components/LeftPanelSlot.js";
export { RightInspectorSlot } from "./components/RightInspectorSlot.js";
export {
  BASE_PX_PER_MM,
  ThermalCanvasViewport,
} from "./components/ThermalCanvasViewport.js";
export {
  MAX_HISTORY_SNAPSHOTS,
  MAX_ZOOM,
  MIN_ZOOM,
  ZOOM_STEP,
  createStudioStore,
  type DocumentStatus,
  type StudioInitialState,
  type StudioState,
  type StudioStore,
} from "./store/studio-store.js";
export {
  StudioStoreProvider,
  useStudioStore,
  useStudioStoreApi,
  type StudioStoreProviderProps,
} from "./store/StudioStoreProvider.js";
export { useStudioWasm } from "./hooks/use-studio-wasm.js";
export { STUDIO_DICTIONARY } from "./i18n/studio-dictionary.js";
export {
  DEFAULT_DUPLICATE_OFFSET_UM,
  DEFAULT_SNAP_THRESHOLD_UM,
  DOT_PITCH_NM,
  MIN_LAYER_SIZE_UM,
  UM_PER_MM,
  computeSnapGuides,
  dotsToUm,
  duplicateLayer,
  formatUmAsMm,
  getLayerBoundsUm,
  mmToUm,
  nextUniqueLayerId,
  resizeLayer,
  snapUm,
  translateLayer,
  umToDots,
  umToMm,
  type LayerBoundsUm,
  type ResizeHandle,
  type SnapGuide,
  type SnapResult,
} from "./lib/geometry.js";
