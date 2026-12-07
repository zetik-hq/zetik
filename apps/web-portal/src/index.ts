export { WebPortalApp, type WebPortalAppProps } from "./App.js";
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
