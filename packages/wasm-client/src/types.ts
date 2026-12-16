export type SupportedDpi = 203 | 300 | 600;

export type OrthogonalRotation = 0 | 90 | 180 | 270;

export type MediaType =
  | "direct_thermal"
  | "thermal_transfer"
  | "continuous_film"
  | "die_cut_bicolor_ghs";

export interface CanvasSpec {
  width_um: number;
  height_um: number;
  corner_radius_um?: number;
  gap_um?: number;
  media_type: MediaType;
  orientation?: OrthogonalRotation;
}

export type VariableSpec =
  | { type: "string"; regex?: string; max_length?: number }
  | { type: "int"; min?: number; max?: number }
  | { type: "date" }
  | { type: "gs1_gtin14" }
  | { type: "counter_ref"; pool_id: string };

export interface FragmentInclusion {
  fragment: string;
  alias: string;
  x_um: number;
  y_um: number;
  bindings?: Record<string, string>;
}

export type RfidScheme = "sscc_96" | "sgtin_96" | "raw_hex";

export interface RfidSpec {
  scheme: RfidScheme;
  gs1_company_prefix?: string;
  serial_expr: string;
  verify_after_write?: boolean;
  void_pattern_on_fail?: boolean;
  /** EPC filter value, 0 to 7. A non-zero value requires `ir_version` "1.1". */
  filter_value?: number;
  /**
   * Locks the EPC bank behind a per-tag access password derived on the edge. `true` requires
   * `ir_version` "1.1"; the edge refuses to print it without an RFID lock key.
   */
  lock_epc?: boolean;
}

/**
 * Outcome of resolving or decoding an EPC.
 *
 * `invalid.code` is a stable identifier such as `serial_leading_zero`,
 * `serial_too_large`, `serial_non_numeric`, `missing_company_prefix` or `invalid_epc`.
 */
export type EpcOutcome =
  | {
      status: "ok";
      scheme: RfidScheme;
      epc_hex: string;
      pure_identity_uri: string | null;
      tag_uri: string | null;
    }
  | {
      status: "invalid";
      code: string;
      message: string;
    };

/** NFC NDEF URI record preview built from a GS1 Digital Link. */
export type NdefOutcome =
  | {
      status: "ok";
      /** Canonical Digital Link URI carried by the record. */
      uri: string;
      /** Whole NDEF record (header, type, payload) as uppercase hex. */
      ndef_hex: string;
      /** NFC Forum URI identifier code (0x00 to 0x04). */
      identifier_code: number;
      /** True when the record uses the 1-byte short-record length field. */
      short_record: boolean;
      byte_length: number;
      /** True when the link carries the AI 91 KMAC tag. */
      signed: boolean;
    }
  | {
      status: "invalid";
      code: string;
      message: string;
    };

export type IncoLanguage = "fr" | "en" | "de" | "es" | "it" | "nl";
export type IncoEmphasis = "bold" | "underline" | "bold_underline" | "uppercase";

export interface IncoFormatter {
  language: IncoLanguage;
  emphasis: IncoEmphasis;
}

export interface Gs1ElementExpr {
  ai: string;
  expr: string;
}

export type Barcode1DSymbology = "gs1_128" | "itf14" | "ean13" | "code128_raw" | "code128_b";
export type Barcode2DSymbology = "gs1_datamatrix" | "gs1_digital_link_qr" | "qr_raw" | "datamatrix_raw";
export type BarcodeSymbology = Barcode1DSymbology | Barcode2DSymbology;

/** Ink plane a layer prints on; `spot_red` (#D62828) requires `ir_version` "1.1". */
export type InkChannel = "black" | "spot_red";

export interface RichTextLayer {
  type: "rich_text";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  font_family: string;
  font_size_um: number;
  auto_shrink_min_um?: number;
  text_expr: string;
  align?: "left" | "center" | "right" | "justify";
  inco_formatter?: IncoFormatter;
  rotation?: OrthogonalRotation;
  /** Reverse print: the glyphs invert the dots that earlier layers drew below them. */
  reverse?: boolean;
  ink_channel?: InkChannel;
}

