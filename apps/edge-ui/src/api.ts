import type {
  ApiKeyRecord,
  ApiKeyScope,
  CreateCoderEndpointInput,
  CreateOtVisionCameraInput,
  OtBridgeStatus,
  OtEscalationPolicyRecord,
  OtHandshakeEvent,
  OtPlcProfileInput,
  OtPlcProfileRecord,
  OtVisionCameraRecord,
  VisionEscalationPolicy,
  AssistExtendResponse,
  AssistKillResponse,
  AssistStartResponse,
  AssistStatusResponse,
  AuthStatusResponse,
  CreateScaleInput,
  CreateStationOperatorInput,
  DelegationImportResponse,
  EdgeEvent,
  EdgeScaleRecord,
  ErpBridgeStatus,
  ErpConnectorProfileInput,
  ErpConnectorProfileRecord,
  ErpFieldMappingInput,
  ErpFieldMappingRecord,
  ErpStatusEvent,
  ErpSubscriptionStateRecord,
  ErpTestConnectionResult,
  FailoverRecord,
  FieldMappingConfig,
  FountainFrameResponse,
  IssuedApiKey,
  IssuedPairingKey,
  LedgerVerifyResponse,
  LicenseView,
  LoginAdminResponse,
  PausedRfidJobSummary,
  PoolOverview,
  PrintJobResponse,
  PrinterEndpointRecord,
  PrinterRfidCalibration,
  PrinterVoidLogEntry,
  SamplePreviewRequest,
  SamplePreviewResult,
  ScaleWeightSnapshot,
  ScaleWithHealth,
  StationOperatorRecord,
  StationProductRecord,
  StationProfileRecord,
  StationWorkOrderView,
  TemplateRecord,
  UpdateScaleInput,
  UpdateStationOperatorInput,
  UpsertStationProductInput,
  UpsertStationProfileInput,
  UpsertStationWorkOrderInput,
  WatchedFileFormat,
  WatchedFolderRuleRecord,
  ZdiagExport,
  ZfixApplyResult,
  ZfixPreview,
} from "./types.js";

export class EdgeApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "EdgeApiError";
    this.status = status;
    this.code = code;
  }
}

function parseJsonBody(text: string): unknown {
  if (!text) return null;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return null;
  }
}

function apiErrorFrom(status: number, parsed: unknown): EdgeApiError {
  const errObj =
    parsed && typeof parsed === "object"
      ? (parsed as { error?: string; message?: string })
      : {};
  return new EdgeApiError(
    status,
    errObj.error ?? "http_error",
    errObj.message ?? `Request failed with status ${status}`,
  );
}

async function send(path: string, init: RequestInit): Promise<Response> {
  const headers = new Headers(init.headers);
  if (init.body !== undefined && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }
  return fetch(path, { ...init, headers, credentials: "include" });
}

async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const response = await send(path, init);

  if (response.status === 204) {
    return undefined as T;
  }

  const text = await response.text();
  const parsed = parseJsonBody(text);

  if (!response.ok) {
    throw apiErrorFrom(response.status, parsed);
  }

  return parsed as T;
}

/** Posts a raw file (`.zlic`, `.ldc`, `.zfix`) as `application/octet-stream`. */
function postBinary<T>(
  path: string,
  file: Blob,
  extraHeaders: Record<string, string> = {},
): Promise<T> {
  return requestJson<T>(path, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream", ...extraHeaders },
    body: file,
  });
}

/** File name from a `Content-Disposition: attachment; filename="..."` header. */
export function attachmentFilename(header: string | null, fallback: string): string {
  const match = header ? /filename="?([^";]+)"?/i.exec(header) : null;
  return match?.[1] ?? fallback;
}

export interface CreateWatchedFolderInput {
  name: string;
  directory_path: string;
  file_format: WatchedFileFormat;
  template_id: string;
  pool_id: string;
  field_mapping: FieldMappingConfig;
  enabled: boolean;
}

/** Authentication and API key management operations. */
export interface AuthClient {
  getAuthStatus(): Promise<AuthStatusResponse>;
  bootstrapAdmin(username: string, password: string): Promise<void>;
  loginAdmin(username: string, password: string): Promise<LoginAdminResponse>;
  logoutAdmin(): Promise<void>;
  listApiKeys(): Promise<ApiKeyRecord[]>;
  createApiKey(name: string, scope: ApiKeyScope): Promise<IssuedApiKey>;
  createPairingKey(name?: string): Promise<IssuedPairingKey>;
  rotateApiKey(id: string): Promise<IssuedApiKey>;
  revokeApiKey(id: string): Promise<void>;
}

