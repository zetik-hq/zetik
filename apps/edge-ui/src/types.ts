export type ApiKeyScope = "print" | "supervise" | "connector" | "admin" | "station";

export type StationOperatorRole = "OPERATOR" | "OPERATOR_REPRINT" | "SUPERVISOR";

export type StationWorkOrderStatus = "QUEUED" | "ACTIVE" | "COMPLETED" | "CANCELLED";

export type ScaleProtocol =
  | "METTLER_TOLEDO_SICS"
  | "OHAUS"
  | "SARTORIUS"
  | "PRECIA_MOLEN"
  | "VIRTUAL";

export type ScaleTransportType = "TCP" | "SERIAL" | "VIRTUAL";

export type SerialParity = "NONE" | "EVEN" | "ODD";

export type ScaleStatus = "OK" | "MOTION" | "OVERLOAD" | "UNDERLOAD" | "DISCONNECTED";

export type PoolRole = "PRIMARY" | "STANDBY_FAILOVER" | "LOAD_BALANCED";

export type WearAlertLevel = "NORMAL" | "AMBER" | "RED";

export type WatchedFileFormat = "CSV" | "XML" | "TXT";

export type PrinterHealth =
  | { state: "online" }
  | { state: "faulted"; reason: string };

export interface AuthStatusResponse {
  bootstrapped: boolean;
  authenticated: boolean;
  actor_id: string | null;
  scope: ApiKeyScope | null;
}

export interface LoginAdminResponse {
  session_id: string;
  username: string;
  expires_at: string;
}

export interface ApiKeyRecord {
  id: string;
  name: string;
  key_prefix: string;
  scope: ApiKeyScope;
  revoked_at: string | null;
  expires_at: string | null;
  last_used_at: string | null;
  created_at: string;
}

export interface IssuedApiKey {
  api_key: string;
  record: ApiKeyRecord;
}

export interface IssuedPairingKey {
  id: string;
  pairing_key: string;
  node_id: string;
  edge_url: string;
  relay_url?: string | null;
  expires_at: string;
  expires_at_ms: number;
}

export interface PrinterPoolRecord {
  id: string;
  site_id: string;
  name: string;
  failover_policy: string;
  max_in_flight: number;
  created_at: string;
  updated_at: string;
}

export interface PrinterEndpointRecord {
  id: string;
  pool_id: string;
  name: string;
  host: string;
  port: number;
  protocol: string;
  role: PoolRole;
  dpi: number;
  head_odometer_um: number;
  head_max_um: number;
  status: string;
  last_seen_at: string | null;
  created_at: string;
  updated_at: string;
  rfid?: PrinterRfidCalibration;
}

/** Per-printer RFID calibration (ZPL `^RS` / `^RW` parameters and VOID policy). */
export interface PrinterRfidCalibration {
  rfid_capable: boolean;
  max_attempts: number;
  void_length_dots: number | null;
  write_power: number | null;
  encode_position: string | null;
  max_consecutive_voids: number;
}

/** One `VOID_RFID` ledger event attributed to a printer. */
export interface PrinterVoidLogEntry {
  seq_no: number;
  occurred_at: string;
  job_id: string;
  sscc?: string | null;
  attempt: number;
  reason: string;
  intended_epc: string;
  read_back_epc?: string | null;
}

export interface PrinterSnapshot {
  id: string;
  name: string;
  role: PoolRole;
  health: PrinterHealth;
  printed_labels: number;
  head_odometer_mm: number;
  total_um: number;
  head_limit_mm: number;
  wear_level: WearAlertLevel;
  /** Optional ISO/IEC 15415/15416 Vision camera grade badge when equipped. */
  vision_grade?: "A" | "B" | "C" | "D" | "F";
}

export interface PoolOverview {
  pool: PrinterPoolRecord;
  endpoints: PrinterEndpointRecord[];
  live_printers: PrinterSnapshot[];
}

export interface FailoverRecord {
  from_printer_id: string;
  to_printer_id: string;
  reason: string;
  at_sequence: number;
  failover_latency_ms: number;
}

export interface WearAlert {
  printer_id: string;
  level: WearAlertLevel;
  head_odometer_mm: number;
  head_limit_mm: number;
}

export interface TemplateRecord {
  id: string;
  tenant_id: string;
  slug: string;
  name: string;
  description: string;
  active_commit_id: string | null;
  status: string;
  created_at: string;
  updated_at: string;
}

export interface FixedWidthColumn {
  name: string;
  start: number;
  len: number;
}

export interface FieldMappingConfig {
  mappings: Record<string, string>;
  delimiter?: string | null;
  has_headers: boolean;
  xml_record_path?: string | null;
  fixed_widths?: FixedWidthColumn[];
  quantity_field?: string | null;
  height_um?: number | null;
  gap_um?: number | null;
  format?: string | null;
}

