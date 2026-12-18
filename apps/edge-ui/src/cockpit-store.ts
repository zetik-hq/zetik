import type {
  CreateWatchedFolderInput,
  EdgeCockpitClient,
  EdgeCockpitHydrationClient,
  EdgeEventsClient,
} from "./api.js";
import type {
  ApiKeyRecord,
  ApiKeyScope,
  AssistStatusResponse,
  AuthStatusResponse,
  CreateScaleInput,
  CreateStationOperatorInput,
  EdgeEvent,
  EdgeScaleRecord,
  FailoverFeedItem,
  IssuedApiKey,
  LedgerVerifyResponse,
  LicenseView,
  PausedRfidJobSummary,
  PoolOverview,
  PrinterRfidCalibration,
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
  WatchedFolderRuleRecord,
} from "./types.js";
import { computeWearSummary } from "./wear.js";

export const INACTIVE_ASSIST: AssistStatusResponse = {
  active: false,
  session_id: null,
  code: null,
  level: null,
  allowed_printer_id: null,
  expires_at: null,
};

export const MAX_FAILOVER_FEED_ITEMS = 20;

export interface EdgeCockpitState {
  authStatus: AuthStatusResponse | null;
  authBusy: boolean;
  authError: string | null;
  pools: PoolOverview[];
  templates: TemplateRecord[];
  watchedFolders: WatchedFolderRuleRecord[];
  apiKeys: ApiKeyRecord[];
  stationProfiles: StationProfileRecord[];
  stationProducts: StationProductRecord[];
  stationWorkOrders: StationWorkOrderView[];
  stationOperators: StationOperatorRecord[];
  scales: ScaleWithHealth[];
  liveScaleReadings: Record<string, ScaleWeightSnapshot>;
  assistStatus: AssistStatusResponse;
  assistBusy: boolean;
  assistError: string | null;
  ledger: LedgerVerifyResponse | null;
  license: LicenseView | null;
  pausedRfidJobs: PausedRfidJobSummary[];
  failoverFeed: FailoverFeedItem[];
  sseConnected: boolean;
}

export interface EdgeCockpitStoreOptions {
  now?: () => Date;
  initialState?: Partial<EdgeCockpitState>;
}

export function createInitialCockpitState(
  overrides: Partial<EdgeCockpitState> = {},
): EdgeCockpitState {
  return {
    authStatus: null,
    authBusy: false,
    authError: null,
    pools: [],
    templates: [],
    watchedFolders: [],
    apiKeys: [],
    stationProfiles: [],
    stationProducts: [],
    stationWorkOrders: [],
    stationOperators: [],
    scales: [],
    liveScaleReadings: {},
    assistStatus: INACTIVE_ASSIST,
    assistBusy: false,
    assistError: null,
    ledger: null,
    license: null,
    pausedRfidJobs: [],
    failoverFeed: [],
    sseConnected: false,
    ...overrides,
  };
}

function prependFailoverFeedItem(
  prev: FailoverFeedItem[],
  poolId: string,
  record: FailoverFeedItem["record"],
  now: Date,
): FailoverFeedItem[] {
  return [
    {
      id: `${poolId}-${record.from_printer_id}-${now.getTime()}`,
      pool_id: poolId,
      timestamp: now.toISOString().slice(11, 19),
      record,
    },
    ...prev.slice(0, MAX_FAILOVER_FEED_ITEMS - 1),
  ];
}

function updatePoolPrinter(
  state: EdgeCockpitState,
  poolId: string,
  printerId: string,
  updater: (
    printer: PoolOverview["live_printers"][number],
  ) => PoolOverview["live_printers"][number],
): EdgeCockpitState {
  let stateChanged = false;
  const pools = state.pools.map((overview) => {
    if (overview.pool.id !== poolId) return overview;
    let poolChanged = false;
    const nextPrinters = overview.live_printers.map((printer) => {
      if (printer.id !== printerId) return printer;
      poolChanged = true;
      return updater(printer);
    });
    if (!poolChanged) return overview;
    stateChanged = true;
    return { ...overview, live_printers: nextPrinters };
  });
  return stateChanged ? { ...state, pools } : state;
}