/** Fleet pool, printer failover, RFID, template, and ledger operations. */
export interface PoolClient {
  listPools(): Promise<PoolOverview[]>;
  triggerManualFailover(
    poolId: string,
    fromPrinterId: string,
    reason?: string,
  ): Promise<FailoverRecord>;
  recoverPrinter(poolId: string, printerId: string): Promise<PoolOverview>;
  updatePrinterRfidCalibration(
    poolId: string,
    printerId: string,
    calibration: PrinterRfidCalibration,
  ): Promise<PrinterEndpointRecord>;
  listPrinterVoids(poolId: string, printerId: string): Promise<PrinterVoidLogEntry[]>;
  listPausedRfidJobs?(poolId?: string): Promise<PausedRfidJobSummary[]>;
  resumePausedRfidJob?(jobId: string): Promise<PrintJobResponse>;
  listTemplates(): Promise<TemplateRecord[]>;
  verifyLedger(): Promise<LedgerVerifyResponse>;
}

/** Watched folder ingestion rule operations. */
export interface WatchedFolderClient {
  listWatchedFolders(): Promise<WatchedFolderRuleRecord[]>;
  previewWatchedFolder(req: SamplePreviewRequest): Promise<SamplePreviewResult>;
  createWatchedFolder(input: CreateWatchedFolderInput): Promise<WatchedFolderRuleRecord>;
  updateWatchedFolder(
    id: string,
    input: CreateWatchedFolderInput,
  ): Promise<WatchedFolderRuleRecord>;
  deleteWatchedFolder(id: string): Promise<void>;
}

/** Remote zetik-assist session operations. */
export interface AssistClient {
  getAssistStatus(): Promise<AssistStatusResponse>;
  startAssistSession(
    level: "level1" | "level2",
    printerId?: string | null,
  ): Promise<AssistStartResponse>;
  extendAssistSession(extendMinutes?: number): Promise<AssistExtendResponse>;
  killAssistSession(reason?: string): Promise<AssistKillResponse>;
}

/** Kiosk station profiles, products, work orders, operators, and scales operations. */
export interface StationClient {
  listStationProfiles(): Promise<StationProfileRecord[]>;
  createStationProfile(input: UpsertStationProfileInput): Promise<StationProfileRecord>;
  updateStationProfile(
    id: string,
    input: UpsertStationProfileInput,
  ): Promise<StationProfileRecord>;
  deleteStationProfile(id: string): Promise<void>;
  listStationProducts(): Promise<StationProductRecord[]>;
  createStationProduct(input: UpsertStationProductInput): Promise<StationProductRecord>;
  updateStationProduct(
    id: string,
    input: UpsertStationProductInput,
  ): Promise<StationProductRecord>;
  deleteStationProduct(id: string): Promise<void>;
  listStationWorkOrders(): Promise<StationWorkOrderView[]>;
  createStationWorkOrder(
    input: UpsertStationWorkOrderInput,
  ): Promise<StationWorkOrderView>;
  updateStationWorkOrder(
    id: string,
    input: UpsertStationWorkOrderInput,
  ): Promise<StationWorkOrderView>;
  deleteStationWorkOrder(id: string): Promise<void>;
  listStationOperators(): Promise<StationOperatorRecord[]>;
  createStationOperator(
    input: CreateStationOperatorInput,
  ): Promise<StationOperatorRecord>;
  updateStationOperator(
    id: string,
    input: UpdateStationOperatorInput,
  ): Promise<StationOperatorRecord>;
  deleteStationOperator(id: string): Promise<void>;
  listScales(): Promise<ScaleWithHealth[]>;
  createScale(input: CreateScaleInput): Promise<EdgeScaleRecord>;
  updateScale(id: string, input: UpdateScaleInput): Promise<EdgeScaleRecord>;
  deleteScale(id: string): Promise<void>;
  tareScale(id: string): Promise<ScaleWeightSnapshot>;
  zeroScale(id: string): Promise<ScaleWeightSnapshot>;
}

/** Fleet cockpit SSE subscription seam. */
export interface EdgeEventsClient {
  subscribeEvents(
    onEvent: (event: EdgeEvent) => void,
    onStateChange?: (connected: boolean) => void,
  ): () => void;
}

