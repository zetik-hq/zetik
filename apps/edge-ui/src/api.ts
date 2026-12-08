import type {
  ApiKeyRecord,
  ApiKeyScope,
  AssistExtendResponse,
  AssistKillResponse,
  AssistStartResponse,
  AssistStatusResponse,
  AuthStatusResponse,
  EdgeEvent,
  FailoverRecord,
  FieldMappingConfig,
  IssuedApiKey,
  IssuedPairingKey,
  LedgerVerifyResponse,
  LoginAdminResponse,
  PoolOverview,
  SamplePreviewRequest,
  SamplePreviewResult,
  TemplateRecord,
  WatchedFileFormat,
  WatchedFolderRuleRecord,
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

async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body !== undefined && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }

  const response = await fetch(path, {
    ...init,
    headers,
    credentials: "include",
  });

  if (response.status === 204) {
    return undefined as T;
  }

  const text = await response.text();
  const parsed = text ? (JSON.parse(text) as unknown) : null;

  if (!response.ok) {
    const errObj =
      parsed && typeof parsed === "object"
        ? (parsed as { error?: string; message?: string })
        : {};
    throw new EdgeApiError(
      response.status,
      errObj.error ?? "http_error",
      errObj.message ?? `Request failed with status ${response.status}`,
    );
  }

  return parsed as T;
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

export interface EdgeApiClient {
  getAuthStatus(): Promise<AuthStatusResponse>;
  bootstrapAdmin(username: string, password: string): Promise<void>;
  loginAdmin(username: string, password: string): Promise<LoginAdminResponse>;
  logoutAdmin(): Promise<void>;
  listApiKeys(): Promise<ApiKeyRecord[]>;
  createApiKey(name: string, scope: ApiKeyScope): Promise<IssuedApiKey>;
  createPairingKey(name?: string): Promise<IssuedPairingKey>;
  rotateApiKey(id: string): Promise<IssuedApiKey>;
  revokeApiKey(id: string): Promise<void>;
  listPools(): Promise<PoolOverview[]>;
  triggerManualFailover(
    poolId: string,
    fromPrinterId: string,
    reason?: string,
  ): Promise<FailoverRecord>;
  recoverPrinter(poolId: string, printerId: string): Promise<PoolOverview>;
  listTemplates(): Promise<TemplateRecord[]>;
  listWatchedFolders(): Promise<WatchedFolderRuleRecord[]>;
  previewWatchedFolder(req: SamplePreviewRequest): Promise<SamplePreviewResult>;
  createWatchedFolder(input: CreateWatchedFolderInput): Promise<WatchedFolderRuleRecord>;
  updateWatchedFolder(
    id: string,
    input: CreateWatchedFolderInput,
  ): Promise<WatchedFolderRuleRecord>;
  deleteWatchedFolder(id: string): Promise<void>;
  getAssistStatus(): Promise<AssistStatusResponse>;
  startAssistSession(
    level: "level1" | "level2",
    printerId?: string | null,
  ): Promise<AssistStartResponse>;
  extendAssistSession(extendMinutes?: number): Promise<AssistExtendResponse>;
  killAssistSession(reason?: string): Promise<AssistKillResponse>;
  verifyLedger(): Promise<LedgerVerifyResponse>;
  subscribeEvents(
    onEvent: (event: EdgeEvent) => void,
    onStateChange?: (connected: boolean) => void,
  ): () => void;
}

const SSE_EVENT_NAMES = [
  "pool_state",
  "printer_faulted",
  "failover_triggered",
  "odometer_updated",
  "wear_alert",
  "job_completed",
  "assist_session_started",
  "assist_session_extended",
  "assist_session_ended",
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
  };
}