/** Pure, exhaustive reducer for all `EdgeEvent` SSE variants. */
export function reduceEdgeEvent(
  state: EdgeCockpitState,
  event: EdgeEvent,
  now: Date = new Date(),
): EdgeCockpitState {
  switch (event.type) {
    case "pool_state": {
      const updates = new Map(event.pools.map((p) => [p.pool_id, p.printers]));
      let changed = false;
      const pools = state.pools.map((overview) => {
        const nextPrinters = updates.get(overview.pool.id);
        if (!nextPrinters) return overview;
        changed = true;
        return {
          ...overview,
          live_printers: nextPrinters,
        };
      });
      return changed ? { ...state, pools } : state;
    }

    case "printer_faulted":
      return updatePoolPrinter(state, event.pool_id, event.printer_id, (p) => ({
        ...p,
        health: { state: "faulted" as const, reason: event.reason },
      }));

    case "failover_triggered":
      return {
        ...state,
        failoverFeed: prependFailoverFeedItem(
          state.failoverFeed,
          event.pool_id,
          event.record,
          now,
        ),
      };

    case "odometer_updated":
      return updatePoolPrinter(state, event.pool_id, event.printer_id, (p) => {
        const summary = computeWearSummary(
          event.head_odometer_mm,
          event.head_limit_mm,
        );
        return {
          ...p,
          head_odometer_mm: event.head_odometer_mm,
          total_um: event.total_um,
          head_limit_mm: event.head_limit_mm,
          wear_level: summary.level,
        };
      });

    case "wear_alert":
      return updatePoolPrinter(
        state,
        event.pool_id,
        event.alert.printer_id,
        (p) => ({
          ...p,
          head_odometer_mm: event.alert.head_odometer_mm,
          head_limit_mm: event.alert.head_limit_mm,
          wear_level: event.alert.level,
        }),
      );

    case "rfid_paused":
      // Authoritative paused-job list is refreshed asynchronously in `applyEvent`.
      return state;

    case "rfid_resumed":
    case "job_completed": {
      const nextPaused = state.pausedRfidJobs.filter(
        (job) => job.job_id !== event.job_id,
      );
      return nextPaused.length === state.pausedRfidJobs.length
        ? state
        : { ...state, pausedRfidJobs: nextPaused };
    }

    case "assist_session_started":
      return {
        ...state,
        assistStatus: {
          active: true,
          session_id: event.session_id,
          code: event.code,
          level: event.level,
          allowed_printer_id: event.allowed_printer_id,
          expires_at: event.expires_at,
        },
      };

    case "assist_session_extended":
      return {
        ...state,
        assistStatus: {
          ...state.assistStatus,
          expires_at: event.expires_at,
        },
      };

    case "assist_session_ended":
      return {
        ...state,
        assistStatus: INACTIVE_ASSIST,
      };

    case "scale_weight": {
      const snapshot: ScaleWeightSnapshot = {
        scale_id: event.scale_id,
        weight_mg: event.weight_mg,
        gross_mg: event.gross_mg,
        tare_mg: event.tare_mg,
        net_mg: event.net_mg,
        unit: event.unit,
        unit_raw: event.unit_raw,
        stable: event.stable,
        status: event.status,
        timestamp_utc: event.timestamp_utc,
      };
      return {
        ...state,
        liveScaleReadings: {
          ...state.liveScaleReadings,
          [snapshot.scale_id]: snapshot,
        },
        scales: state.scales.map((item) =>
          item.scale.id === snapshot.scale_id
            ? {
                ...item,
                health: {
                  ...item.health,
                  connected: snapshot.status !== "DISCONNECTED",
                  status: snapshot.status,
                  last_reading: snapshot,
                },
              }
            : item,
        ),
      };
    }

    case "station_state":
    case "shadow_capture_stopped":
      return state;

    default: {
      const _exhaustive: never = event;
      return _exhaustive;
    }
  }
}

export class EdgeCockpitStore {
  private state: EdgeCockpitState;
  private readonly listeners = new Set<() => void>();
  private readonly client: Partial<EdgeCockpitClient>;
  private readonly now: () => Date;

