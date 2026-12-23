export { WebPortalApp, type WebPortalAppProps } from "./App.js";
export {
  PortalFooter,
  PortalLayout,
  ZeroCloudBanner,
  type PortalFooterProps,
  type PortalLayoutProps,
} from "./components/PortalLayout.js";
export {
  DEFAULT_PALLET_DATA,
  PALLET_LABEL_DOCUMENT,
  buildPalletVariableData,
  runStudioLivePreview,
  type StudioLivePalletInput,
  type StudioLivePreviewResult,
} from "./home/pallet-label.js";
export { CheckerPage } from "./pages/CheckerPage.js";
export { DownloadsPage } from "./pages/DownloadsPage.js";
export { HomePage } from "./pages/HomePage.js";
export { PlaygroundPage, type PlaygroundPageProps } from "./pages/PlaygroundPage.js";
export { PricingPage } from "./pages/PricingPage.js";
export { TcoPage } from "./pages/TcoPage.js";
export { DEFAULT_PORTAL_PAGES } from "./pages/registry.js";
export type { PortalPageProps } from "./pages/types.js";
export { PLAYGROUND_DICTIONARY } from "./playground/i18n.js";
export {
  DEFAULT_INCO_INGREDIENTS,
  DEFAULT_INCO_PRODUCT_NAMES,
  INCO_COMPARISON_DPIS,
  INCO_EMPHASIS_MODES,
  INCO_LANGUAGES,
  buildIncoLabelDocument,
  highlightIncoAllergens,
  runIncoMultiDpiPreview,
  type IncoDpiSnapshot,
  type IncoHighlightResult,
  type IncoMultiDpiResult,
  type IncoScenarioInput,
  type IncoSpan,
} from "./playground/inco-scenario.js";
export {
  MIGRATE_PRESETS,
  MigrateInputError,
  buildPixelOverlayFrame,
  runMigrateLive,
  type MigrateCompareView,
  type MigrateInputErrorCode,
  type MigrateLiveResult,
  type MigratePreset,
  type MigratePresetId,
  type PixelOverlayOutput,
  type PixelOverlayStats,
} from "./playground/migrate-scenario.js";
export {
  DEFAULT_PLAYGROUND_SCENARIOS,
  PLAYGROUND_SCENARIO_IDS,
} from "./playground/registry.js";
export { Scenario1Inco } from "./playground/Scenario1Inco.js";
export { Scenario2Migrate } from "./playground/Scenario2Migrate.js";
export { Scenario3Station, type Scenario3StationProps } from "./playground/Scenario3Station.js";
export { Scenario4FourEyes } from "./playground/Scenario4FourEyes.js";
export {
  DEFAULT_SICS_TIMING,
  DEFAULT_STATION_GTIN,
  DEFAULT_STATION_LOT,
  SICS_MAX_WEIGHT_GRAMS,
  SICS_MIN_WEIGHT_GRAMS,
  STATION_MISMATCH_SAMPLE_BARCODE,
  buildExpectedParcelBarcode,
  buildStationParcelDocument,
  clampScaleWeightGrams,
  createInitialSicsScaleState,
  evaluateMatchAndVerify,
  formatGs1Weight3103,
  formatSicsFrame,
  formatWeightKg,
  setScaleAutoPrint,
  setScaleWeight,
  tickSicsScale,
  triggerManualPrint,
  type MatchVerifyOutcome,
  type MatchVerifyStatus,
  type SicsPrintJobRecord,
  type SicsScalePhase,
  type SicsScaleState,
  type SicsScaleTiming,
  type StationParcelLabelPayload,
} from "./playground/sics-scale.js";
export {
  COMPOSITE_SIG_ED25519_OFFSET,
  COMPOSITE_SIG_ML_DSA_65_OFFSET,
  DEFAULT_PHARMA_REGULATORY_REASON,
  DEFAULT_PHARMA_REVIEWER_ID,
  DEMO_SIGNATURE_MEANINGS,
  PHARMA_BASELINE_DOCUMENT,
  PHARMA_REVISED_DOCUMENT,
  PHARMA_SAMPLE_DATA,
  computeSha512Hex,
  flipOneBitInHex,
  formatPublicKeyFingerprint,
  signPharmaApproval,
  tamperDemoApprovalSeal,
  verifyPharmaApproval,
  type PharmaApprovalFormInput,
  type PharmaTamperCheckResult,
  type SignedPharmaApproval,
  type TamperCheckTarget,
} from "./playground/four-eyes-scenario.js";
export type {
  PlaygroundScenarioProps,
  PlaygroundScenarioRegistry,
} from "./playground/types.js";
export {
  DEFAULT_COMPETITOR_ASSUMPTIONS,
  SCENARIO_A_PRESET,
  SCENARIO_B_PRESET,
  SEASONAL_LOGISTICS_PRESET,
  TCO_DEFAULT_SEASONAL_MONTHS,
  TCO_HORIZON_MONTHS,
  TCO_MAX_ESCALATION_PERCENT,
  TCO_MAX_IT_MAINT_ANNUAL_EUR,
  TCO_MAX_PART11_ANNUAL_EUR,
  TCO_MAX_PER_PRINTER_ANNUAL_EUR,
  TCO_MAX_PRINTERS,
  TCO_MAX_SEASONAL_MONTHS,
  TCO_MAX_SEASONAL_PRINTERS,
  TCO_MAX_SITES,
  TCO_MAX_WIN_SQL_PER_SITE_36M_EUR,
  TCO_MIN_ESCALATION_PERCENT,
  TCO_MIN_EUR_ASSUMPTION,
  TCO_MIN_PRINTERS,
  TCO_MIN_SEASONAL_MONTHS,
  TCO_MIN_SEASONAL_PRINTERS,
  TCO_MIN_SITES,
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  ZETIK_TCO_TIER_SELECTIONS,
  ZETIK_TIER_MONTHLY_RATE_CENTS,
  calculateTco36Months,
  formatEuroCents,
  formatPercentBps,
  resolveAutoZetikTier,
  type CompetitorAssumptions,
  type TcoSimulationInput,
  type TcoSimulationResult,
  type ZetikTcoTier,
  type ZetikTcoTierSelection,
} from "./tco/tco-model.js";
export {
  TCO_METHODOLOGY_DATE,
  buildTcoMethodology,
  type TcoMethodologyBasis,
} from "./tco/tco-methodology.js";
export { generateTcoBudgetPdf } from "./tco/tco-pdf.js";
export {
  DEFAULT_TCO_SHARE_STATE,
  TCO_SHARE_QUERY_KEYS,
  buildTcoShareUrl,
  clampTcoShareState,
  hasCustomTcoAssumptions,
  mergeTcoShareSearch,
  parseTcoShareSearch,
  serializeTcoShareSearch,
  type TcoShareState,
} from "./tco/tco-share-url.js";
export {
  PRICING_DICTIONARY,
  PRICING_MATRIX_ROWS,
  buildCommercialPortalUrl,
  type CommercialPricingTier,
  type PricingMatrixRow,
} from "./pricing/pricing-data.js";
export {
  COMMUNITY_PACKAGE_REPOS,
  COMMUNITY_PACKAGE_REPO_BASE_URL,
  COMMUNITY_PACKAGE_REPO_GPG_KEY_URL,
  type CommunityPackageRepoSetup,
  type PackageManagerId,
} from "./downloads/package-repo.js";
export {
  RELEASE_MANIFEST,
  validateReleaseManifest,
  type ColdRootInfo,
  type Nis2ComplianceRow,
  type ReleaseArtifact,
  type ReleaseArtifactArch,
  type ReleaseArtifactCategory,
  type ReleaseManifest,
} from "./downloads/release-manifest.js";
export { PORTAL_DICTIONARY } from "./portal-i18n.js";
export {
  PORTAL_ROUTE_IDS,
  PortalLink,
  PortalRouterProvider,
  buildPortalPath,
  parsePlaygroundScenario,
  parsePortalLocation,
  usePortalRouter,
  type NavigateOptions,
  type PlaygroundScenarioId,
  type PortalLinkProps,
  type PortalLocation,
  type PortalRouteId,
  type PortalRouterContextValue,
} from "./router.js";
export {
  PORTAL_SEO_ROUTES,
  renderPrerenderedRouteHtml,
  resolvePrerenderedHtmlFile,
  type LocalizedRouteSeo,
  type PortalLocale,
  type PortalRouteSeoSpec,
} from "./seo-routes.js";
export {
  gradeBadgeVariant,
  handoffDocumentToStudio,
  type GradeBadgeVariant,
  type StudioHandoffOptions,
  type StudioHandoffOutcome,
} from "./shared/studio-handoff.js";
export { ThermalCanvas, type ThermalCanvasProps } from "./checker/ThermalCanvas.js";
export {
  runReadinessAudit,
  type BatteryPassportPreCheck,
  type DpiAuditSnapshot,
  type Inco1169PreCheck,
  type ReadinessAuditResult,
  type RegulatoryPreChecks,
  type Sunrise2027Conversion,
} from "./checker/audit-engine.js";
export {
  parseCheckerInput,
  synthesizeStarterDocument,
  synthesizeSunrise2027PreviewDoc,
  type CheckerInputKind,
  type ExtractedBarcode,
  type ParsedCheckerInput,
} from "./checker/input-parser.js";
export { generateAuditReportPdf } from "./checker/pdf-report.js";