/** Air-Gap panel mutation/export operations (`.zlic`, `.ldc`, Fountain, `.zdiag`, `.zfix`). */
export interface AirGapPanelClient {
  uploadZlic(file: Blob): Promise<LicenseView>;
  importDelegation(file: Blob): Promise<DelegationImportResponse>;
  submitFountainFrame(frame: string): Promise<FountainFrameResponse>;
  resetFountain(): Promise<void>;
  exportZdiag(): Promise<ZdiagExport>;
  previewZfix(file: Blob): Promise<ZfixPreview>;
  applyZfix(file: Blob, token: string): Promise<ZfixApplyResult>;
}

/** Full Air-Gap domain client including license status read. */
export interface AirGapClient extends AirGapPanelClient {
  getLicense(): Promise<LicenseView>;
}

/** OT Lines panel operations (PLC profiles, vision cameras, escalation policies, live events). */
export interface OtPanelClient {
  getOtStatus(): Promise<OtBridgeStatus>;
  listOtProfiles(): Promise<OtPlcProfileRecord[]>;
  createOtProfile(input: OtPlcProfileInput): Promise<OtPlcProfileRecord>;
  deleteOtProfile(lineId: string): Promise<void>;
  listOtCameras(lineId?: string): Promise<OtVisionCameraRecord[]>;
  createOtCamera(input: CreateOtVisionCameraInput): Promise<OtVisionCameraRecord>;
  deleteOtCamera(cameraId: string): Promise<void>;
  getOtEscalationPolicy(lineId: string): Promise<OtEscalationPolicyRecord>;
  putOtEscalationPolicy(
    lineId: string,
    policy: VisionEscalationPolicy,
  ): Promise<OtEscalationPolicyRecord>;
  subscribeOtEvents(
    onEvent: (event: OtHandshakeEvent) => void,
    onStateChange?: (connected: boolean) => void,
  ): () => void;
}

/** Full OT Bridge domain client including profile updates and inline coder CRUD. */
export interface OtClient extends OtPanelClient {
  updateOtProfile(lineId: string, input: OtPlcProfileInput): Promise<OtPlcProfileRecord>;
  listOtCoders(): Promise<PrinterEndpointRecord[]>;
  createOtCoder(input: CreateCoderEndpointInput): Promise<PrinterEndpointRecord>;
  deleteOtCoder(endpointId: string): Promise<void>;
}

/** Enterprise ERP Connectors domain client. */
export interface ErpClient {
  getErpStatus(): Promise<ErpBridgeStatus>;
  listErpProfiles(): Promise<ErpConnectorProfileRecord[]>;
  createErpProfile(input: ErpConnectorProfileInput): Promise<ErpConnectorProfileRecord>;
  updateErpProfile(
    profileId: string,
    input: ErpConnectorProfileInput,
  ): Promise<ErpConnectorProfileRecord>;
  deleteErpProfile(profileId: string): Promise<void>;
  testErpConnection(profileId: string): Promise<ErpTestConnectionResult>;
  listErpMappings(profileId?: string): Promise<ErpFieldMappingRecord[]>;
  upsertErpMapping(input: ErpFieldMappingInput): Promise<ErpFieldMappingRecord>;
  deleteErpMapping(mappingId: string): Promise<void>;
  listErpSubscriptions(profileId?: string): Promise<ErpSubscriptionStateRecord[]>;
  subscribeErpEvents(
    onEvent: (event: ErpStatusEvent) => void,
    onStateChange?: (connected: boolean) => void,
  ): () => void;
}

/** Read-only endpoints required to hydrate the cockpit workspace state. */
export interface EdgeCockpitHydrationClient {
  listPools(): Promise<PoolOverview[]>;
  listTemplates(): Promise<TemplateRecord[]>;
  verifyLedger(): Promise<LedgerVerifyResponse>;
  getLicense(): Promise<LicenseView>;
  listPausedRfidJobs?(poolId?: string): Promise<PausedRfidJobSummary[]>;
  listWatchedFolders(): Promise<WatchedFolderRuleRecord[]>;
  listApiKeys(): Promise<ApiKeyRecord[]>;
  getAssistStatus(): Promise<AssistStatusResponse>;
  listStationProfiles(): Promise<StationProfileRecord[]>;
  listStationProducts(): Promise<StationProductRecord[]>;
  listStationWorkOrders(): Promise<StationWorkOrderView[]>;
  listStationOperators(): Promise<StationOperatorRecord[]>;
  listScales(): Promise<ScaleWithHealth[]>;
}

