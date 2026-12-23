import {
  WasmCancelledError,
  isWasmCancelledError,
  type Gs1AuditReport,
  type Gs1ElementReport,
  type LabelAuditReport,
  type LabelDocument,
  type PreviewFrameResult,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";
import {
  synthesizeStarterDocument,
  synthesizeSunrise2027PreviewDoc,
  type ParsedCheckerInput,
} from "./input-parser.js";

export interface DpiAuditSnapshot {
  dpi: SupportedDpi;
  audit: LabelAuditReport;
  preview: PreviewFrameResult | null;
}

export interface Sunrise2027Readiness {
  ready: boolean;
  violations: string[];
}

export interface Sunrise2027Conversion {
  /** Verdict on the audited data itself, `null` without GS1 data. Independent of its syntax. */
  readiness: Sunrise2027Readiness | null;
  canonicalHri: string | null;
  canonicalRawWithFnc1: string | null;
  digitalLinkUri: string | null;
  dataMatrixPreview: PreviewFrameResult | null;
  digitalLinkQrPreview: PreviewFrameResult | null;
}

export interface BatteryPassportPreCheck {
  compliant: boolean;
  violations: string[];
  hasGtin: boolean;
  hasSerial: boolean;
}

export interface Inco1169PreCheck {
  hasIncoLayers: boolean;
  compliant: boolean;
  violations: string[];
  incoLayerCount: number;
  minFontSizeUm: number | null;
}

export interface RegulatoryPreChecks {
  batteryPassport: BatteryPassportPreCheck;
  inco1169: Inco1169PreCheck;
}

export interface ReadinessAuditResult {
  parsed: ParsedCheckerInput;
  /** Final audited or synthesized Zetik IR document (used for Studio #ir= handoff). */
  document: LabelDocument;
  data: Record<string, unknown>;
  gs1Report: Gs1AuditReport | null;
  fnc1Status: {
    hasVariableLengthAis: boolean;
    hasFnc1Separator: boolean;
    fnc1Count: number;
  };
  multiDpi: DpiAuditSnapshot[];
  sunrise2027: Sunrise2027Conversion;
  regulatory: RegulatoryPreChecks;
}

const AUDIT_DPIS: readonly SupportedDpi[] = [203, 300, 600];
const VARIABLE_LENGTH_AIS = new Set(["10", "21", "22", "240", "241", "250", "251", "30", "37"]);

function extractDigitalLinkFromReport(
  report: Gs1AuditReport | null,
  elements: Gs1ElementReport[],
): string | null {
  if (report && typeof report.digital_link === "string" && report.digital_link.length > 0) {
    return report.digital_link;
  }
  if (
    report &&
    typeof report.digital_link === "object" &&
    report.digital_link !== null &&
    "uri" in report.digital_link &&
    typeof (report.digital_link as { uri?: unknown }).uri === "string"
  ) {
    return (report.digital_link as { uri: string }).uri;
  }
  const gtin = elements.find((e) => e.ai === "01");
  if (!gtin) {
    return null;
  }
  const lot = elements.find((e) => e.ai === "10");
  const serial = elements.find((e) => e.ai === "21");
  let uri = `https://id.gs1.org/01/${encodeURIComponent(gtin.value)}`;
  if (lot) {
    uri += `/10/${encodeURIComponent(lot.value)}`;
  }
  if (serial) {
    uri += `/21/${encodeURIComponent(serial.value)}`;
  }
  const queryParts = elements
    .filter((e) => e.ai !== "01" && e.ai !== "10" && e.ai !== "21")
    .map((e) => `${encodeURIComponent(e.ai)}=${encodeURIComponent(e.value)}`);
  if (queryParts.length > 0) {
    uri += `?${queryParts.join("&")}`;
  }
  return uri;
}

function buildCanonicalRawWithFnc1(elements: Gs1ElementReport[]): string | null {
  if (elements.length === 0) {
    return null;
  }
  const parts: string[] = [];
  elements.forEach((el, idx) => {
    parts.push(`${el.ai}${el.value}`);
    const isLast = idx === elements.length - 1;
    if (!isLast && VARIABLE_LENGTH_AIS.has(el.ai)) {
      parts.push("<GS>");
    }
  });
  return parts.join("");
}

function buildCanonicalHri(elements: Gs1ElementReport[]): string | null {
  if (elements.length === 0) {
    return null;
  }
  return elements.map((el) => `(${el.ai})${el.value}`).join("");
}

function extractIncoPreCheck(
  document: LabelDocument,
  primaryAudit: LabelAuditReport,
): Inco1169PreCheck {
  const incoLayers = document.layers.filter(
    (layer) => layer.type === "rich_text" && layer.inco_formatter !== undefined,
  );
  const incoViolations = primaryAudit.ir_validation.diagnostics
    .filter((d) => d.code.includes("inco"))
    .map((d) => d.message);

  let minFontSizeUm: number | null = null;
  for (const layer of incoLayers) {
    if (layer.type === "rich_text") {
      const candidate =
        layer.auto_shrink_min_um !== undefined
          ? Math.min(layer.font_size_um, layer.auto_shrink_min_um)
          : layer.font_size_um;
      minFontSizeUm = minFontSizeUm === null ? candidate : Math.min(minFontSizeUm, candidate);
    }
  }

  return {
    hasIncoLayers: incoLayers.length > 0,
    compliant: incoViolations.length === 0,
    violations: incoViolations,
    incoLayerCount: incoLayers.length,
    minFontSizeUm,
  };
}

/**
 * Executes the complete 5-point GS1 & Sunrise 2027 Readiness Audit 100% client-side
 * through the injectable `WasmClient` seam.
 */
export async function runReadinessAudit(
  wasmClient: WasmClient,
  parsed: ParsedCheckerInput,
  referenceDate: string = new Date().toISOString().slice(0, 10),
  isCancelled?: () => boolean,
): Promise<ReadinessAuditResult> {
  const assertNotCancelled = (): void => {
    if (isCancelled?.()) {
      throw new WasmCancelledError("Readiness audit superseded by newer run");
    }
  };

  // 1. GS1 syntax + Sunrise 2027 & EU Battery Passport string audits
  // Executed sequentially on the same channel so latest-wins cancellation does not abort the first call.
  let gs1Report: Gs1AuditReport | null = null;
  let batteryReport: Gs1AuditReport | null = null;

  if (parsed.gs1Payload !== null && parsed.gs1Payload.trim().length > 0) {
    const baseOpts =
      parsed.gs1FormatHint !== undefined ? { format: parsed.gs1FormatHint } : {};
    assertNotCancelled();
    gs1Report = await wasmClient.auditGs1String(parsed.gs1Payload, {
      ...baseOpts,
      regulatory_profile: "sunrise_2027",
    });
    assertNotCancelled();
    batteryReport = await wasmClient.auditGs1String(parsed.gs1Payload, {
      ...baseOpts,
      regulatory_profile: "eu_battery_passport_2027",
    });
  }

  // Refine starter IR document with Wasm-verified GS1 elements for non-IR inputs.
  let document = parsed.document;
  let data = parsed.data;
  if (parsed.kind !== "zetik_ir" && gs1Report && gs1Report.elements.length > 0) {
    const preferredSymbology =
      parsed.kind === "digital_link"
        ? "gs1_digital_link_qr"
        : (parsed.extractedBarcodes[0]?.symbology ?? "gs1_128");
    const synthesized = synthesizeStarterDocument({
      elements: gs1Report.elements,
      preferredSymbology,
      widthUm: parsed.document.canvas.width_um,
      heightUm: parsed.document.canvas.height_um,
      titleText: parsed.sourceName
        ? `AUDIT: ${parsed.sourceName}`
        : "ZETIK GS1 SUNRISE 2027 AUDIT",
    });
    document = synthesized.document;
    data = synthesized.data;
  }

  const docJson = JSON.stringify(document);
  const dataJson = JSON.stringify(data);

  // 2. Multi-DPI (203 / 300 / 600 dpi) thermal audit + preview
  // Run each DPI sequentially so same-channel renderPreview / auditLabel calls are not superseded.
  const multiDpi: DpiAuditSnapshot[] = [];
  for (const dpi of AUDIT_DPIS) {
    assertNotCancelled();
    const [audit, preview] = await Promise.all([
      wasmClient.auditLabel(docJson, dataJson, {
        dpi,
        regulatory_profile: "sunrise_2027",
        validation_profile: "standard",
        reference_date: referenceDate,
        holiday_country: "FR",
      }),
      wasmClient
        .renderPreview(docJson, dataJson, {
          dpi,
          reference_date: referenceDate,
          holiday_country: "FR",
        })
        .catch((err: unknown) => {
          if (isWasmCancelledError(err)) {
            throw err;
          }
          return null;
        }),
    ]);
    assertNotCancelled();
    multiDpi.push({ dpi, audit, preview });
  }

  // 3. Automatic GS1 Sunrise 2027 conversion previews (DataMatrix + Digital Link QR)
  const elements = gs1Report?.elements ?? [];
  const digitalLinkUri = extractDigitalLinkFromReport(gs1Report, elements);
  let dataMatrixPreview: PreviewFrameResult | null = null;
  let digitalLinkQrPreview: PreviewFrameResult | null = null;

  if (elements.length > 0 && (gs1Report?.syntax_errors.length ?? 0) === 0) {
    const dmSpec = synthesizeSunrise2027PreviewDoc("gs1_datamatrix", elements);
    const qrSpec = synthesizeSunrise2027PreviewDoc("gs1_digital_link_qr", elements);
    try {
      assertNotCancelled();
      dataMatrixPreview = await wasmClient.renderPreview(
        JSON.stringify(dmSpec.document),
        JSON.stringify(dmSpec.data),
        { dpi: 300, reference_date: referenceDate, holiday_country: "FR" },
      );
      assertNotCancelled();
      digitalLinkQrPreview = await wasmClient.renderPreview(
        JSON.stringify(qrSpec.document),
        JSON.stringify(qrSpec.data),
        { dpi: 300, reference_date: referenceDate, holiday_country: "FR" },
      );
    } catch (err: unknown) {
      if (isWasmCancelledError(err)) {
        throw err;
      }
      // Keep previews null if Wasm rejects a partial element set for 2D encoding.
    }
  }

  // 4. Regulatory pre-checks (EU Battery Passport Feb 2027 + EU INCO 1169/2011)
  const primaryAudit = multiDpi[1]?.audit ?? multiDpi[0]?.audit;
  const hasGtin = elements.some((e) => e.ai === "01");
  const hasSerial = elements.some((e) => e.ai === "21");
  const batteryViolations =
    batteryReport?.profile_result?.violations ??
    [
      ...(!hasGtin ? ["Missing AI (01) GTIN-14 identifier"] : []),
      ...(!hasSerial ? ["Missing AI (21) unique serial number"] : []),
    ];

  const fnc1Count = parsed.gs1Payload
    ? [...parsed.gs1Payload].filter((ch) => ch === "\x1d").length
    : 0;

  return {
    parsed,
    document,
    data,
    gs1Report,
    fnc1Status: {
      hasVariableLengthAis: elements.some((e) => VARIABLE_LENGTH_AIS.has(e.ai)),
      hasFnc1Separator: fnc1Count > 0,
      fnc1Count,
    },
    multiDpi,
    sunrise2027: {
      readiness: gs1Report?.profile_result
        ? {
            ready: gs1Report.profile_result.compliant,
            violations: gs1Report.profile_result.violations,
          }
        : null,
      canonicalHri: buildCanonicalHri(elements),
      canonicalRawWithFnc1: buildCanonicalRawWithFnc1(elements),
      digitalLinkUri,
      dataMatrixPreview,
      digitalLinkQrPreview,
    },
    regulatory: {
      batteryPassport: {
        compliant:
          batteryReport?.profile_result !== null && batteryReport?.profile_result !== undefined
            ? batteryReport.profile_result.compliant
            : hasGtin && hasSerial && (gs1Report?.syntax_errors.length ?? 0) === 0,
        violations: batteryViolations,
        hasGtin,
        hasSerial,
      },
      inco1169: primaryAudit
        ? extractIncoPreCheck(document, primaryAudit)
        : {
            hasIncoLayers: false,
            compliant: true,
            violations: [],
            incoLayerCount: 0,
            minFontSizeUm: null,
          },
    },
  };
}