  constructor(
    client: Partial<EdgeCockpitClient> = {},
    options: EdgeCockpitStoreOptions = {},
  ) {
    this.client = client;
    this.now = options.now ?? (() => new Date());
    this.state = createInitialCockpitState(options.initialState);
  }

  readonly getSnapshot = (): EdgeCockpitState => this.state;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private setState(next: EdgeCockpitState): void {
    if (next === this.state) return;
    this.state = next;
    for (const listener of this.listeners) {
      listener();
    }
  }

  private updateState(
    updater: (prev: EdgeCockpitState) => EdgeCockpitState,
  ): void {
    this.setState(updater(this.state));
  }

  async hydrate(clientOverride?: Partial<EdgeCockpitHydrationClient>): Promise<void> {
    const api: Partial<EdgeCockpitHydrationClient> = clientOverride ?? this.client;

    const [
      poolsRes,
      templatesRes,
      ledgerRes,
      licenseRes,
      pausedRes,
      wfRes,
      keysRes,
      assistRes,
      profilesRes,
      productsRes,
      workOrdersRes,
      operatorsRes,
      scalesRes,
    ] = await Promise.allSettled([
      api.listPools ? api.listPools() : Promise.reject(new Error("unset")),
      api.listTemplates ? api.listTemplates() : Promise.reject(new Error("unset")),
      api.verifyLedger ? api.verifyLedger() : Promise.reject(new Error("unset")),
      api.getLicense ? api.getLicense() : Promise.reject(new Error("unset")),
      api.listPausedRfidJobs ? api.listPausedRfidJobs() : Promise.resolve([]),
      api.listWatchedFolders ? api.listWatchedFolders() : Promise.reject(new Error("unset")),
      api.listApiKeys ? api.listApiKeys() : Promise.reject(new Error("unset")),
      api.getAssistStatus ? api.getAssistStatus() : Promise.reject(new Error("unset")),
      api.listStationProfiles ? api.listStationProfiles() : Promise.reject(new Error("unset")),
      api.listStationProducts ? api.listStationProducts() : Promise.reject(new Error("unset")),
      api.listStationWorkOrders ? api.listStationWorkOrders() : Promise.reject(new Error("unset")),
      api.listStationOperators ? api.listStationOperators() : Promise.reject(new Error("unset")),
      api.listScales ? api.listScales() : Promise.reject(new Error("unset")),
    ]);

    this.updateState((prev) => {
      let liveScaleReadings = prev.liveScaleReadings;
      if (scalesRes.status === "fulfilled") {
        let changed = false;
        const nextReadings = { ...prev.liveScaleReadings };
        for (const item of scalesRes.value) {
          if (item.health.last_reading) {
            nextReadings[item.scale.id] = item.health.last_reading;
            changed = true;
          }
        }
        if (changed) {
          liveScaleReadings = nextReadings;
        }
      }

      return {
        ...prev,
        pools: poolsRes.status === "fulfilled" ? poolsRes.value : prev.pools,
        templates: templatesRes.status === "fulfilled" ? templatesRes.value : prev.templates,
        ledger: ledgerRes.status === "fulfilled" ? ledgerRes.value : prev.ledger,
        license: licenseRes.status === "fulfilled" ? licenseRes.value : prev.license,
        pausedRfidJobs:
          pausedRes.status === "fulfilled" ? pausedRes.value : prev.pausedRfidJobs,
        watchedFolders:
          wfRes.status === "fulfilled" ? wfRes.value : prev.watchedFolders,
        apiKeys: keysRes.status === "fulfilled" ? keysRes.value : prev.apiKeys,
        assistStatus:
          assistRes.status === "fulfilled" ? assistRes.value : prev.assistStatus,
        stationProfiles:
          profilesRes.status === "fulfilled" ? profilesRes.value : prev.stationProfiles,
        stationProducts:
          productsRes.status === "fulfilled" ? productsRes.value : prev.stationProducts,
        stationWorkOrders:
          workOrdersRes.status === "fulfilled"
            ? workOrdersRes.value
            : prev.stationWorkOrders,
        stationOperators:
          operatorsRes.status === "fulfilled" ? operatorsRes.value : prev.stationOperators,
        scales: scalesRes.status === "fulfilled" ? scalesRes.value : prev.scales,
        liveScaleReadings,
      };
    });
  }

