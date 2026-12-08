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

export interface StationStateSnapshot {
  station_id: string;
  station_name: string;
  template_id: string;
  pool_id: string;
  scale_id: string | null;
  active_operator: StationOperatorPublic | null;
  active_work_order: StationWorkOrderView | null;
  auto_print_enabled: boolean;
  match_verify_locked: boolean;
  match_verify?: MatchVerifyStatus;
  last_job_id: string | null;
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
  total_labels: number;
  ledger_ref: string | null;
}

export interface StationSseHandlers {
  onStationState: (snapshot: StationStateSnapshot) => void;
  onMatchVerifyLocked?: (event: MatchVerifyLockedEvent) => void;
  onMatchVerifyCleared?: (event: MatchVerifyClearedEvent) => void;
  onConnectionChange: (connected: boolean) => void;
}

export interface StationApiClient {
  listKiosks(): Promise<StationKioskSummary[]>;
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
  verifyMatchScan?: (
    stationId: string,
    payload: { payload: string; phase?: MatchVerifyPhase },
  ) => Promise<MatchVerifyScanResponse>;
  unlockMatchVerify?: (
    stationId: string,
    credentials: { badge?: string; pin?: string; operator_id?: string; note?: string },
  ) => Promise<MatchVerifyUnlockResponse>;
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
      source.addEventListener("station_state", (event) => {
        try {
          const parsed = JSON.parse((event as MessageEvent<string>).data) as StationStateSnapshot & {
            type?: string;
          };
          handlers.onStationState(parsed);
        } catch {
          // ignore malformed event payload
        }
      });
      source.addEventListener("match_verify_locked", (event) => {
        try {
          const parsed = JSON.parse((event as MessageEvent<string>).data) as MatchVerifyLockedEvent;
          handlers.onMatchVerifyLocked?.(parsed);
        } catch {
          // ignore malformed event payload
        }
      });
      source.addEventListener("match_verify_cleared", (event) => {
        try {
          const parsed = JSON.parse((event as MessageEvent<string>).data) as MatchVerifyClearedEvent;
          handlers.onMatchVerifyCleared?.(parsed);
        } catch {
          // ignore malformed event payload
        }
      });
      return () => {
        source.close();
      };
    },
  };
}