export interface Barcode1DLayer {
  type: "barcode_1d";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  symbology: Barcode1DSymbology;
  target_module_um: number;
  quiet_zone_modules: number;
  show_human_readable?: boolean;
  data_expr?: string;
  gs1_elements?: Gs1ElementExpr[];
  rotation?: OrthogonalRotation;
}

export interface Barcode2DLayer {
  type: "barcode_2d";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  symbology: Barcode2DSymbology;
  target_module_um: number;
  quiet_zone_modules: number;
  digital_link_domain?: string;
  data_expr?: string;
  gs1_elements?: Gs1ElementExpr[];
  rotation?: OrthogonalRotation;
}

export interface ShapeBoxLayer {
  type: "shape_box";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  stroke_um: number;
  corner_radius_um?: number;
  filled?: boolean;
  ink_channel?: InkChannel;
}

export interface LineLayer {
  type: "line";
  layer_id: string;
  x1_um: number;
  y1_um: number;
  x2_um: number;
  y2_um: number;
  stroke_um: number;
  ink_channel?: InkChannel;
}

export interface PointUm {
  x_um: number;
  y_um: number;
}

/** Closed polygon (GHS / CLP hazard diamond); requires `ir_version` "1.1". */
export interface PolygonLayer {
  type: "polygon";
  layer_id: string;
  /** Ordered vertices (at least 3); the last one connects back to the first. */
  points: PointUm[];
  /** Outline stroke in micrometers, or 0 for a fill only. */
  stroke_um: number;
  filled?: boolean;
  ink_channel?: InkChannel;
}

export interface MonochromeGraphicLayer {
  type: "monochrome_graphic";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  asset_ref: string;
  dither_mode?: "threshold" | "atkinson" | "floyd_steinberg";
  rotation?: OrthogonalRotation;
  ink_channel?: InkChannel;
}

export interface DynamicTableColumn {
  header: string;
  field: string;
  width_um: number;
  align?: "left" | "center" | "right" | "justify";
}

export interface DynamicTableLayer {
  type: "dynamic_table";
  layer_id: string;
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
  source_var: string;
  row_height_um: number;
  header_height_um: number;
  stroke_um: number;
  columns: DynamicTableColumn[];
}

export type LabelLayer =
  | RichTextLayer
  | Barcode1DLayer
  | Barcode2DLayer
  | ShapeBoxLayer
  | LineLayer
  | MonochromeGraphicLayer
  | DynamicTableLayer;

/**
 * Every layer the IR accepts, including polygons. Studio edits only
 * [`LabelLayer`]; read-only consumers (preview, diff) see polygons too.
 */
export type AnyLabelLayer = LabelLayer | PolygonLayer;

export interface LabelDocument {
  ir_version: "1.0" | "1.1";
  id: string;
  canvas: CanvasSpec;
  variables?: Record<string, VariableSpec>;
  computed?: Record<string, string>;
  fragments?: FragmentInclusion[];
  rfid?: RfidSpec;
  translations?: Record<string, Record<string, string>>;
  layers: LabelLayer[];
}

export type OverlayKind =
  | "layer_bounds"
  | "quiet_zone"
  | "barcode_symbol"
  | "shape_box"
  | "line"
  | "text_box"
  | "graphic"
  | "table"
  | "polygon";

export interface DotBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface OverlayBox {
  layer_id: string;
  kind: OverlayKind;
  bounds: DotBounds;
  label?: string;
}

export interface PreviewOptions {
  dpi?: SupportedDpi;
  page_index?: number;
  reference_date?: string;
  holiday_country?: string;
  ink_rgba?: [number, number, number, number];
  media_rgba?: [number, number, number, number];
}

export interface PreviewFrameResult {
  widthDots: number;
  heightDots: number;
  pageCount: number;
  rgba: Uint8ClampedArray;
  overlays: OverlayBox[];
}

export type IsoOpticalGrade = "A" | "B" | "C" | "D" | "F";