export interface WatchedFolderRuleRecord {
  id: string;
  name: string;
  directory_path: string;
  file_format: WatchedFileFormat;
  template_id: string;
  pool_id: string;
  field_mapping: FieldMappingConfig;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface SamplePreviewRequest {
  file_format: WatchedFileFormat;
  sample_content: string;
  delimiter?: string | null;
  has_headers: boolean;
  xml_record_path?: string | null;
  fixed_widths?: FixedWidthColumn[];
}

export interface SamplePreviewResult {
  format: WatchedFileFormat;
  detected_fields: string[];
  sample_rows: Record<string, string>[];
  total_rows: number;
}

export interface AssistStatusResponse {
  active: boolean;
  session_id: string | null;
  code: string | null;
  level: string | null;
  allowed_printer_id: string | null;
  expires_at: string | null;
}

export interface AssistStartResponse {
  session_id: string;
  code: string;
  level: string;
  allowed_printer_id: string | null;
  allowed_printer_ip: string | null;
  allowed_printer_port: number | null;
  expires_at: string;
}

export interface AssistExtendResponse {
  session_id: string;
  expires_at: string;
}

export interface AssistKillResponse {
  session_id: string;
  termination_reason: string;
  duration_ms: number;
  resources_read: string[];
  ledger_seq_no: number;
}

export interface LedgerVerifyResponse {
  valid: boolean;
  total_entries: number;
  sealed_entries: number;
  last_seq_no: number;
  last_entry_hash: string;
  last_sealed_seq_no: number | null;
}

export interface PoolStateEvent {
  pool_id: string;
  printers: PrinterSnapshot[];
}

export type EdgeEvent =
  | { type: "pool_state"; pools: PoolStateEvent[] }
  | { type: "printer_faulted"; pool_id: string; printer_id: string; reason: string }
  | { type: "failover_triggered"; pool_id: string; record: FailoverRecord }
  | {
      type: "odometer_updated";
      pool_id: string;
      printer_id: string;
      head_odometer_mm: number;
      total_um: number;
      head_limit_mm: number;
    }
  | { type: "wear_alert"; pool_id: string; alert: WearAlert }
  | { type: "job_completed"; job_id: string; pool_id: string; total_labels: number }
  | {
      type: "assist_session_started";
      session_id: string;
      code: string;
      level: string;
      allowed_printer_id: string | null;
      expires_at: string;
    }
  | { type: "assist_session_extended"; session_id: string; expires_at: string }
  | {
      type: "assist_session_ended";
      session_id: string;
      termination_reason: string;
      duration_ms: number;
    }
  | ({ type: "scale_weight" } & ScaleWeightSnapshot)
  | ({ type: "station_state" } & StationStateSnapshot)
  | {
      type: "shadow_capture_stopped";
      campaign_id: string;
      site_id: string;
      size_cap_bytes: number;
      captured_bytes: number;
      stopped_at: string;
    };

export interface AutoPrintConfig {
  enabled: boolean;
  debounce_ms: number;
  min_weight_mg: number;
  zero_return_mg: number;
}

export interface MatchVerifyConfig {
  pre_print_enabled: boolean;
  post_print_enabled: boolean;
}

export interface StationProfileRecord {
  id: string;
  name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  auto_print_config: Partial<AutoPrintConfig> & Record<string, unknown>;
  match_verify_config: Partial<MatchVerifyConfig> & Record<string, unknown>;
  allow_remote_tare_zero: boolean;
  reprint_reasons: string[];
  max_reprints_per_job: number | null;
  visible_fields: string[];
  created_at: string;
  updated_at: string;
}

export interface UpsertStationProfileInput {
  id?: string;
  name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  auto_print_config: AutoPrintConfig;
  match_verify_config: MatchVerifyConfig;
  allow_remote_tare_zero: boolean;
  reprint_reasons: string[];
  max_reprints_per_job: number | null;
  visible_fields: string[];
}

export interface StationProductRecord {
  id: string;
  sku: string;
  gtin: string;
  name: string;
  min_target_mg: number | null;
  max_target_mg: number | null;
  photo_mime: string | null;
  photo_url: string | null;
  metadata: Record<string, unknown>;
  created_at: string;
  updated_at: string;
}

export interface UpsertStationProductInput {
  id?: string;
  sku: string;
  gtin: string;
  name: string;
  min_target_mg: number | null;
  max_target_mg: number | null;
  photo_mime?: string | null;
  photo_base64?: string | null;
  metadata?: Record<string, unknown>;
}

export interface StationWorkOrderView {
  id: string;
  of_number: string;
  product_id: string;
  locked_lot: string;
  target_quantity: number;
  printed_quantity: number;
  status: StationWorkOrderStatus;
  metadata: Record<string, unknown>;
  created_at: string;
  updated_at: string;
  product: StationProductRecord;
}

export interface UpsertStationWorkOrderInput {
  id?: string;
  of_number: string;
  product_id: string;
  locked_lot: string;
  target_quantity: number;
  status: StationWorkOrderStatus;
  metadata?: Record<string, unknown>;
}

export interface StationOperatorRecord {
  id: string;
  display_name: string;
  role: StationOperatorRole;
  active: boolean;
  has_pin: boolean;
  created_at: string;
  updated_at: string;
}

export interface CreateStationOperatorInput {
  id?: string;
  display_name: string;
  badge: string;
  pin?: string | null;
  role: StationOperatorRole;
  active: boolean;
}

export interface UpdateStationOperatorInput {
  display_name: string;
  badge?: string | null;
  pin?: string | null;
  role: StationOperatorRole;
  active: boolean;
}

export interface ScaleWeightSnapshot {
  scale_id: string;
  weight_mg: number;
  gross_mg: number;
  tare_mg: number;
  net_mg: number;
  unit: string;
  unit_raw: string;
  stable: boolean;
  status: ScaleStatus;
  timestamp_utc: string;
}

export interface ScaleHealthDiagnostic {
  scale_id: string;
  connected: boolean;
  status: ScaleStatus;
  last_reading: ScaleWeightSnapshot | null;
  last_error: string | null;
  permission_hint: string | null;
  reconnect_count: number;
  frames_parsed: number;
  parse_errors: number;
}

export interface EdgeScaleRecord {
  id: string;
  name: string;
  protocol: ScaleProtocol;
  transport_type: ScaleTransportType;
  host: string | null;
  port: number | null;
  device_path: string | null;
  baud_rate: number;
  data_bits: number;
  parity: SerialParity;
  stop_bits: number;
  poll_interval_ms: number;
  allow_remote_tare_zero: boolean;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface ScaleWithHealth {
  scale: EdgeScaleRecord;
  health: ScaleHealthDiagnostic;
}

export interface CreateScaleInput {
  id?: string;
  name: string;
  protocol: ScaleProtocol;
  transport_type: ScaleTransportType;
  host?: string | null;
  port?: number | null;
  device_path?: string | null;
  baud_rate?: number;
  data_bits?: number;
  parity?: SerialParity;
  stop_bits?: number;
  poll_interval_ms?: number;
  allow_remote_tare_zero?: boolean;
  enabled?: boolean;
}

export interface UpdateScaleInput {
  name?: string;
  protocol?: ScaleProtocol;
  transport_type?: ScaleTransportType;
  host?: string | null;
  port?: number | null;
  device_path?: string | null;
  baud_rate?: number;
  data_bits?: number;
  parity?: SerialParity;
  stop_bits?: number;
  poll_interval_ms?: number;
  allow_remote_tare_zero?: boolean;
  enabled?: boolean;
}

export interface StationStateSnapshot {
  station_id: string;
  station_name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  active_operator: {
    id: string;
    display_name: string;
    role: StationOperatorRole;
  } | null;
  active_work_order: StationWorkOrderView | null;
  auto_print_enabled: boolean;
  match_verify_locked: boolean;
  last_job_id: string | null;
  updated_at: string;
}

/** License status reported by `GET /api/v1/license`. */
export type LicenseStatusKind = "community" | "valid" | "grace" | "expired";

/** Fountain Code reception progress: `recovered` of `needed` source blocks. */
export interface FountainProgress {
  recovered: number;
  needed: number;
}

/** Edge license view (`GET /api/v1/license`). */
export interface LicenseView {
  status: LicenseStatusKind;
  enterprise_features_locked: boolean;
  edition: string;
  license_id: string | null;
  tenant_id: string | null;
  max_sites: number | null;
  hardware_fingerprint: string | null;
  hardware_fingerprint_qr_svg: string | null;
  expires_at_unix_ms: number | null;
  grace_ends_at_unix_ms: number | null;
  grace_reason: string | null;
  expired_at_unix_ms: number | null;
  fountain: FountainProgress | null;
}

/** Answer to one scanned Fountain Code Frame. */
export interface FountainFrameResponse {
  complete: boolean;
  recovered: number;
  needed: number;
  license: LicenseView;
}

/** Answer to a License Delegation Certificate import. */
export interface DelegationImportResponse {
  cert_id: string;
  license: LicenseView;
}

/** One field change a `.zfix` patch would make. */
export interface ZfixChange {
  resource_kind: string;
  resource_id: string;
  field: string;
  before: string | null;
  after: string;
}

/** Visual diff preview of a `.zfix` patch, bound to its SHA-512 digest. */
export interface ZfixPreview {
  patch_id: string;
  summary: string;
  digest_sha512: string;
  token: string;
  token_expires_at_unix_ms: number;
  changes: ZfixChange[];
}

/** Result of an applied `.zfix` patch. */
export interface ZfixApplyResult {
  patch_id: string;
  digest_sha512: string;
  ledger_seq_no: number;
  changes: ZfixChange[];
  imported_commits: unknown[];
}

/** Downloaded `.zdiag` archive. */
export interface ZdiagExport {
  blob: Blob;
  filename: string;
}
