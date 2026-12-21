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
export {
  StudioToolbar,
  type StudioToolbarProps,
} from "./components/StudioToolbar.js";
export {
  StudioStatusBar,
  formatUmCoords,
} from "./components/StudioStatusBar.js";
export {
  StudioLeftPanel,
  StudioLeftPanel as LeftPanelSlot,
} from "./components/left-panel/StudioLeftPanel.js";
export {
  RightInspectorPanel,
  RightInspectorPanel as RightInspectorSlot,
  type RightInspectorPanelProps,
} from "./components/right-inspector/RightInspectorPanel.js";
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
  isLayerLocked,
  type DocumentStatus,
  type RightPanelTab,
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
export {
  useStudioPersistence,
  type StudioPersistenceController,
} from "./hooks/use-studio-persistence.js";
export { STUDIO_DICTIONARY } from "./i18n/studio-dictionary.js";
export { PERSISTENCE_DICTIONARY } from "./i18n/persistence-dictionary.js";
export {
  StudioPersistenceActions,
  type StudioPersistenceActionsProps,
} from "./components/persistence/StudioPersistenceActions.js";
export {
  ExportDialog,
  type ExportDialogProps,
} from "./components/persistence/ExportDialog.js";
export {
  DraftsDialog,
  type DraftsDialogProps,
} from "./components/persistence/DraftsDialog.js";
export {
  StudioFileDropOverlay,
  type StudioFileDropOverlayProps,
} from "./components/persistence/StudioFileDropOverlay.js";
export {
  STUDIO_IDB_NAME,
  STUDIO_IDB_STORES,
  STUDIO_IDB_VERSION,
  createInMemoryPersistence,
  createIndexedDbPersistence,
  createStudioPersistence,
  type DatasetRecord,
  type LabelDraftRecord,
  type MasterFragmentRecord,
  type StudioPersistenceAdapter,
} from "./lib/indexeddb.js";
export {
  decodeIrHandoffHash,
  encodeIrHandoffPayload,
  extractIrHashParam,
  type IrHandoffDecodeFailure,
  type IrHandoffDecodeResult,
  type IrHandoffDecodeSuccess,
  type IrHandoffEnvelope,
} from "./lib/ir-handoff.js";
export {
  TEMPLATE_ID_MAX_LENGTH,
  TEMPLATE_QUERY_PARAM,
  getAllowedTemplateIds,
  resolveTemplateDeepLink,
  stripTemplateQueryParam,
  type TemplateDeepLinkInvalidReason,
  type TemplateDeepLinkResult,
} from "./lib/template-deeplink.js";
export {
  buildZetikFilename,
  parseZetikJsonPayload,
  serializeCanonicalZetikJson,
  validateLabelDocument,
  type ParsedZetikPayload,
  type ParsedZetikPayloadFailure,
  type ParsedZetikPayloadSuccess,
} from "./lib/zetik-file.js";
export {
  DEFAULT_A4_SHEET_LAYOUT,
  PRINTER_TARGET_SPECS,
  buildCompileOptions,
  buildExportFilename,
  compileAndDownload,
  createDefaultExportForm,
  getTargetSpec,
  triggerBrowserDownload,
  type BinaryDownloader,
  type ExportFormValues,
  type PdfLayoutMode,
  type PrinterTargetSpec,
} from "./lib/exporters.js";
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