  applyEvent = (event: EdgeEvent): void => {
    this.setState(reduceEdgeEvent(this.state, event, this.now()));

    if (
      (event.type === "rfid_paused" ||
        event.type === "rfid_resumed" ||
        event.type === "job_completed") &&
      this.client.listPausedRfidJobs
    ) {
      void this.client
        .listPausedRfidJobs()
        .then((list) => {
          this.updateState((prev) => ({ ...prev, pausedRfidJobs: list }));
        })
        .catch((err: unknown) => {
          console.warn(
            "[EdgeCockpitStore] failed to refresh paused RFID jobs after event",
            event.type,
            err,
          );
        });
    }
  };

  setSseConnected = (connected: boolean): void => {
    this.updateState((prev) =>
      prev.sseConnected === connected ? prev : { ...prev, sseConnected: connected },
    );
  };

  connectEvents = (eventsClient?: EdgeEventsClient): (() => void) => {
    const subscribeEvents = eventsClient?.subscribeEvents ?? this.client.subscribeEvents;
    if (!subscribeEvents) {
      this.setSseConnected(false);
      return () => {};
    }

    let hadDisconnected = false;
    return subscribeEvents(
      (event) => {
        this.applyEvent(event);
      },
      (connected) => {
        this.setSseConnected(connected);
        if (!connected) {
          hadDisconnected = true;
        } else if (hadDisconnected) {
          hadDisconnected = false;
          void this.hydrate();
        }
      },
    );
  };

  private requireMethod<K extends keyof EdgeCockpitClient>(
    name: K,
  ): NonNullable<EdgeCockpitClient[K]> {
    const fn = this.client[name];
    if (!fn) {
      throw new Error(`EdgeCockpitStore: missing client method "${String(name)}"`);
    }
    return fn as NonNullable<EdgeCockpitClient[K]>;
  }

  setLicense = (license: LicenseView): void => {
    this.updateState((prev) => ({ ...prev, license }));
  };

  clearAssistError = (): void => {
    this.updateState((prev) =>
      prev.assistError === null ? prev : { ...prev, assistError: null },
    );
  };

  loadAuthStatus = async (): Promise<void> => {
    try {
      const status = await this.requireMethod("getAuthStatus")();
      this.updateState((prev) => ({ ...prev, authStatus: status }));
    } catch (err) {
      this.updateState((prev) => ({
        ...prev,
        authError:
          err instanceof Error ? err.message : "Failed to reach zetik-edge daemon",
        authStatus: {
          bootstrapped: true,
          authenticated: false,
          actor_id: null,
          scope: null,
        },
      }));
    }
  };

  bootstrapAdmin = async (username: string, password: string): Promise<void> => {
    this.updateState((prev) => ({ ...prev, authBusy: true, authError: null }));
    try {
      await this.requireMethod("bootstrapAdmin")(username, password);
      await this.requireMethod("loginAdmin")(username, password);
      await this.loadAuthStatus();
    } catch (err) {
      this.updateState((prev) => ({
        ...prev,
        authError: err instanceof Error ? err.message : "Bootstrap failed",
      }));
    } finally {
      this.updateState((prev) => ({ ...prev, authBusy: false }));
    }
  };

  loginAdmin = async (username: string, password: string): Promise<void> => {
    this.updateState((prev) => ({ ...prev, authBusy: true, authError: null }));
    try {
      await this.requireMethod("loginAdmin")(username, password);
      await this.loadAuthStatus();
    } catch (err) {
      this.updateState((prev) => ({
        ...prev,
        authError: err instanceof Error ? err.message : "Authentication failed",
      }));
    } finally {
      this.updateState((prev) => ({ ...prev, authBusy: false }));
    }
  };

  logoutAdmin = async (): Promise<void> => {
    try {
      await this.requireMethod("logoutAdmin")();
    } finally {
      this.updateState((prev) => ({
        ...prev,
        authStatus: prev.authStatus
          ? { ...prev.authStatus, authenticated: false, actor_id: null, scope: null }
          : null,
        assistStatus: INACTIVE_ASSIST,
      }));
    }
  };

