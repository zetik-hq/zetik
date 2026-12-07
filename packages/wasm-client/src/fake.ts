import { WasmCancelledError } from "./errors.js";
import type {
  AuditLabelOptions,
  AuditStringOptions,
  BarcodeAuditReport,
  CompileOptions,
  Gs1AuditReport,
  Gs1ElementReport,
  IrDiagnostic,
  IsoOpticalGrade,
  LabelAuditReport,
  LabelDocument,
  OverlayBox,
  PreviewFrameResult,
  PreviewOptions,
  SupportedDpi,
  WasmClient,
} from "./types.js";

const DOT_PITCH_NM: Record<SupportedDpi, number> = {
  203: 125_000,
  300: 84_667,
  600: 42_333,
};

export interface FakeWasmClientOptions {
  /** Optional override for deterministic audit reports. */
  overrideAuditLabel?: (
    doc: LabelDocument,
    options: AuditLabelOptions,
  ) => LabelAuditReport;
}

function umToDots(um: number, dpi: SupportedDpi): number {
  const pitchNm = DOT_PITCH_NM[dpi];
  return Math.max(1, Math.round((um * 1_000) / pitchNm));
}

function parseLabelDoc(docJson: string): LabelDocument {
  const parsed = JSON.parse(docJson) as Partial<LabelDocument>;
  if (!parsed || typeof parsed !== "object" || !parsed.canvas) {
    throw new Error("Invalid LabelDocument JSON: missing canvas");
  }
  return parsed as LabelDocument;
}

function parseDataJson(dataJson: string): Record<string, unknown> {
  const trimmed = dataJson.trim();
  if (trimmed === "") {
    return {};
  }
  const parsed: unknown = JSON.parse(trimmed);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new Error("Invalid data_json: expected JSON object");
  }
  return parsed as Record<string, unknown>;
}