export type ValidationProfile = "standard" | "small_package_inco_900um";

export type RegulatoryProfile =
  | "sunrise_2027"
  | "eu_battery_passport_2027"
  | "eu_battery_passport_2027_auth_tag";

export interface AuditLabelOptions {
  dpi?: SupportedDpi;
  validation_profile?: ValidationProfile;
  regulatory_profile?: RegulatoryProfile;
  reference_year?: number;
  reference_date?: string;
  holiday_country?: string;
}

export interface IrDiagnostic {
  severity: "error" | "warning";
  code: string;
  layer_id?: string;
  path: string;
  message: string;
}

export interface RenderDiagnostic {
  layer_id: string;
  severity: "info" | "warning";
  code: "module_promoted_to_ceil" | "clipped_to_canvas" | "text_auto_shrunk";
  message: string;
}

export interface Gs1DiagnosticItem {
  kind: string;
  ai: string | null;
  offset: number | null;
  message: string;
}

export interface Gs1ElementReport {
  ai: string;
  value: string;
}

export interface Gs1AuditReport {
  format: "RawElementString" | "Hri" | "DigitalLink";
  symbology: "Gs1128" | "Gs1DataMatrix" | "Gs1QrCode" | null;
  elements: Gs1ElementReport[];
  syntax_errors: Gs1DiagnosticItem[];
  relation_diagnostics: unknown[];
  warnings: Gs1DiagnosticItem[];
  profile_result: {
    profile: unknown;
    compliant: boolean;
    violations: string[];
  } | null;
  auth_tag_status: unknown | null;
  optimized: unknown | null;
  digital_link: unknown | null;
}

export interface BarcodeAuditReport {
  layer_id: string;
  symbology: BarcodeSymbology;
  module_dots: number;
  actual_module_nm: number;
  target_module_um: number;
  jitter_nm: number;
  promoted_to_ceil: boolean;
  quiet_zone_valid: boolean;
  gs1_report?: Gs1AuditReport;
  iso_grade: IsoOpticalGrade;
}

export interface LabelAuditReport {
  dpi: number;
  dot_pitch_nm: number;
  page_count: number;
  is_valid: boolean;
  iso_grade: IsoOpticalGrade;
  ir_validation: {
    profile: ValidationProfile;
    diagnostics: IrDiagnostic[];
  };
  render_error?: string;
  render_diagnostics: RenderDiagnostic[];
  barcodes: BarcodeAuditReport[];
}

export interface AuditStringOptions {
  format?: "raw" | "raw_element_string" | "hri" | "digital_link";
  reference_year?: number;
  regulatory_profile?: RegulatoryProfile;
}

export type CompileTarget = "zpl2" | "tspl2" | "sbpl" | "dpl" | "pdf_a2b";

export interface SheetLayoutOptions {
  page_width_um: number;
  page_height_um: number;
  columns: number;
  rows: number;
  margin_left_um: number;
  margin_top_um: number;
  pitch_x_um: number;
  pitch_y_um: number;
}

export interface PreprintedSlot {
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
}

/** Spot-red ink strategy; monochrome thermal targets reject spot-red layers. */
export type BicolorMode =
  | { mode: "monochrome" }
  | { mode: "dual_head" }
  | { mode: "preprinted_stock"; slots: PreprintedSlot[] };

export interface CompileOptions {
  target: CompileTarget;
  dpi?: SupportedDpi;
  copies?: number;
  speed?: number;
  darkness?: number;
  offset_x_um?: number;
  offset_y_um?: number;
  force_full_raster?: boolean;
  sheet_layout?: SheetLayoutOptions;
  reference_date?: string;
  holiday_country?: string;
  bicolor?: BicolorMode;
}

/** Document section a structural diff entry belongs to. */
export type StructuralDiffSection =
  | "document"
  | "canvas"
  | "variables"
  | "computed"
  | "fragments"
  | "rfid"
  | "translations"
  | "layers";

export type StructuralDiffKind = "added" | "removed" | "modified" | "reordered";

