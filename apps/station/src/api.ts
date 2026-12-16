export type StationOperatorRole = "OPERATOR" | "OPERATOR_REPRINT" | "SUPERVISOR";

export interface StationOperatorPublic {
  id: string;
  display_name: string;
  role: StationOperatorRole;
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

export interface StationWorkOrderView {
  id: string;
  of_number: string;
  product_id: string;
  locked_lot: string;
  target_quantity: number;
  printed_quantity: number;
  status: "QUEUED" | "ACTIVE" | "COMPLETED" | "CANCELLED";
  metadata: Record<string, unknown>;
  created_at: string;
  updated_at: string;
  product: StationProductRecord;
}

export interface StationKioskSummary {
  id: string;
  name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
}

export type MatchVerifyPhase = "PRE_PRINT" | "POST_PRINT";

export interface MatchVerifyLockInfo {
  phase: MatchVerifyPhase;
  expected: string;
  scanned: string;
  reason: string;
  operator_id: string | null;
  work_order_id: string | null;
  locked_at: string;
  ledger_ref: string | null;
}

export interface MatchVerifyStatus {
  pre_print_enabled: boolean;
  post_print_enabled: boolean;
  pre_print_verified: boolean;
  post_print_pending: boolean;
  post_print_job_id: string | null;
  locked: boolean;
  lock_info: MatchVerifyLockInfo | null;
}

export interface MatchVerifyLockedEvent {
  station_id: string;
  phase: MatchVerifyPhase;
  expected: string;
  scanned: string;
  reason: string;
  operator_id: string | null;
  work_order_id: string | null;
  locked_at: string;
  ledger_ref: string | null;
}

export interface MatchVerifyClearedEvent {
  station_id: string;
  supervisor_id: string;
  supervisor_name: string;
  cleared_at: string;
  ledger_ref: string;
}

export interface MatchVerifyScanResponse {
  matched: boolean;
  locked: boolean;
  phase: MatchVerifyPhase;
  expected: string;
  scanned: string;
  message: string;
  ledger_ref: string | null;
  station_state: StationStateSnapshot;
}

export interface MatchVerifyUnlockResponse {
  unlocked: boolean;
  supervisor: StationOperatorPublic;
  ledger_ref: string;
  station_state: StationStateSnapshot;
}

export type ScaleStatus = "OK" | "MOTION" | "OVERLOAD" | "UNDERLOAD" | "DISCONNECTED";

export type AutoPrintPhase =
  | "IDLE"
  | "WEIGHING"
  | "STABLE_PENDING"
  | "PRINTED"
  | "WAIT_ZERO_RETURN"
  | "OUT_OF_TOLERANCE"
  | "SCALE_FAULT";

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

export interface AutoPrintTriggeredEvent {
  station_id: string;
  scale_id: string;
  job_id: string;
  cycle_id: number;
  weight_net_mg: number;
  weight_tare_mg: number;
  weight_gross_mg: number;
  gs1_310n_ai: string;
  gs1_310n_value: string;
  ledger_ref: string | null;
  triggered_at: string;
}

export interface StationStateSnapshot {
  station_id: string;
  station_name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  active_operator: StationOperatorPublic | null;
  active_work_order: StationWorkOrderView | null;
  auto_print_enabled: boolean;
  allow_remote_tare_zero?: boolean;
  weighing_phase?: AutoPrintPhase;
  weighing_alert?: string | null;
  last_weight?: ScaleWeightSnapshot | null;
  match_verify_locked: boolean;
  match_verify?: MatchVerifyStatus;
  last_job_id: string | null;
  visible_fields?: string[];
  updated_at: string;
}

export interface StationPreviewResponse {
  template_commit_id: string;
  dpi: number;
  width_px: number;
  height_px: number;
  png_base64: string;
  diagnostics: Array<{
    code: string;
    severity: string;
    message: string;
  }>;
}

export interface StationPrintResponse {
  job_id: string;
  status: string;
  deduplicated: boolean;
  /** Verified labels only; voided RFID labels are counted in `void_count`. */
  total_labels: number;
  /** RFID labels voided on this job; omitted by the edge when zero. */
  void_count?: number;
  ledger_ref: string | null;
}

export type RfidVoidReason = "no_read_back" | "epc_mismatch" | "operator_void";

/** One voided RFID label, streamed as the `rfid_voided` SSE event. */
export interface RfidVoidedEvent {
  type?: "rfid_voided";
  job_id: string;
  pool_id: string;
  sequence: number;
  /** Re-issued SSCC; absent for SGTIN-96 and raw hex labels. */
  sscc?: string;
  attempt: number;
  reason: RfidVoidReason;
  intended_epc: string;
  read_back_epc?: string;
  void_count: number;
}

/** Failover record carried by the `rfid_failover` SSE event. */
export interface RfidFailoverRecord {
  from_printer_id: string;
  to_printer_id: string;
  reason: string;
  at_sequence: number;
}

/** RFID job moved to a backup printer after consecutive dead chips. */
export interface RfidFailoverEvent {
  type?: "rfid_failover";
  job_id: string;
  pool_id: string;
  sscc?: string;
  consecutive_voids: number;
  record: RfidFailoverRecord;
}

/** RFID job paused because no RFID-capable backup printer is online. */
export interface RfidPausedEvent {
  type?: "rfid_paused";
  job_id: string;
  pool_id: string;
  printer_id?: string;
  sequence: number;
  sscc?: string;
  consecutive_voids: number;
}

/** Authorized operator resumed a paused RFID job, streamed as `rfid_resumed`. */
export interface RfidResumedEvent {
  type?: "rfid_resumed";
  job_id: string;
  pool_id: string;
  actor_id: string;
  resumed_from_sequence: number;
  sscc?: string;
}

/** Persisted summary of a `PAUSED` RFID print job awaiting authorized resume. */
export interface PausedRfidJobSummary {
  job_id: string;
  pool_id: string;
  printer_id?: string;
  paused_sequence: number;
  total_labels: number;
  confirmed_count: number;
  remaining_labels: number;
  void_count: number;
  consecutive_voids: number;
  next_sscc?: string;
  pause_reason: string;
  paused_at: string;
  updated_at: string;
}

/** Failover or pause alert shown by the Station RFID failover banner. */
export type RfidFailoverAlert =
  | { kind: "failover"; event: RfidFailoverEvent }
  | { kind: "paused"; event: RfidPausedEvent };

/** Cumulative `~RV` encode counters of one RFID printer. */
export interface RfidCounters {
  valid: number;
  void: number;
}

/** Operator choice for a lost read-back the counters could not explain. */
export type RfidDecision = "confirm" | "void";

/** Lost read-back awaiting an operator decision, streamed as `rfid_reconciliation_required`. */
export interface RfidReconciliationRequiredEvent {
  type?: "rfid_reconciliation_required";
  decision_id: string;
  job_id: string;
  pool_id: string;
  printer_id?: string;
  sequence: number;
  /** Serial at stake; absent for SGTIN-96 and raw hex labels. */
  sscc?: string;
  intended_epc: string;
  /** Counters the edge expected before the label, when known. */
  expected?: RfidCounters;
  /** Counters the printer reported after the label, when readable. */
  observed?: RfidCounters;
}

/** Recorded operator decision, streamed as `rfid_reconciliation_resolved`. */
export interface RfidReconciliationResolvedEvent {
  type?: "rfid_reconciliation_resolved";
  decision_id: string;
  job_id: string;
  pool_id: string;
  decision: RfidDecision;
  actor_id: string;
}

/** Edge acknowledgement of a recorded decision. */
export interface RfidDecisionResponse {
  decision_id: string;
  decision: RfidDecision;
  actor_id: string;
}

/** Per-job VOID state shown by the Station banner. */
export interface RfidVoidState {
  job_id: string;
  void_count: number;
  sscc: string | null;
  reason: RfidVoidReason | null;
}

export interface StationProfileRecord {
  id: string;
  name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  auto_print_config: Record<string, unknown>;
  match_verify_config: Record<string, unknown>;
  allow_remote_tare_zero: boolean;
  reprint_reasons: string[];
  max_reprints_per_job: number | null;
  visible_fields: string[];
  created_at: string;
  updated_at: string;
}

export interface StationPrintJobSummary {
  job_id: string;
  station_id: string;
  pool_id: string;
  template_commit_id: string | null;
  quantity: number;
  work_order_id: string | null;
  of_number: string | null;
  sku: string | null;
  locked_lot: string | null;
  sscc: string | null;
  operator_id: string | null;
  reprint_count: number;
  max_reprints_per_job: number | null;
  created_at: string;
}

export interface ControlledReprintRequest {
  original_job_id: string;
  reason: string;
  note?: string;
  supervisor_badge?: string;
  supervisor_pin?: string;
  supervisor_operator_id?: string;
  idempotency_key?: string;
}

export interface ControlledReprintResponse {
  job_id: string;
  original_job_id: string;
  status: string;
  deduplicated: boolean;
  total_labels: number;
  reprint_count: number;
  max_reprints_per_job: number | null;
  reprint_reason: string;
  reprint_note?: string;
  reprint_operator: string;
  approver_operator?: string;
  ledger_ref: string | null;
}

export interface StationSseHandlers {
  onStationState: (snapshot: StationStateSnapshot) => void;
  onMatchVerifyLocked?: (event: MatchVerifyLockedEvent) => void;
  onMatchVerifyCleared?: (event: MatchVerifyClearedEvent) => void;
  onScaleWeight?: (snapshot: ScaleWeightSnapshot) => void;
  onAutoPrintTriggered?: (event: AutoPrintTriggeredEvent) => void;
  onRfidVoided?: (event: RfidVoidedEvent) => void;
  onRfidFailover?: (event: RfidFailoverEvent) => void;
  onRfidPaused?: (event: RfidPausedEvent) => void;
  onRfidResumed?: (event: RfidResumedEvent) => void;
  onRfidReconciliationRequired?: (event: RfidReconciliationRequiredEvent) => void;
  onRfidReconciliationResolved?: (event: RfidReconciliationResolvedEvent) => void;
  onConnectionChange: (connected: boolean) => void;
}

/** License status kinds served by `GET /api/v1/license`. */
export type StationLicenseStatusKind = "community" | "valid" | "grace" | "expired";

/** Subset of the Edge license view the station activation panel reads. */
export interface StationLicenseView {
  status: StationLicenseStatusKind;
  license_id: string | null;
  hardware_fingerprint: string;
  fountain: { recovered: number; needed: number } | null;
}

/** Answer to one Fountain Code frame posted to `/api/v1/license/fountain/frames`. */
export interface StationFountainFrameResponse {
  complete: boolean;
  recovered: number;
  needed: number;
  license: StationLicenseView;
}

export interface StationApiClient {
  listKiosks(): Promise<StationKioskSummary[]>;
  /** Reads the node license (any signed-in session). */
  getLicense?: () => Promise<StationLicenseView>;
  /** Posts one optical Fountain Code frame (Edge administrator session required). */
  submitLicenseFrame?: (frame: string) => Promise<StationFountainFrameResponse>;
  getProfile(stationId: string): Promise<StationProfileRecord>;
  getState(stationId: string): Promise<StationStateSnapshot>;
  login(
    stationId: string,
    credentials: { badge?: string; pin?: string; operator_id?: string },
  ): Promise<StationStateSnapshot>;
  logout(stationId: string): Promise<StationStateSnapshot>;
  listWorkOrders(): Promise<StationWorkOrderView[]>;
  listProducts(): Promise<StationProductRecord[]>;
  selectWorkOrder(
    stationId: string,
    selector: { work_order_id?: string; of_number?: string; product_id?: string },
  ): Promise<StationStateSnapshot>;
  renderPreview(stationId: string, variables?: Record<string, unknown>): Promise<StationPreviewResponse>;
  printManual(
    stationId: string,
    payload: { quantity: number; variables?: Record<string, unknown> },
  ): Promise<StationPrintResponse>;
  setAutoPrint?(stationId: string, enabled: boolean): Promise<StationStateSnapshot>;
  scaleTare?(stationId: string): Promise<ScaleWeightSnapshot>;
  scaleZero?(stationId: string): Promise<ScaleWeightSnapshot>;
  listRecentJobs(stationId: string, limit?: number): Promise<StationPrintJobSummary[]>;
  reprintJob(
    stationId: string,
    payload: ControlledReprintRequest,
  ): Promise<ControlledReprintResponse>;
  verifyMatchScan?: (
    stationId: string,
    payload: { payload: string; phase?: MatchVerifyPhase },
  ) => Promise<MatchVerifyScanResponse>;
  unlockMatchVerify?: (
    stationId: string,
    credentials: { badge?: string; pin?: string; operator_id?: string; note?: string },
  ) => Promise<MatchVerifyUnlockResponse>;
  decideRfidReconciliation?: (
    decisionId: string,
    decision: RfidDecision,
  ) => Promise<RfidDecisionResponse>;
  listPausedRfidJobs?: (poolId?: string) => Promise<PausedRfidJobSummary[]>;
  resumePausedRfidJob?: (jobId: string) => Promise<StationPrintResponse>;
  subscribeEvents(handlers: StationSseHandlers): () => void;
}

async function parseJsonOrThrow<T>(response: Response): Promise<T> {
  if (!response.ok) {
    let message = `HTTP ${response.status}`;
    try {
      const errBody = (await response.json()) as { message?: string; error?: string };
      message = errBody.message ?? errBody.error ?? message;
    } catch {
      // keep status fallback
    }
    throw new Error(message);
  }
  return (await response.json()) as T;
}

export function createHttpStationApiClient(baseUrl = ""): StationApiClient {
  const request = async <T>(path: string, init?: RequestInit): Promise<T> => {
    const res = await fetch(`${baseUrl}${path}`, {
      credentials: "include",
      headers: {
        "Content-Type": "application/json",
        ...(init?.headers ?? {}),
      },
      ...init,
    });
    return parseJsonOrThrow<T>(res);
  };

  return {
    listKiosks: () => request<StationKioskSummary[]>("/api/v1/stations/kiosk"),
    getLicense: () => request<StationLicenseView>("/api/v1/license"),
    submitLicenseFrame: (frame) =>
      request<StationFountainFrameResponse>("/api/v1/license/fountain/frames", {
        method: "POST",
        headers: { "Content-Type": "text/plain; charset=utf-8" },
        body: frame,
      }),
    getProfile: (stationId) =>
      request<StationProfileRecord>(`/api/v1/stations/${encodeURIComponent(stationId)}`),
    getState: (stationId) =>
      request<StationStateSnapshot>(`/api/v1/stations/${encodeURIComponent(stationId)}/state`),
    login: (stationId, credentials) =>
      request<StationStateSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/auth/login`,
        {
          method: "POST",
          body: JSON.stringify(credentials),
        },
      ),
    logout: (stationId) =>
      request<StationStateSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/auth/logout`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    listWorkOrders: () => request<StationWorkOrderView[]>("/api/v1/station-work-orders"),
    listProducts: () => request<StationProductRecord[]>("/api/v1/station-products"),
    selectWorkOrder: (stationId, selector) =>
      request<StationStateSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/select-work-order`,
        {
          method: "POST",
          body: JSON.stringify(selector),
        },
      ),
    renderPreview: (stationId, variables) =>
      request<StationPreviewResponse>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/preview`,
        {
          method: "POST",
          body: JSON.stringify(variables ? { variables } : {}),
        },
      ),
    printManual: (stationId, payload) =>
      request<StationPrintResponse>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/print`,
        {
          method: "POST",
          body: JSON.stringify(payload),
        },
      ),
    setAutoPrint: (stationId, enabled) =>
      request<StationStateSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/auto-print`,
        {
          method: "POST",
          body: JSON.stringify({ enabled }),
        },
      ),
    scaleTare: (stationId) =>
      request<ScaleWeightSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/scale/tare`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    scaleZero: (stationId) =>
      request<ScaleWeightSnapshot>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/scale/zero`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    listRecentJobs: (stationId, limit = 20) =>
      request<StationPrintJobSummary[]>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/jobs?limit=${encodeURIComponent(String(limit))}`,
      ),
    reprintJob: (stationId, payload) =>
      request<ControlledReprintResponse>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/reprint`,
        {
          method: "POST",
          body: JSON.stringify(payload),
        },
      ),
    verifyMatchScan: (stationId, payload) =>
      request<MatchVerifyScanResponse>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/match-verify/scan`,
        {
          method: "POST",
          body: JSON.stringify(payload),
        },
      ),
    unlockMatchVerify: (stationId, credentials) =>
      request<MatchVerifyUnlockResponse>(
        `/api/v1/stations/${encodeURIComponent(stationId)}/match-verify/unlock`,
        {
          method: "POST",
          body: JSON.stringify(credentials),
        },
      ),
    decideRfidReconciliation: (decisionId, decision) =>
      request<RfidDecisionResponse>(
        `/api/v1/rfid/decisions/${encodeURIComponent(decisionId)}`,
        {
          method: "POST",
          body: JSON.stringify({ decision }),
        },
      ),
    listPausedRfidJobs: (poolId) =>
      request<PausedRfidJobSummary[]>(
        poolId
          ? `/api/v1/rfid/paused-jobs?pool_id=${encodeURIComponent(poolId)}`
          : "/api/v1/rfid/paused-jobs",
      ),
    resumePausedRfidJob: (jobId) =>
      request<StationPrintResponse>(
        `/api/v1/jobs/${encodeURIComponent(jobId)}/resume`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    subscribeEvents: (handlers) => {
      if (typeof EventSource === "undefined") {
        handlers.onConnectionChange(false);
        return () => {};
      }
      const source = new EventSource(`${baseUrl}/api/v1/events`, { withCredentials: true });
      source.onopen = () => {
        handlers.onConnectionChange(true);
      };
      source.onerror = () => {
        handlers.onConnectionChange(false);
      };
      // Forwards one named SSE event to its handler, skipping malformed payloads.
      const listen = <T>(name: string, handler: ((payload: T) => void) | undefined) => {
        if (!handler) {
          return;
        }
        source.addEventListener(name, (event) => {
          try {
            handler(JSON.parse((event as MessageEvent<string>).data) as T);
          } catch {
            // ignore malformed event payload
          }
        });
      };
      listen<StationStateSnapshot>("station_state", handlers.onStationState);
      listen<MatchVerifyLockedEvent>("match_verify_locked", handlers.onMatchVerifyLocked);
      listen<MatchVerifyClearedEvent>("match_verify_cleared", handlers.onMatchVerifyCleared);
      listen<RfidVoidedEvent>("rfid_voided", handlers.onRfidVoided);
      listen<RfidFailoverEvent>("rfid_failover", handlers.onRfidFailover);
      listen<RfidPausedEvent>("rfid_paused", handlers.onRfidPaused);
      listen<RfidResumedEvent>("rfid_resumed", handlers.onRfidResumed);
      listen<RfidReconciliationRequiredEvent>(
        "rfid_reconciliation_required",
        handlers.onRfidReconciliationRequired,
      );
      listen<RfidReconciliationResolvedEvent>(
        "rfid_reconciliation_resolved",
        handlers.onRfidReconciliationResolved,
      );
      listen<ScaleWeightSnapshot>("scale_weight", handlers.onScaleWeight);
      listen<AutoPrintTriggeredEvent>("auto_print_triggered", handlers.onAutoPrintTriggered);
      return () => {
        source.close();
      };
    },
  };
}