  startAssistSession = async (
    level: "level1" | "level2",
    printerId?: string | null,
  ): Promise<boolean> => {
    this.updateState((prev) => ({ ...prev, assistBusy: true, assistError: null }));
    try {
      const started = await this.requireMethod("startAssistSession")(level, printerId);
      this.updateState((prev) => ({
        ...prev,
        assistStatus: {
          active: true,
          session_id: started.session_id,
          code: started.code,
          level: started.level,
          allowed_printer_id: started.allowed_printer_id,
          expires_at: started.expires_at,
        },
      }));
      return true;
    } catch (err) {
      this.updateState((prev) => ({
        ...prev,
        assistError: err instanceof Error ? err.message : "Failed to start session",
      }));
      return false;
    } finally {
      this.updateState((prev) => ({ ...prev, assistBusy: false }));
    }
  };

  extendAssistSession = async (): Promise<void> => {
    this.updateState((prev) => ({ ...prev, assistBusy: true }));
    try {
      const extended = await this.requireMethod("extendAssistSession")(60);
      this.updateState((prev) => ({
        ...prev,
        assistStatus: {
          ...prev.assistStatus,
          expires_at: extended.expires_at,
        },
      }));
    } finally {
      this.updateState((prev) => ({ ...prev, assistBusy: false }));
    }
  };

  killAssistSession = async (): Promise<void> => {
    this.updateState((prev) => ({ ...prev, assistBusy: true }));
    try {
      await this.requireMethod("killAssistSession")("operator_kill_switch");
      this.updateState((prev) => ({ ...prev, assistStatus: INACTIVE_ASSIST }));
    } finally {
      this.updateState((prev) => ({ ...prev, assistBusy: false }));
    }
  };

  triggerFailover = async (
    poolId: string,
    fromPrinterId: string,
    reason?: string,
  ): Promise<void> => {
    const record = await this.requireMethod("triggerManualFailover")(
      poolId,
      fromPrinterId,
      reason,
    );
    const now = this.now();
    this.updateState((prev) => ({
      ...prev,
      failoverFeed: prependFailoverFeedItem(prev.failoverFeed, poolId, record, now),
    }));
    const refreshed = await this.requireMethod("listPools")();
    this.updateState((prev) => ({ ...prev, pools: refreshed }));
  };

  recoverPrinter = async (poolId: string, printerId: string): Promise<void> => {
    const updated = await this.requireMethod("recoverPrinter")(poolId, printerId);
    this.updateState((prev) => ({
      ...prev,
      pools: prev.pools.map((p) => (p.pool.id === poolId ? updated : p)),
    }));
  };

  resumeRfidJob = async (jobId: string): Promise<void> => {
    if (!this.client.resumePausedRfidJob) return;
    await this.client.resumePausedRfidJob(jobId);
    this.updateState((prev) => ({
      ...prev,
      pausedRfidJobs: prev.pausedRfidJobs.filter((job) => job.job_id !== jobId),
    }));
    const [poolsRes, ledgerRes, pausedRes] = await Promise.allSettled([
      this.client.listPools ? this.client.listPools() : Promise.reject(new Error("unset")),
      this.client.verifyLedger
        ? this.client.verifyLedger()
        : Promise.reject(new Error("unset")),
      this.client.listPausedRfidJobs
        ? this.client.listPausedRfidJobs()
        : Promise.resolve([]),
    ]);
    this.updateState((prev) => ({
      ...prev,
      pools: poolsRes.status === "fulfilled" ? poolsRes.value : prev.pools,
      ledger: ledgerRes.status === "fulfilled" ? ledgerRes.value : prev.ledger,
      pausedRfidJobs:
        pausedRes.status === "fulfilled" ? pausedRes.value : prev.pausedRfidJobs,
    }));
  };