function parseHriElements(rawInput: string): Gs1ElementReport[] {
  const elements: Gs1ElementReport[] = [];
  const regex = /\((\d{2,4})\)([^(]+)/g;
  let match = regex.exec(rawInput);
  while (match !== null) {
    const ai = match[1];
    const value = match[2];
    if (ai !== undefined && value !== undefined) {
      elements.push({ ai, value: value.trim() });
    }
    match = regex.exec(rawInput);
  }
  return elements;
}

/**
 * Deterministic in-process WasmClient test double for Vitest behavioral tests.
 * Never touches real Web Workers, network, or wall-clock state.
 */
export function createFakeWasmClient(options: FakeWasmClientOptions = {}): WasmClient {
  let disposed = false;

  function assertActive(): void {
    if (disposed) {
      throw new WasmCancelledError("FakeWasmClient has been disposed");
    }
  }

  return {
    async renderPreview(
      docJson: string,
      dataJson = "{}",
      previewOptions: PreviewOptions = {},
    ): Promise<PreviewFrameResult> {
      assertActive();
      const doc = parseLabelDoc(docJson);
      parseDataJson(dataJson);
      const dpi: SupportedDpi = previewOptions.dpi ?? 300;
      const widthDots = umToDots(doc.canvas.width_um, dpi);
      const heightDots = umToDots(doc.canvas.height_um, dpi);

      const media = previewOptions.media_rgba ?? [255, 255, 255, 255];
      const ink = previewOptions.ink_rgba ?? [0, 0, 0, 255];
      const rgba = new Uint8ClampedArray(widthDots * heightDots * 4);

      for (let i = 0; i < rgba.length; i += 4) {
        rgba[i] = media[0];
        rgba[i + 1] = media[1];
        rgba[i + 2] = media[2];
        rgba[i + 3] = media[3];
      }

      // Draw a deterministic 1-dot thermal border so canvas snapshots have visible ink.
      for (let x = 0; x < widthDots; x++) {
        const top = x * 4;
        const bottom = ((heightDots - 1) * widthDots + x) * 4;
        rgba[top] = ink[0];
        rgba[top + 1] = ink[1];
        rgba[top + 2] = ink[2];
        rgba[top + 3] = ink[3];
        rgba[bottom] = ink[0];
        rgba[bottom + 1] = ink[1];
        rgba[bottom + 2] = ink[2];
        rgba[bottom + 3] = ink[3];
      }

      const overlays: OverlayBox[] = doc.layers.map((layer) => {
        if (layer.type === "line") {
          const x = umToDots(Math.min(layer.x1_um, layer.x2_um), dpi);
          const y = umToDots(Math.min(layer.y1_um, layer.y2_um), dpi);
          const w = Math.max(1, umToDots(Math.abs(layer.x2_um - layer.x1_um), dpi));
          const h = Math.max(1, umToDots(Math.abs(layer.y2_um - layer.y1_um), dpi));
          return {
            layer_id: layer.layer_id,
            kind: "line",
            bounds: { x, y, width: w, height: h },
          };
        }
        return {
          layer_id: layer.layer_id,
          kind:
            layer.type === "barcode_1d" || layer.type === "barcode_2d"
              ? "quiet_zone"
              : layer.type === "rich_text"
                ? "text_box"
                : "layer_bounds",
          bounds: {
            x: umToDots(layer.x_um, dpi),
            y: umToDots(layer.y_um, dpi),
            width: umToDots(layer.width_um, dpi),
            height: umToDots(layer.height_um, dpi),
          },
        };
      });

      return {
        widthDots,
        heightDots,
        pageCount: 1,
        rgba,
        overlays,
      };
    },

    async auditLabel(
      docJson: string,
      dataJson = "{}",
      auditOptions: AuditLabelOptions = {},
    ): Promise<LabelAuditReport> {
      assertActive();
      const doc = parseLabelDoc(docJson);
      parseDataJson(dataJson);
      if (options.overrideAuditLabel) {
        return options.overrideAuditLabel(doc, auditOptions);
      }

      const dpi: SupportedDpi = auditOptions.dpi ?? 300;
      const profile = auditOptions.validation_profile ?? "standard";
      const minIncoUm = profile === "small_package_inco_900um" ? 900 : 1_200;
      const diagnostics: IrDiagnostic[] = [];
      const barcodes: BarcodeAuditReport[] = [];

      for (const layer of doc.layers) {
        if (layer.type === "rich_text" && layer.inco_formatter) {
          if (layer.font_size_um < minIncoUm) {
            diagnostics.push({
              severity: "error",
              code: "inco_font_size_below_legal_floor",
              layer_id: layer.layer_id,
              path: `layers.${layer.layer_id}.font_size_um`,
              message: `EU INCO 1169/2011 requires >= ${minIncoUm} um, got ${layer.font_size_um} um`,
            });
          }
        }
        if (layer.type === "barcode_1d" || layer.type === "barcode_2d") {
          const pitchNm = DOT_PITCH_NM[dpi];
          const moduleDots = Math.max(1, Math.floor((layer.target_module_um * 1_000) / pitchNm));
          barcodes.push({
            layer_id: layer.layer_id,
            symbology: layer.symbology,
            module_dots: moduleDots,
            actual_module_nm: moduleDots * pitchNm,
            target_module_um: layer.target_module_um,
            jitter_nm: Math.abs(layer.target_module_um * 1_000 - moduleDots * pitchNm),
            promoted_to_ceil: false,
            quiet_zone_valid: layer.quiet_zone_modules >= 1,
            iso_grade: "A",
          });
        }
      }

      const hasError = diagnostics.some((d) => d.severity === "error");
      const isoGrade: IsoOpticalGrade = hasError ? "F" : "A";

      return {
        dpi,
        dot_pitch_nm: DOT_PITCH_NM[dpi],
        page_count: 1,
        is_valid: !hasError,
        iso_grade: isoGrade,
        ir_validation: {
          profile,
          diagnostics,
        },
        render_diagnostics: [],
        barcodes,
      };
    },

    async auditGs1String(
      rawInput: string,
      auditOptions: AuditStringOptions = {},
    ): Promise<Gs1AuditReport> {
      assertActive();
      const trimmed = rawInput.trim();
      const isDigitalLink =
        auditOptions.format === "digital_link" ||
        trimmed.startsWith("https://") ||
        trimmed.startsWith("http://");
      const elements = isDigitalLink
        ? [{ ai: "01", value: "03456789012340" }]
        : parseHriElements(trimmed);
      const syntaxErrors =
        elements.length === 0
          ? [
              {
                kind: "EmptyOrUnrecognizedGs1",
                ai: null,
                offset: 0,
                message: "No valid GS1 Application Identifiers detected",
              },
            ]
          : [];

      return {
        format: isDigitalLink ? "DigitalLink" : "Hri",
        symbology: isDigitalLink ? "Gs1QrCode" : "Gs1128",
        elements,
        syntax_errors: syntaxErrors,
        relation_diagnostics: [],
        warnings: [],
        profile_result: {
          profile: auditOptions.regulatory_profile ?? "sunrise_2027",
          compliant: syntaxErrors.length === 0,
          violations: syntaxErrors.map((e) => e.message),
        },
        auth_tag_status: null,
        optimized: null,
        digital_link: null,
      };
    },

    async compile(
      docJson: string,
      dataJson: string,
      compileOptions: CompileOptions,
    ): Promise<Uint8Array> {
      assertActive();
      parseLabelDoc(docJson);
      parseDataJson(dataJson);
      const encoder = new TextEncoder();
      switch (compileOptions.target) {
        case "zpl2":
          return encoder.encode("^XA^FO40,40^FDZETIK^FS^XZ\n");
        case "tspl2":
          return encoder.encode("SIZE 100 mm,60 mm\r\nCLS\r\nPRINT 1\r\n");
        case "sbpl":
          return encoder.encode("\x1bA\x1bZ");
        case "dpl":
          return encoder.encode("\x02L\r\nE\r\n");
        case "pdf_a2b":
          return encoder.encode("%PDF-1.7\n%%EOF\n");
      }
    },

    dispose(): void {
      disposed = true;
    },
  };
}