/**
 * One structural change between two label revisions, as zetik-ir `DiffEntry`
 * serializes it. `before` and `after` are display strings (numbers in decimal,
 * objects as canonical JSON); a reorder carries the old and new indices.
 */
export interface StructuralDiffEntry {
  section: StructuralDiffSection;
  path: string;
  kind: StructuralDiffKind;
  before?: string;
  after?: string;
}

/** Maximum legacy printer stream size accepted by `migrateLegacyStream` (512 KiB). */
export const MAX_LEGACY_STREAM_BYTES = 512 * 1024;

/** Detected or requested legacy printer language for Zetik Migrate Live. */
export type LegacyLanguage = "zpl" | "tspl";

/** Options accepted by `WasmClient.migrateLegacyStream`. */
export interface MigrateStreamOptions {
  dpi?: SupportedDpi;
  language?: LegacyLanguage;
  strict?: boolean;
  document_id?: string;
  ink_rgba?: [number, number, number, number];
  media_rgba?: [number, number, number, number];
}

export type MigrationEquivalence = "equivalent" | "not_equivalent" | "incomplete";

export type MigrationLayerRule = "dots" | "text_box" | "barcode_data";

export interface MigrationLayerResult {
  kind: string;
  rule: MigrationLayerRule;
  offset: number;
  line: number;
  layer_ids: string[];
  passed: boolean;
  detail: string;
}

export interface MigrationEquivalenceVerdict {
  outcome: MigrationEquivalence;
  tolerances: {
    shape_dots: number;
    text_dots: number;
  };
  label_size_matches: boolean;
  stray_dots_outside_elements: number;
  layers: MigrationLayerResult[];
}

export interface MigrationImportedVariable {
  name: string;
  kind: "string" | "counter";
  command: string;
  field_number: number | null;
  sample: string | null;
  counter: unknown;
  layer_ids: string[];
  offset: number;
  line: number;
}

export interface MigrationSkippedCommand {
  name: string;
  offset: number;
  line: number;
  reason: unknown;
}

export interface MigrationRasterFallback {
  kind: string;
  command: string;
  reason: string;
  layer_id: string;
  asset_ref: string;
  bounds: DotBounds;
  offset: number;
  line: number;
}

export interface MigrationEmbeddedImage {
  command: string;
  layer_id: string;
  asset_ref: string;
  bounds: DotBounds;
  offset: number;
  line: number;
}

export interface MigrationNativeElement {
  kind: string;
  layer_ids: string[];
  offset: number;
  line: number;
}

export interface MigrationReport {
  detected_language: LegacyLanguage;
  dpi: number;
  width_dots: number;
  height_dots: number;
  incomplete: boolean;
  document_json: string;
  variables: MigrationImportedVariable[];
  skipped_commands: MigrationSkippedCommand[];
  raster_fallbacks: MigrationRasterFallback[];
  embedded_images: MigrationEmbeddedImage[];
  native_elements: MigrationNativeElement[];
  verdict: MigrationEquivalenceVerdict | null;
  matched_layers: number;
  total_layers: number;
  pixel_match_bps: number;
  support_matrix_version: string;
}

export interface MigrationFrameResult {
  report: MigrationReport;
  referenceWidthDots: number;
  referenceHeightDots: number;
  referenceRgba: Uint8ClampedArray;
  reconstructedWidthDots: number;
  reconstructedHeightDots: number;
  reconstructedRgba: Uint8ClampedArray;
}

export type DemoSignatureMeaning =
  | "APPROVED_FOR_PRODUCTION"
  | "REJECTED_QA"
  | "RETIRED_OBSOLETE";

export interface DemoApprovalRequest {
  revision_sha512: string;
  reviewer_id: string;
  signature_meaning: DemoSignatureMeaning;
  regulatory_reason: string;
  signed_at_iso: string;
  seed_hex?: string;
}

export interface DemoApprovalPayload {
  ephemeral_demo: boolean;
  regulatory_reason: string;
  reviewer_id: string;
  revision_sha512: string;
  signature_meaning: DemoSignatureMeaning;
  signed_at_iso: string;
}