/** Cockpit store client composed from the core domain slices (excluding OT/ERP/Air-Gap mutations). */
export interface EdgeCockpitClient
  extends AuthClient,
    PoolClient,
    WatchedFolderClient,
    AssistClient,
    StationClient,
    EdgeEventsClient,
    Pick<AirGapClient, "getLicense"> {}

/** Full Edge API client composed from all domain slices at the application root. */
export interface EdgeApiClient
  extends EdgeCockpitClient,
    AirGapClient,
    OtClient,
    ErpClient {}

/** Header carrying the single-use `.zfix` confirmation token. */
export const ZFIX_TOKEN_HEADER = "X-Zetik-Zfix-Token";

const SSE_EVENT_NAMES = [
  "pool_state",
  "printer_faulted",
  "failover_triggered",
  "odometer_updated",
  "wear_alert",
  "job_completed",
  "rfid_paused",
  "rfid_resumed",
  "assist_session_started",
  "assist_session_extended",
  "assist_session_ended",
  "scale_weight",
  "station_state",
] as const;

export function createEdgeApiClient(): EdgeApiClient {
  return {
    getAuthStatus: () => requestJson<AuthStatusResponse>("/api/v1/auth/status"),
    bootstrapAdmin: async (username, password) => {
      await requestJson("/api/v1/auth/bootstrap", {
        method: "POST",
        body: JSON.stringify({ username, password }),
      });
    },
    loginAdmin: (username, password) =>
      requestJson<LoginAdminResponse>("/api/v1/auth/login", {
        method: "POST",
        body: JSON.stringify({ username, password }),
      }),
    logoutAdmin: async () => {
      await requestJson("/api/v1/auth/logout", { method: "POST" });
    },
    listApiKeys: () => requestJson<ApiKeyRecord[]>("/api/v1/auth/keys"),
    createApiKey: (name, scope) =>
      requestJson<IssuedApiKey>("/api/v1/auth/keys", {
        method: "POST",
        body: JSON.stringify({ name, scope }),
      }),
    createPairingKey: (name) =>
      requestJson<IssuedPairingKey>("/api/v1/auth/pairing-keys", {
        method: "POST",
        body: JSON.stringify(name ? { name } : {}),
      }),
    rotateApiKey: (id) =>
      requestJson<IssuedApiKey>(`/api/v1/auth/keys/${encodeURIComponent(id)}/rotate`, {
        method: "POST",
        body: JSON.stringify({}),
      }),
    revokeApiKey: async (id) => {
      await requestJson(`/api/v1/auth/keys/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    listPools: () => requestJson<PoolOverview[]>("/api/v1/pools"),
    triggerManualFailover: (poolId, fromPrinterId, reason) =>
      requestJson<FailoverRecord>(
        `/api/v1/pools/${encodeURIComponent(poolId)}/failover`,
        {
          method: "POST",
          body: JSON.stringify({
            from_printer_id: fromPrinterId,
            reason: reason ?? "Manual operator failover",
          }),
        },
      ),
    recoverPrinter: (poolId, printerId) =>
      requestJson<PoolOverview>(
        `/api/v1/pools/${encodeURIComponent(poolId)}/printers/${encodeURIComponent(printerId)}/recover`,
        { method: "POST" },
      ),
    updatePrinterRfidCalibration: (poolId, printerId, calibration) =>
      requestJson<PrinterEndpointRecord>(
        `/api/v1/pools/${encodeURIComponent(poolId)}/printers/${encodeURIComponent(printerId)}/rfid`,
        { method: "PUT", body: JSON.stringify(calibration) },
      ),
    listPrinterVoids: (poolId, printerId) =>
      requestJson<PrinterVoidLogEntry[]>(
        `/api/v1/pools/${encodeURIComponent(poolId)}/printers/${encodeURIComponent(printerId)}/rfid/voids`,
      ),
    listPausedRfidJobs: (poolId) =>
      requestJson<PausedRfidJobSummary[]>(
        poolId
          ? `/api/v1/rfid/paused-jobs?pool_id=${encodeURIComponent(poolId)}`
          : "/api/v1/rfid/paused-jobs",
      ),
    resumePausedRfidJob: (jobId) =>
      requestJson<PrintJobResponse>(
        `/api/v1/jobs/${encodeURIComponent(jobId)}/resume`,
        { method: "POST" },
      ),
    listTemplates: () => requestJson<TemplateRecord[]>("/api/v1/templates"),
    listWatchedFolders: () =>
      requestJson<WatchedFolderRuleRecord[]>("/api/v1/watched-folders"),
    previewWatchedFolder: (req) =>
      requestJson<SamplePreviewResult>("/api/v1/watched-folders/preview", {
        method: "POST",
        body: JSON.stringify(req),
      }),
    createWatchedFolder: (input) =>
      requestJson<WatchedFolderRuleRecord>("/api/v1/watched-folders", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateWatchedFolder: (id, input) =>
      requestJson<WatchedFolderRuleRecord>(
        `/api/v1/watched-folders/${encodeURIComponent(id)}`,
        {
          method: "PUT",
          body: JSON.stringify(input),
        },
      ),
    deleteWatchedFolder: async (id) => {
      await requestJson(`/api/v1/watched-folders/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    getAssistStatus: () => requestJson<AssistStatusResponse>("/api/v1/assist/status"),
    startAssistSession: (level, printerId) =>
      requestJson<AssistStartResponse>("/api/v1/assist/start", {
        method: "POST",
        body: JSON.stringify({
          level,
          printer_id: level === "level2" ? printerId ?? null : null,
        }),
      }),
    extendAssistSession: (extendMinutes = 60) =>
      requestJson<AssistExtendResponse>("/api/v1/assist/extend", {
        method: "POST",
        body: JSON.stringify({ extend_minutes: extendMinutes }),
      }),
    killAssistSession: (reason = "operator_kill_switch") =>
      requestJson<AssistKillResponse>("/api/v1/assist/kill", {
        method: "POST",
        body: JSON.stringify({ reason }),
      }),
    verifyLedger: () => requestJson<LedgerVerifyResponse>("/api/v1/ledger/verify"),
    listStationProfiles: () => requestJson<StationProfileRecord[]>("/api/v1/stations"),
    createStationProfile: (input) =>
      requestJson<StationProfileRecord>("/api/v1/stations", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateStationProfile: (id, input) =>
      requestJson<StationProfileRecord>(`/api/v1/stations/${encodeURIComponent(id)}`, {
        method: "PUT",
        body: JSON.stringify(input),
      }),
    deleteStationProfile: async (id) => {
      await requestJson(`/api/v1/stations/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    listStationProducts: () =>
      requestJson<StationProductRecord[]>("/api/v1/station-products"),
    createStationProduct: (input) =>
      requestJson<StationProductRecord>("/api/v1/station-products", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateStationProduct: (id, input) =>
      requestJson<StationProductRecord>(
        `/api/v1/station-products/${encodeURIComponent(id)}`,
        {
          method: "PUT",
          body: JSON.stringify(input),
        },
      ),
    deleteStationProduct: async (id) => {
      await requestJson(`/api/v1/station-products/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    listStationWorkOrders: () =>
      requestJson<StationWorkOrderView[]>("/api/v1/station-work-orders"),
    createStationWorkOrder: (input) =>
      requestJson<StationWorkOrderView>("/api/v1/station-work-orders", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateStationWorkOrder: (id, input) =>
      requestJson<StationWorkOrderView>(
        `/api/v1/station-work-orders/${encodeURIComponent(id)}`,
        {
          method: "PUT",
          body: JSON.stringify(input),
        },
      ),
    deleteStationWorkOrder: async (id) => {
      await requestJson(`/api/v1/station-work-orders/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    listStationOperators: () =>
      requestJson<StationOperatorRecord[]>("/api/v1/station-operators"),
    createStationOperator: (input) =>
      requestJson<StationOperatorRecord>("/api/v1/station-operators", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateStationOperator: (id, input) =>
      requestJson<StationOperatorRecord>(
        `/api/v1/station-operators/${encodeURIComponent(id)}`,
        {
          method: "PUT",
          body: JSON.stringify(input),
        },
      ),
    deleteStationOperator: async (id) => {
      await requestJson(`/api/v1/station-operators/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    listScales: () => requestJson<ScaleWithHealth[]>("/api/v1/scales"),
    createScale: (input) =>
      requestJson<EdgeScaleRecord>("/api/v1/scales", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateScale: (id, input) =>
      requestJson<EdgeScaleRecord>(`/api/v1/scales/${encodeURIComponent(id)}`, {
        method: "PUT",
        body: JSON.stringify(input),
      }),
    deleteScale: async (id) => {
      await requestJson(`/api/v1/scales/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
    },
    tareScale: (id) =>
      requestJson<ScaleWeightSnapshot>(
        `/api/v1/scales/${encodeURIComponent(id)}/tare`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    zeroScale: (id) =>
      requestJson<ScaleWeightSnapshot>(
        `/api/v1/scales/${encodeURIComponent(id)}/zero`,
        {
          method: "POST",
          body: JSON.stringify({}),
        },
      ),
    subscribeEvents: (onEvent, onStateChange) => {
      if (typeof EventSource === "undefined") {
        onStateChange?.(false);
        return () => {};
      }
      const source = new EventSource("/api/v1/events", { withCredentials: true });
      source.onopen = () => {
        onStateChange?.(true);
      };
      source.onerror = () => {
        onStateChange?.(false);
      };

      const handler = (raw: Event) => {
        const msg = raw as MessageEvent<string>;
        if (!msg.data) return;
        try {
          const parsed = JSON.parse(msg.data) as EdgeEvent;
          onEvent(parsed);
        } catch {
          // Ignore malformed keep-alive frames.
        }
      };

      for (const name of SSE_EVENT_NAMES) {
        source.addEventListener(name, handler);
      }

      return () => {
        for (const name of SSE_EVENT_NAMES) {
          source.removeEventListener(name, handler);
        }
        source.close();
        onStateChange?.(false);
      };
    },
    getLicense: () => requestJson<LicenseView>("/api/v1/license"),
    uploadZlic: (file) => postBinary<LicenseView>("/api/v1/license/zlic", file),
    importDelegation: (file) =>
      postBinary<DelegationImportResponse>("/api/v1/license/delegations", file),
    submitFountainFrame: (frame) =>
      requestJson<FountainFrameResponse>("/api/v1/license/fountain/frames", {
        method: "POST",
        headers: { "Content-Type": "text/plain" },
        body: frame,
      }),
    resetFountain: async () => {
      await requestJson("/api/v1/license/fountain", { method: "DELETE" });
    },
    exportZdiag: async () => {
      const response = await send("/api/v1/assist/zdiag/export", {
        method: "POST",
        body: JSON.stringify({ recipient: "support" }),
      });
      if (!response.ok) {
        throw apiErrorFrom(response.status, parseJsonBody(await response.text()));
      }
      return {
        blob: await response.blob(),
        filename: attachmentFilename(
          response.headers.get("Content-Disposition"),
          "flight-recorder.zdiag",
        ),
      };
    },
    previewZfix: (file) => postBinary<ZfixPreview>("/api/v1/airgap/zfix/preview", file),
    applyZfix: (file, token) =>
      postBinary<ZfixApplyResult>("/api/v1/airgap/zfix/apply", file, {
        [ZFIX_TOKEN_HEADER]: token,
      }),
    getOtStatus: () => requestJson<OtBridgeStatus>("/api/v1/ot/status"),
    listOtProfiles: () => requestJson<OtPlcProfileRecord[]>("/api/v1/ot/profiles"),
    createOtProfile: (input) =>
      requestJson<OtPlcProfileRecord>("/api/v1/ot/profiles", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateOtProfile: (lineId, input) =>
      requestJson<OtPlcProfileRecord>(`/api/v1/ot/profiles/${encodeURIComponent(lineId)}`, {
        method: "PUT",
        body: JSON.stringify(input),
      }),
    deleteOtProfile: async (lineId) => {
      await requestJson(`/api/v1/ot/profiles/${encodeURIComponent(lineId)}`, {
        method: "DELETE",
      });
    },
    listOtCameras: (lineId) =>
      requestJson<OtVisionCameraRecord[]>(
        lineId
          ? `/api/v1/ot/cameras?line_id=${encodeURIComponent(lineId)}`
          : "/api/v1/ot/cameras",
      ),
    createOtCamera: (input) =>
      requestJson<OtVisionCameraRecord>("/api/v1/ot/cameras", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    deleteOtCamera: async (cameraId) => {
      await requestJson(`/api/v1/ot/cameras/${encodeURIComponent(cameraId)}`, {
        method: "DELETE",
      });
    },
    getOtEscalationPolicy: (lineId) =>
      requestJson<OtEscalationPolicyRecord>(
        `/api/v1/ot/escalation-policies/${encodeURIComponent(lineId)}`,
      ),
    putOtEscalationPolicy: (lineId, policy) =>
      requestJson<OtEscalationPolicyRecord>(
        `/api/v1/ot/escalation-policies/${encodeURIComponent(lineId)}`,
        { method: "PUT", body: JSON.stringify(policy) },
      ),
    listOtCoders: () => requestJson<PrinterEndpointRecord[]>("/api/v1/ot/coders"),
    createOtCoder: (input) =>
      requestJson<PrinterEndpointRecord>("/api/v1/ot/coders", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    deleteOtCoder: async (endpointId) => {
      await requestJson(`/api/v1/ot/coders/${encodeURIComponent(endpointId)}`, {
        method: "DELETE",
      });
    },
    subscribeOtEvents: (onEvent, onStateChange) => {
      if (typeof EventSource === "undefined") {
        onStateChange?.(false);
        return () => {};
      }
      const source = new EventSource("/api/v1/ot/events", { withCredentials: true });
      source.onopen = () => onStateChange?.(true);
      source.onerror = () => onStateChange?.(false);
      const handler = (raw: Event) => {
        const msg = raw as MessageEvent<string>;
        if (!msg.data) return;
        try {
          onEvent(JSON.parse(msg.data) as OtHandshakeEvent);
        } catch {
          // Ignore malformed keep-alive frames.
        }
      };
      source.addEventListener("ot_handshake", handler);
      return () => {
        source.removeEventListener("ot_handshake", handler);
        source.close();
        onStateChange?.(false);
      };
    },
    getErpStatus: () => requestJson<ErpBridgeStatus>("/api/v1/erp/status"),
    listErpProfiles: () => requestJson<ErpConnectorProfileRecord[]>("/api/v1/erp/profiles"),
    createErpProfile: (input) =>
      requestJson<ErpConnectorProfileRecord>("/api/v1/erp/profiles", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    updateErpProfile: (profileId, input) =>
      requestJson<ErpConnectorProfileRecord>(`/api/v1/erp/profiles/${encodeURIComponent(profileId)}`, {
        method: "PUT",
        body: JSON.stringify(input),
      }),
    deleteErpProfile: async (profileId) => {
      await requestJson(`/api/v1/erp/profiles/${encodeURIComponent(profileId)}`, {
        method: "DELETE",
      });
    },
    testErpConnection: (profileId) =>
      requestJson<ErpTestConnectionResult>(
        `/api/v1/erp/profiles/${encodeURIComponent(profileId)}/test-connection`,
        { method: "POST" },
      ),
    listErpMappings: (profileId) =>
      requestJson<ErpFieldMappingRecord[]>(
        profileId
          ? `/api/v1/erp/mappings?profile_id=${encodeURIComponent(profileId)}`
          : "/api/v1/erp/mappings",
      ),
    upsertErpMapping: (input) =>
      requestJson<ErpFieldMappingRecord>("/api/v1/erp/mappings", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    deleteErpMapping: async (mappingId) => {
      await requestJson(`/api/v1/erp/mappings/${encodeURIComponent(mappingId)}`, {
        method: "DELETE",
      });
    },
    listErpSubscriptions: (profileId) =>
      requestJson<ErpSubscriptionStateRecord[]>(
        profileId
          ? `/api/v1/erp/subscriptions?profile_id=${encodeURIComponent(profileId)}`
          : "/api/v1/erp/subscriptions",
      ),
    subscribeErpEvents: (onEvent, onStateChange) => {
      if (typeof EventSource === "undefined") {
        onStateChange?.(false);
        return () => {};
      }
      const source = new EventSource("/api/v1/erp/events", { withCredentials: true });
      source.onopen = () => onStateChange?.(true);
      source.onerror = () => onStateChange?.(false);
      const handler = (raw: Event) => {
        const msg = raw as MessageEvent<string>;
        if (!msg.data) return;
        try {
          onEvent(JSON.parse(msg.data) as ErpStatusEvent);
        } catch {
          // Ignore malformed keep-alive frames.
        }
      };
      source.addEventListener("erp_status", handler);
      return () => {
        source.removeEventListener("erp_status", handler);
        source.close();
        onStateChange?.(false);
      };
    },
  };
}
