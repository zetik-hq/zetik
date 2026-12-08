export type ApiKeyScope = "print" | "supervise" | "connector" | "admin";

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
    };