export interface DemoApprovalSeal {
  suite: string;
  domain: string;
  ephemeral_demo: true;
  payload: DemoApprovalPayload;
  canonical_payload: string;
  signed_message_digest: string;
  verification_status: boolean;
  public_key_hex: string;
  signature_hex: string;
  ed25519_sig_bytes: number;
  ml_dsa_65_sig_bytes: number;
  composite_sig_bytes: number;
}

export interface DemoApprovalVerifyRequest {
  public_key_hex: string;
  canonical_payload: string;
  signature_hex: string;
}

export interface DemoApprovalVerification {
  valid: boolean;
  suite: string | null;
  domain: string;
  ephemeral_demo: boolean;
  reason?: string;
}

/** Injectable async interface backed by the zetik-wasm Web Worker or a Vitest double. */
export interface WasmClient {
  renderPreview(
    docJson: string,
    dataJson?: string,
    options?: PreviewOptions,
  ): Promise<PreviewFrameResult>;
  auditLabel(
    docJson: string,
    dataJson?: string,
    options?: AuditLabelOptions,
  ): Promise<LabelAuditReport>;
  auditGs1String(rawInput: string, options?: AuditStringOptions): Promise<Gs1AuditReport>;
  compile(docJson: string, dataJson: string, options: CompileOptions): Promise<Uint8Array>;
  /** Resolves the EPC the document's RFID block encodes for one data record. */
  previewRfidEpc(docJson: string, dataJson?: string): Promise<EpcOutcome>;
  /** Decodes an EPC bank hex string (SSCC-96, SGTIN-96 or raw). */
  decodeEpc(hex: string): Promise<EpcOutcome>;
  /** Builds the NFC NDEF URI record of a GS1 Digital Link (KMAC tag included). */
  previewNdefUri(digitalLink: string): Promise<NdefOutcome>;
  /** Lists the structural changes between two label documents (zetik-ir `structural_diff`). */
  structuralDiff(oldDocJson: string, newDocJson: string): Promise<StructuralDiffEntry[]>;
  /** Decompiles a legacy ZPL/TSPL stream and renders reference + reconstructed RGBA frames. */
  migrateLegacyStream(
    streamBytes: Uint8Array,
    options?: MigrateStreamOptions,
  ): Promise<MigrationFrameResult>;
  /** Signs a canonical 21 CFR Part 11 ephemeral demo approval with Ed25519 + ML-DSA-65. */
  signDemoApproval(request: DemoApprovalRequest): Promise<DemoApprovalSeal>;
  /** Independently verifies an Ed25519 + ML-DSA-65 demo approval seal. */
  verifyDemoApproval(request: DemoApprovalVerifyRequest): Promise<DemoApprovalVerification>;
  dispose(): void;
}

/** Minimal wasm-bindgen PreviewFrame contract consumed inside the Web Worker. */
export interface WasmPreviewFrameLike {
  readonly width_dots: number;
  readonly height_dots: number;
  readonly page_count: number;
  readonly rgba: Uint8Array;
  readonly overlays_json: string;
  free(): void;
}

/** Minimal wasm-bindgen MigrationFrame contract consumed inside the Web Worker. */
export interface WasmMigrationFrameLike {
  readonly report_json: string;
  readonly reference_width_dots: number;
  readonly reference_height_dots: number;
  readonly reference_rgba: Uint8Array;
  readonly reconstructed_width_dots: number;
  readonly reconstructed_height_dots: number;
  readonly reconstructed_rgba: Uint8Array;
  free(): void;
}

/** Minimal zetik-wasm ES module contract consumed inside the Web Worker. */
export interface ZetikWasmModule {
  render_preview_rgba(
    doc_json: string,
    data_json: string,
    options_json: string,
  ): WasmPreviewFrameLike;
  audit_gs1_and_dpi(doc_json: string, data_json: string, options_json: string): string;
  audit_gs1_string(raw_input: string, options_json: string): string;
  compile_to_printer_lang(
    doc_json: string,
    data_json: string,
    options_json: string,
  ): Uint8Array;
  preview_rfid_epc(doc_json: string, data_json: string): string;
  decode_epc(hex: string): string;
  preview_ndef_uri(digital_link: string): string;
  structural_diff_json(old_json: string, new_json: string): string;
  migrate_legacy_stream(stream_bytes: Uint8Array, options_json: string): WasmMigrationFrameLike;
  sign_demo_approval(request_json: string): string;
  verify_demo_approval(request_json: string): string;
}