  saveRfidCalibration = async (
    poolId: string,
    printerId: string,
    calibration: PrinterRfidCalibration,
  ): Promise<void> => {
    const updated = await this.requireMethod("updatePrinterRfidCalibration")(
      poolId,
      printerId,
      calibration,
    );
    this.updateState((prev) => ({
      ...prev,
      pools: prev.pools.map((p) =>
        p.pool.id === poolId
          ? {
              ...p,
              endpoints: p.endpoints.map((ep) => (ep.id === printerId ? updated : ep)),
            }
          : p,
      ),
    }));
  };

  createWatchedFolder = async (
    input: CreateWatchedFolderInput,
  ): Promise<WatchedFolderRuleRecord> => {
    const created = await this.requireMethod("createWatchedFolder")(input);
    this.updateState((prev) => ({
      ...prev,
      watchedFolders: [...prev.watchedFolders, created],
    }));
    return created;
  };

  toggleWatchedFolder = async (rule: WatchedFolderRuleRecord): Promise<void> => {
    const updated = await this.requireMethod("updateWatchedFolder")(rule.id, {
      name: rule.name,
      directory_path: rule.directory_path,
      file_format: rule.file_format,
      template_id: rule.template_id,
      pool_id: rule.pool_id,
      field_mapping: rule.field_mapping,
      enabled: !rule.enabled,
    });
    this.updateState((prev) => ({
      ...prev,
      watchedFolders: prev.watchedFolders.map((r) => (r.id === updated.id ? updated : r)),
    }));
  };

  deleteWatchedFolder = async (id: string): Promise<void> => {
    await this.requireMethod("deleteWatchedFolder")(id);
    this.updateState((prev) => ({
      ...prev,
      watchedFolders: prev.watchedFolders.filter((r) => r.id !== id),
    }));
  };

  createApiKey = async (name: string, scope: ApiKeyScope): Promise<IssuedApiKey> => {
    const issued = await this.requireMethod("createApiKey")(name, scope);
    this.updateState((prev) => ({
      ...prev,
      apiKeys: [issued.record, ...prev.apiKeys],
    }));
    return issued;
  };

  rotateApiKey = async (id: string): Promise<IssuedApiKey> => {
    const issued = await this.requireMethod("rotateApiKey")(id);
    const refreshed = await this.requireMethod("listApiKeys")();
    this.updateState((prev) => ({ ...prev, apiKeys: refreshed }));
    return issued;
  };

  revokeApiKey = async (id: string): Promise<void> => {
    await this.requireMethod("revokeApiKey")(id);
    const refreshed = await this.requireMethod("listApiKeys")();
    this.updateState((prev) => ({ ...prev, apiKeys: refreshed }));
  };

  createStationProfile = async (
    input: UpsertStationProfileInput,
  ): Promise<StationProfileRecord> => {
    const created = await this.requireMethod("createStationProfile")(input);
    this.updateState((prev) => ({
      ...prev,
      stationProfiles: [created, ...prev.stationProfiles],
    }));
    return created;
  };

  updateStationProfile = async (
    id: string,
    input: UpsertStationProfileInput,
  ): Promise<StationProfileRecord> => {
    const updated = await this.requireMethod("updateStationProfile")(id, input);
    this.updateState((prev) => ({
      ...prev,
      stationProfiles: prev.stationProfiles.map((p) => (p.id === id ? updated : p)),
    }));
    return updated;
  };

  deleteStationProfile = async (id: string): Promise<void> => {
    await this.requireMethod("deleteStationProfile")(id);
    this.updateState((prev) => ({
      ...prev,
      stationProfiles: prev.stationProfiles.filter((p) => p.id !== id),
    }));
  };

  createStationProduct = async (
    input: UpsertStationProductInput,
  ): Promise<StationProductRecord> => {
    const created = await this.requireMethod("createStationProduct")(input);
    this.updateState((prev) => ({
      ...prev,
      stationProducts: [created, ...prev.stationProducts],
    }));
    return created;
  };

  updateStationProduct = async (
    id: string,
    input: UpsertStationProductInput,
  ): Promise<StationProductRecord> => {
    const updated = await this.requireMethod("updateStationProduct")(id, input);
    this.updateState((prev) => ({
      ...prev,
      stationProducts: prev.stationProducts.map((p) => (p.id === id ? updated : p)),
    }));
    return updated;
  };