export type WorkerRequest =
  | {
      id: number;
      method: "renderPreview";
      docJson: string;
      dataJson: string;
      optionsJson: string;
    }
  | {
      id: number;
      method: "auditLabel";
      docJson: string;
      dataJson: string;
      optionsJson: string;
    }
  | {
      id: number;
      method: "auditGs1String";
      rawInput: string;
      optionsJson: string;
    }
  | {
      id: number;
      method: "compile";
      docJson: string;
      dataJson: string;
      optionsJson: string;
    }
  | {
      id: number;
      method: "previewRfidEpc";
      docJson: string;
      dataJson: string;
    }
  | {
      id: number;
      method: "decodeEpc";
      hex: string;
    }
  | {
      id: number;
      method: "previewNdefUri";
      digitalLink: string;
    }
  | {
      id: number;
      method: "structuralDiff";
      oldJson: string;
      newJson: string;
    }
  | {
      id: number;
      method: "migrateLegacyStream";
      streamBytes: Uint8Array;
      optionsJson: string;
    }
  | {
      id: number;
      method: "signDemoApproval";
      requestJson: string;
    }
  | {
      id: number;
      method: "verifyDemoApproval";
      requestJson: string;
    };

export interface TransferablePreviewPayload {
  widthDots: number;
  heightDots: number;
  pageCount: number;
  rgbaBuffer: ArrayBuffer;
  overlays: OverlayBox[];
}

export interface TransferableMigrationPayload {
  report: MigrationReport;
  referenceWidthDots: number;
  referenceHeightDots: number;
  referenceRgbaBuffer: ArrayBuffer;
  reconstructedWidthDots: number;
  reconstructedHeightDots: number;
  reconstructedRgbaBuffer: ArrayBuffer;
}

export type WorkerResponse =
  | {
      id: number;
      ok: true;
      method: "renderPreview";
      result: TransferablePreviewPayload;
    }
  | {
      id: number;
      ok: true;
      method: "auditLabel";
      result: LabelAuditReport;
    }
  | {
      id: number;
      ok: true;
      method: "auditGs1String";
      result: Gs1AuditReport;
    }
  | {
      id: number;
      ok: true;
      method: "compile";
      result: ArrayBuffer;
    }
  | {
      id: number;
      ok: true;
      method: "previewRfidEpc" | "decodeEpc";
      result: EpcOutcome;
    }
  | {
      id: number;
      ok: true;
      method: "previewNdefUri";
      result: NdefOutcome;
    }
  | {
      id: number;
      ok: true;
      method: "structuralDiff";
      result: StructuralDiffEntry[];
    }
  | {
      id: number;
      ok: true;
      method: "migrateLegacyStream";
      result: TransferableMigrationPayload;
    }
  | {
      id: number;
      ok: true;
      method: "signDemoApproval";
      result: DemoApprovalSeal;
    }
  | {
      id: number;
      ok: true;
      method: "verifyDemoApproval";
      result: DemoApprovalVerification;
    }
  | {
      id: number;
      ok: false;
      error: string;
    };

/** Minimal Worker transport interface to allow deterministic testing of the worker protocol. */
export interface WorkerLike {
  postMessage(message: WorkerRequest): void;
  terminate(): void;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent<WorkerResponse>) => void,
  ): void;
  addEventListener(type: "error", listener: (event: ErrorEvent) => void): void;
  removeEventListener(
    type: "message",
    listener: (event: MessageEvent<WorkerResponse>) => void,
  ): void;
  removeEventListener(type: "error", listener: (event: ErrorEvent) => void): void;
}