  deleteStationProduct = async (id: string): Promise<void> => {
    await this.requireMethod("deleteStationProduct")(id);
    this.updateState((prev) => ({
      ...prev,
      stationProducts: prev.stationProducts.filter((p) => p.id !== id),
    }));
  };

  createStationWorkOrder = async (
    input: UpsertStationWorkOrderInput,
  ): Promise<StationWorkOrderView> => {
    const created = await this.requireMethod("createStationWorkOrder")(input);
    this.updateState((prev) => ({
      ...prev,
      stationWorkOrders: [created, ...prev.stationWorkOrders],
    }));
    return created;
  };

  updateStationWorkOrder = async (
    id: string,
    input: UpsertStationWorkOrderInput,
  ): Promise<StationWorkOrderView> => {
    const updated = await this.requireMethod("updateStationWorkOrder")(id, input);
    this.updateState((prev) => ({
      ...prev,
      stationWorkOrders: prev.stationWorkOrders.map((w) => (w.id === id ? updated : w)),
    }));
    return updated;
  };

  deleteStationWorkOrder = async (id: string): Promise<void> => {
    await this.requireMethod("deleteStationWorkOrder")(id);
    this.updateState((prev) => ({
      ...prev,
      stationWorkOrders: prev.stationWorkOrders.filter((w) => w.id !== id),
    }));
  };

  createStationOperator = async (
    input: CreateStationOperatorInput,
  ): Promise<StationOperatorRecord> => {
    const created = await this.requireMethod("createStationOperator")(input);
    this.updateState((prev) => ({
      ...prev,
      stationOperators: [created, ...prev.stationOperators],
    }));
    return created;
  };

  updateStationOperator = async (
    id: string,
    input: UpdateStationOperatorInput,
  ): Promise<StationOperatorRecord> => {
    const updated = await this.requireMethod("updateStationOperator")(id, input);
    this.updateState((prev) => ({
      ...prev,
      stationOperators: prev.stationOperators.map((o) => (o.id === id ? updated : o)),
    }));
    return updated;
  };

  deleteStationOperator = async (id: string): Promise<void> => {
    await this.requireMethod("deleteStationOperator")(id);
    this.updateState((prev) => ({
      ...prev,
      stationOperators: prev.stationOperators.filter((o) => o.id !== id),
    }));
  };

  createScale = async (input: CreateScaleInput): Promise<EdgeScaleRecord> => {
    const created = await this.requireMethod("createScale")(input);
    const refreshed = await this.requireMethod("listScales")();
    this.updateState((prev) => ({ ...prev, scales: refreshed }));
    return created;
  };

  updateScale = async (
    id: string,
    input: UpdateScaleInput,
  ): Promise<EdgeScaleRecord> => {
    const updated = await this.requireMethod("updateScale")(id, input);
    const refreshed = await this.requireMethod("listScales")();
    this.updateState((prev) => ({ ...prev, scales: refreshed }));
    return updated;
  };

  deleteScale = async (id: string): Promise<void> => {
    await this.requireMethod("deleteScale")(id);
    this.updateState((prev) => ({
      ...prev,
      scales: prev.scales.filter((s) => s.scale.id !== id),
      liveScaleReadings: Object.fromEntries(
        Object.entries(prev.liveScaleReadings).filter(([scaleId]) => scaleId !== id),
      ),
    }));
  };

  tareScale = async (id: string): Promise<ScaleWeightSnapshot> => {
    const snapshot = await this.requireMethod("tareScale")(id);
    this.updateState((prev) => ({
      ...prev,
      liveScaleReadings: { ...prev.liveScaleReadings, [id]: snapshot },
    }));
    return snapshot;
  };

  zeroScale = async (id: string): Promise<ScaleWeightSnapshot> => {
    const snapshot = await this.requireMethod("zeroScale")(id);
    this.updateState((prev) => ({
      ...prev,
      liveScaleReadings: { ...prev.liveScaleReadings, [id]: snapshot },
    }));
    return snapshot;
  };
}

export function createEdgeCockpitStore(
  client: EdgeCockpitClient,
  options?: EdgeCockpitStoreOptions,
): EdgeCockpitStore {
  return new EdgeCockpitStore(client, options);
}
