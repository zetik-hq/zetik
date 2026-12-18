import { describe, expect, it, vi } from "vitest";
import type { EdgeCockpitHydrationClient } from "./api.js";
import {
  EdgeCockpitStore,
  MAX_FAILOVER_FEED_ITEMS,
} from "./cockpit-store.js";
import type {
  ApiKeyRecord,
  AssistStatusResponse,
  EdgeEvent,
  LedgerVerifyResponse,
  LicenseView,
  PausedRfidJobSummary,
  PoolOverview,
  ScaleWeightSnapshot,
  ScaleWithHealth,
  StationOperatorRecord,
  StationProductRecord,
  StationProfileRecord,
  StationWorkOrderView,
  TemplateRecord,
  WatchedFolderRuleRecord,
} from "./types.js";

function makePool(poolId = "pool-dock-1"): PoolOverview {
  return {
    pool: {
      id: poolId,
      site_id: "site-eu",
      name: "Dock 1",
      failover_policy: "ACTIVE_STANDBY",
      max_in_flight: 1,
      created_at: "2026-12-08T08:00:00Z",
      updated_at: "2026-12-08T08:00:00Z",
    },
    endpoints: [
      {
        id: "prt-01",
        pool_id: poolId,
        name: "Printer 01",
        host: "10.20.1.10",
        port: 9100,
        protocol: "ZPL",
        role: "PRIMARY",
        dpi: 203,
        head_odometer_um: 25_000_000_000,
        head_max_um: 50_000_000_000,
        status: "ONLINE",
        last_seen_at: null,
        created_at: "2026-12-08T08:00:00Z",
        updated_at: "2026-12-08T08:00:00Z",
      },
    ],
    live_printers: [
      {
        id: "prt-01",
        name: "Printer 01",
        role: "PRIMARY",
        health: { state: "online" },
        printed_labels: 1420,
        head_odometer_mm: 25_000_000,
        total_um: 25_000_000_000,
        head_limit_mm: 50_000_000,
        wear_level: "NORMAL",
      },
    ],
  };
}

function makeScaleReading(
  scaleId: string,
  overrides: Partial<ScaleWeightSnapshot> = {},
): ScaleWeightSnapshot {
  return {
    scale_id: scaleId,
    weight_mg: 1_250_000,
    gross_mg: 1_300_000,
    tare_mg: 50_000,
    net_mg: 1_250_000,
    unit: "kg",
    unit_raw: "kg",
    stable: true,
    status: "OK",
    timestamp_utc: "2026-12-17T10:00:00Z",
    ...overrides,
  };
}

function makeScaleWithHealth(
  scaleId: string,
  lastReading: ScaleWeightSnapshot | null = null,
): ScaleWithHealth {
  return {
    scale: {
      id: scaleId,
      name: "Line 1 Bench Scale",
      protocol: "METTLER_TOLEDO_SICS",
      transport_type: "TCP",
      host: "10.20.2.5",
      port: 8000,
      device_path: null,
      baud_rate: 9600,
      data_bits: 8,
      parity: "NONE",
      stop_bits: 1,
      poll_interval_ms: 250,
      allow_remote_tare_zero: false,
      enabled: true,
      created_at: "2026-12-08T08:00:00Z",
      updated_at: "2026-12-08T08:00:00Z",
    },
    health: {
      scale_id: scaleId,
      connected: true,
      status: "OK",
      last_reading: lastReading,
      last_error: null,
      permission_hint: null,
      reconnect_count: 0,
      frames_parsed: 42,
      parse_errors: 0,
    },
  };
}

function makeHydrationClient(
  overrides: Partial<EdgeCockpitHydrationClient> = {},
): EdgeCockpitHydrationClient {
  const initialReading = makeScaleReading("scale-1");
  const template: TemplateRecord = {
    id: "tpl-1",
    tenant_id: "tenant-local",
    slug: "pallet",
    name: "Pallet",
    description: "",
    active_commit_id: "cmt-1",
    status: "ACTIVE",
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
  };
  const ledger: LedgerVerifyResponse = {
    valid: true,
    total_entries: 12,
    sealed_entries: 2,
    last_seq_no: 12,
    last_entry_hash: "deadbeef",
    last_sealed_seq_no: 10,
  };
  const license: LicenseView = {
    status: "valid",
    enterprise_features_locked: false,
    edition: "enterprise",
    license_id: "lic-1",
    tenant_id: "tenant-1",
    max_sites: 5,
    hardware_fingerprint: "NODE-1234",
    hardware_fingerprint_qr_svg: null,
    expires_at_unix_ms: null,
    grace_ends_at_unix_ms: null,
    grace_reason: null,
    expired_at_unix_ms: null,
    fountain: null,
  };
  const pausedJob: PausedRfidJobSummary = {
    job_id: "job-rfid-1",
    pool_id: "pool-dock-1",
    printer_id: "prt-01",
    paused_sequence: 3,
    total_labels: 10,
    confirmed_count: 2,
    remaining_labels: 8,
    void_count: 3,
    consecutive_voids: 3,
    next_sscc: "006141410000000036",
    pause_reason: "consecutive_voids_threshold",
    paused_at: "2026-12-17T09:50:00Z",
    updated_at: "2026-12-17T09:50:00Z",
  };
  const watchedFolder: WatchedFolderRuleRecord = {
    id: "wf-1",
    name: "SAP Drops",
    directory_path: "/var/spool/sap",
    file_format: "CSV",
    template_id: "tpl-1",
    pool_id: "pool-dock-1",
    field_mapping: { mappings: { lot: "lot" }, has_headers: true },
    enabled: true,
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
  };
  const apiKey: ApiKeyRecord = {
    id: "key-1",
    name: "erp",
    key_prefix: "ztk_abc",
    scope: "print",
    revoked_at: null,
    expires_at: null,
    last_used_at: null,
    created_at: "2026-12-08T08:00:00Z",
  };
  const assist: AssistStatusResponse = {
    active: true,
    session_id: "ast-1",
    code: "ZTK-111-222",
    level: "level1",
    allowed_printer_id: null,
    expires_at: "2026-12-17T12:00:00Z",
  };
  const profile: StationProfileRecord = {
    id: "st-1",
    name: "Packing 1",
    template_id: "tpl-1",
    pool_id: "pool-dock-1",
    scale_id: "scale-1",
    auto_print_config: { enabled: false },
    match_verify_config: { pre_print_enabled: false, post_print_enabled: false },
    allow_remote_tare_zero: false,
    reprint_reasons: [],
    max_reprints_per_job: null,
    visible_fields: [],
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
  };
  const product: StationProductRecord = {
    id: "prod-1",
    sku: "SKU-1",
    gtin: "03760123456789",
    name: "Widget",
    min_target_mg: null,
    max_target_mg: null,
    photo_mime: null,
    photo_url: null,
    metadata: {},
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
  };
  const workOrder: StationWorkOrderView = {
    id: "wo-1",
    of_number: "OF-100",
    product_id: "prod-1",
    locked_lot: "LOT-26A",
    target_quantity: 50,
    printed_quantity: 10,
    status: "ACTIVE",
    metadata: {},
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
    product,
  };
  const operator: StationOperatorRecord = {
    id: "op-1",
    display_name: "Alice",
    role: "OPERATOR",
    active: true,
    has_pin: true,
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:00:00Z",
  };

  return {
    listPools: vi.fn(async () => [makePool()]),
    listTemplates: vi.fn(async () => [template]),
    verifyLedger: vi.fn(async () => ledger),
    getLicense: vi.fn(async () => license),
    listPausedRfidJobs: vi.fn(async () => [pausedJob]),
    listWatchedFolders: vi.fn(async () => [watchedFolder]),
    listApiKeys: vi.fn(async () => [apiKey]),
    getAssistStatus: vi.fn(async () => assist),
    listStationProfiles: vi.fn(async () => [profile]),
    listStationProducts: vi.fn(async () => [product]),
    listStationWorkOrders: vi.fn(async () => [workOrder]),
    listStationOperators: vi.fn(async () => [operator]),
    listScales: vi.fn(async () => [makeScaleWithHealth("scale-1", initialReading)]),
    ...overrides,
  };
}

describe("EdgeCockpitStore — hydration & subscription", () => {
  it("hydrates all 13 workspace endpoints, seeds live scale readings, and notifies subscribers", async () => {
    const client = makeHydrationClient();
    const store = new EdgeCockpitStore(client);
    const onChange = vi.fn();
    const unsubscribe = store.subscribe(onChange);

    await store.hydrate();

    const snap = store.getSnapshot();
    expect(snap.pools).toHaveLength(1);
    expect(snap.templates).toHaveLength(1);
    expect(snap.ledger?.last_seq_no).toBe(12);
    expect(snap.license?.status).toBe("valid");
    expect(snap.pausedRfidJobs).toHaveLength(1);
    expect(snap.watchedFolders).toHaveLength(1);
    expect(snap.apiKeys).toHaveLength(1);
    expect(snap.assistStatus.code).toBe("ZTK-111-222");
    expect(snap.stationProfiles).toHaveLength(1);
    expect(snap.stationProducts).toHaveLength(1);
    expect(snap.stationWorkOrders).toHaveLength(1);
    expect(snap.stationOperators).toHaveLength(1);
    expect(snap.scales).toHaveLength(1);
    expect(snap.liveScaleReadings["scale-1"]?.weight_mg).toBe(1_250_000);
    expect(onChange).toHaveBeenCalled();

    const callsBeforeUnsub = onChange.mock.calls.length;
    unsubscribe();
    await store.hydrate();
    expect(onChange.mock.calls.length).toBe(callsBeforeUnsub);
  });

  it("tolerates partial rejections on admin-scoped endpoints and omitted listPausedRfidJobs", async () => {
    const client = makeHydrationClient({
      listWatchedFolders: vi.fn(async () => {
        throw new Error("403 Forbidden");
      }),
      listApiKeys: vi.fn(async () => {
        throw new Error("403 Forbidden");
      }),
      listScales: vi.fn(async () => {
        throw new Error("403 Forbidden");
      }),
    });
    delete client.listPausedRfidJobs;
    const store = new EdgeCockpitStore(client);

    await store.hydrate();

    const snap = store.getSnapshot();
    expect(snap.pools).toHaveLength(1);
    expect(snap.templates).toHaveLength(1);
    expect(snap.pausedRfidJobs).toEqual([]);
    expect(snap.watchedFolders).toEqual([]);
    expect(snap.apiKeys).toEqual([]);
    expect(snap.scales).toEqual([]);
  });
});

describe("EdgeCockpitStore — exhaustive EdgeEvent SSE reducer", () => {
  it("handles pool_state, printer_faulted, odometer_updated, and wear_alert transitions", () => {
    const store = new EdgeCockpitStore(
      {},
      { initialState: { pools: [makePool("pool-dock-1"), makePool("pool-dock-2")] } },
    );

    // pool_state updates matching pool and leaves unmatched pools untouched
    const basePrinter = makePool("pool-dock-1").live_printers[0];
    if (!basePrinter) throw new Error("missing seed printer");
    const updatedPrinter = {
      ...basePrinter,
      printed_labels: 2000,
    };
    store.applyEvent({
      type: "pool_state",
      pools: [{ pool_id: "pool-dock-1", printers: [updatedPrinter] }],
    });
    expect(store.getSnapshot().pools[0]?.live_printers[0]?.printed_labels).toBe(2000);
    expect(store.getSnapshot().pools[1]?.live_printers[0]?.printed_labels).toBe(1420);

    // printer_faulted marks the target printer as faulted with reason
    store.applyEvent({
      type: "printer_faulted",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      reason: "Ribbon Out",
    });
    expect(store.getSnapshot().pools[0]?.live_printers[0]?.health).toEqual({
      state: "faulted",
      reason: "Ribbon Out",
    });

    // odometer_updated recomputes wear_level (NORMAL -> AMBER -> RED)
    store.applyEvent({
      type: "odometer_updated",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      head_odometer_mm: 41_000_000,
      total_um: 41_000_000_000,
      head_limit_mm: 50_000_000,
    });
    const afterAmber = store.getSnapshot().pools[0]?.live_printers[0];
    expect(afterAmber?.head_odometer_mm).toBe(41_000_000);
    expect(afterAmber?.total_um).toBe(41_000_000_000);
    expect(afterAmber?.wear_level).toBe("AMBER");

    // wear_alert sets odometer, limit, and wear_level directly from alert
    store.applyEvent({
      type: "wear_alert",
      pool_id: "pool-dock-1",
      alert: {
        printer_id: "prt-01",
        level: "RED",
        head_odometer_mm: 48_500_000,
        head_limit_mm: 50_000_000,
      },
    });
    const afterRed = store.getSnapshot().pools[0]?.live_printers[0];
    expect(afterRed?.head_odometer_mm).toBe(48_500_000);
    expect(afterRed?.wear_level).toBe("RED");
  });

  it("handles failover_triggered with deterministic clock and caps the feed at 20 items", () => {
    let tick = Date.UTC(2026, 11, 17, 14, 30, 0);
    const store = new EdgeCockpitStore(
      {},
      {
        now: () => {
          const current = new Date(tick);
          tick += 1000;
          return current;
        },
      },
    );

    for (let i = 0; i < MAX_FAILOVER_FEED_ITEMS + 5; i += 1) {
      store.applyEvent({
        type: "failover_triggered",
        pool_id: "pool-dock-1",
        record: {
          from_printer_id: `prt-${i}`,
          to_printer_id: "prt-standby",
          reason: "Ribbon Out",
          at_sequence: i + 1,
          failover_latency_ms: 40,
        },
      });
    }

    const feed = store.getSnapshot().failoverFeed;
    expect(feed).toHaveLength(MAX_FAILOVER_FEED_ITEMS);
    // Most recent item is prepended first
    expect(feed[0]?.record.from_printer_id).toBe(`prt-${MAX_FAILOVER_FEED_ITEMS + 4}`);
    expect(feed[0]?.timestamp).toBe("14:30:24");
    expect(feed[feed.length - 1]?.record.from_printer_id).toBe("prt-5");
  });

  it("handles rfid_paused, rfid_resumed, and job_completed with paused-job filtering and refresh", async () => {
    const job1: PausedRfidJobSummary = {
      job_id: "job-1",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      paused_sequence: 1,
      total_labels: 5,
      confirmed_count: 0,
      remaining_labels: 5,
      void_count: 3,
      consecutive_voids: 3,
      pause_reason: "consecutive_voids_threshold",
      paused_at: "2026-12-17T10:00:00Z",
      updated_at: "2026-12-17T10:00:00Z",
    };
    const job2: PausedRfidJobSummary = { ...job1, job_id: "job-2" };

    let serverPaused: PausedRfidJobSummary[] = [job1, job2];
    const listPausedRfidJobs = vi.fn(async () => [...serverPaused]);
    const store = new EdgeCockpitStore({ listPausedRfidJobs });

    // rfid_paused refreshes the paused job list from the client
    store.applyEvent({
      type: "rfid_paused",
      job_id: "job-1",
      pool_id: "pool-dock-1",
      sequence: 1,
      consecutive_voids: 3,
    });
    await vi.waitFor(() => {
      expect(store.getSnapshot().pausedRfidJobs.map((j) => j.job_id)).toEqual([
        "job-1",
        "job-2",
      ]);
    });

    // rfid_resumed immediately removes job-1 optimistically and refreshes
    serverPaused = [job2];
    store.applyEvent({
      type: "rfid_resumed",
      job_id: "job-1",
      pool_id: "pool-dock-1",
      actor_id: "admin:op",
      resumed_from_sequence: 1,
    });
    expect(store.getSnapshot().pausedRfidJobs.map((j) => j.job_id)).toEqual(["job-2"]);
    await vi.waitFor(() => {
      expect(listPausedRfidJobs).toHaveBeenCalledTimes(2);
    });

    // job_completed immediately removes job-2 and refreshes
    serverPaused = [];
    store.applyEvent({
      type: "job_completed",
      job_id: "job-2",
      pool_id: "pool-dock-1",
      total_labels: 5,
    });
    expect(store.getSnapshot().pausedRfidJobs).toEqual([]);
    await vi.waitFor(() => {
      expect(listPausedRfidJobs).toHaveBeenCalledTimes(3);
    });
  });

  it("handles assist_session_started, assist_session_extended, and assist_session_ended", () => {
    const store = new EdgeCockpitStore();

    store.applyEvent({
      type: "assist_session_started",
      session_id: "ast-42",
      code: "ZTK-999-000",
      level: "level2",
      allowed_printer_id: "prt-01",
      expires_at: "2026-12-17T12:00:00Z",
    });
    expect(store.getSnapshot().assistStatus).toEqual({
      active: true,
      session_id: "ast-42",
      code: "ZTK-999-000",
      level: "level2",
      allowed_printer_id: "prt-01",
      expires_at: "2026-12-17T12:00:00Z",
    });

    store.applyEvent({
      type: "assist_session_extended",
      session_id: "ast-42",
      expires_at: "2026-12-17T13:00:00Z",
    });
    expect(store.getSnapshot().assistStatus.expires_at).toBe("2026-12-17T13:00:00Z");
    expect(store.getSnapshot().assistStatus.code).toBe("ZTK-999-000");

    store.applyEvent({
      type: "assist_session_ended",
      session_id: "ast-42",
      termination_reason: "operator_kill_switch",
      duration_ms: 12_000,
    });
    expect(store.getSnapshot().assistStatus.active).toBe(false);
    expect(store.getSnapshot().assistStatus.session_id).toBeNull();
  });

  it("handles scale_weight live readings and scale health connectivity transitions", () => {
    const store = new EdgeCockpitStore(
      {},
      { initialState: { scales: [makeScaleWithHealth("scale-1", null)] } },
    );

    store.applyEvent({
      type: "scale_weight",
      ...makeScaleReading("scale-1", { weight_mg: 2_500_000, status: "OK" }),
    });
    expect(store.getSnapshot().liveScaleReadings["scale-1"]?.weight_mg).toBe(2_500_000);
    expect(store.getSnapshot().scales[0]?.health.connected).toBe(true);
    expect(store.getSnapshot().scales[0]?.health.status).toBe("OK");
    expect(store.getSnapshot().scales[0]?.health.last_reading?.weight_mg).toBe(2_500_000);

    // DISCONNECTED flips health.connected to false
    store.applyEvent({
      type: "scale_weight",
      ...makeScaleReading("scale-1", { weight_mg: 0, status: "DISCONNECTED", stable: false }),
    });
    expect(store.getSnapshot().scales[0]?.health.connected).toBe(false);
    expect(store.getSnapshot().scales[0]?.health.status).toBe("DISCONNECTED");
  });

  it("treats station_state and shadow_capture_stopped as referential no-ops without notifying listeners", () => {
    const store = new EdgeCockpitStore();
    const onChange = vi.fn();
    store.subscribe(onChange);
    const before = store.getSnapshot();

    store.applyEvent({
      type: "station_state",
      station_id: "st-1",
      station_name: "Packing 1",
      template_id: "tpl-1",
      pool_id: "pool-dock-1",
      scale_id: null,
      active_operator: null,
      active_work_order: null,
      auto_print_enabled: false,
      match_verify_locked: false,
      last_job_id: null,
      updated_at: "2026-12-17T10:00:00Z",
    });
    store.applyEvent({
      type: "shadow_capture_stopped",
      campaign_id: "camp-1",
      site_id: "site-eu",
      size_cap_bytes: 1_000_000,
      captured_bytes: 1_000_000,
      stopped_at: "2026-12-17T10:00:00Z",
    });

    expect(store.getSnapshot()).toBe(before);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("wires connectEvents(), tracks sseConnected, and re-hydrates on reconnect after disconnect", async () => {
    const handlers: {
      emitEvent: ((event: EdgeEvent) => void) | null;
      emitState: ((connected: boolean) => void) | null;
    } = { emitEvent: null, emitState: null };
    const unsubscribeSpy = vi.fn();
    const listPools = vi.fn(async () => [makePool("pool-dock-1")]);

    const store = new EdgeCockpitStore({
      listPools,
      subscribeEvents: (onEvent, onStateChange) => {
        handlers.emitEvent = onEvent;
        handlers.emitState = onStateChange ?? null;
        onStateChange?.(true);
        return unsubscribeSpy;
      },
    });

    const disconnect = store.connectEvents();
    expect(store.getSnapshot().sseConnected).toBe(true);
    // Initial connect does not trigger duplicate hydration
    expect(listPools).not.toHaveBeenCalled();

    // Disconnect then reconnect triggers re-hydration of canonical state
    handlers.emitState?.(false);
    expect(store.getSnapshot().sseConnected).toBe(false);
    handlers.emitState?.(true);
    expect(store.getSnapshot().sseConnected).toBe(true);
    await vi.waitFor(() => {
      expect(listPools).toHaveBeenCalledTimes(1);
      expect(store.getSnapshot().pools).toHaveLength(1);
    });

    // Incoming event flows through the store
    handlers.emitEvent?.({
      type: "printer_faulted",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      reason: "Head Open",
    });
    expect(store.getSnapshot().pools[0]?.live_printers[0]?.health).toEqual({
      state: "faulted",
      reason: "Head Open",
    });

    disconnect();
    expect(unsubscribeSpy).toHaveBeenCalledTimes(1);
  });
});

describe("EdgeCockpitStore — auth and workspace mutations", () => {
  it("falls back to unauthenticated with error message when loadAuthStatus cannot reach daemon", async () => {
    const store = new EdgeCockpitStore({
      getAuthStatus: vi.fn(async () => {
        throw new Error("ECONNREFUSED");
      }),
    });

    await store.loadAuthStatus();

    const snap = store.getSnapshot();
    expect(snap.authError).toBe("ECONNREFUSED");
    expect(snap.authStatus).toEqual({
      bootstrapped: true,
      authenticated: false,
      actor_id: null,
      scope: null,
    });
  });

  it("handles logoutAdmin by clearing auth state and resetting assist status", async () => {
    const logoutAdmin = vi.fn(async () => {});
    const store = new EdgeCockpitStore(
      { logoutAdmin },
      {
        initialState: {
          authStatus: {
            bootstrapped: true,
            authenticated: true,
            actor_id: "admin:op",
            scope: "admin",
          },
          assistStatus: {
            active: true,
            session_id: "ast-1",
            code: "ZTK-111-222",
            level: "level1",
            allowed_printer_id: null,
            expires_at: "2026-12-17T12:00:00Z",
          },
        },
      },
    );

    await store.logoutAdmin();

    expect(logoutAdmin).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().authStatus?.authenticated).toBe(false);
    expect(store.getSnapshot().authStatus?.actor_id).toBeNull();
    expect(store.getSnapshot().assistStatus.active).toBe(false);
  });

  it("starts, extends, and kills assist sessions and surfaces start errors", async () => {
    const startAssistSession = vi
      .fn()
      .mockRejectedValueOnce(new Error("Assist disabled"))
      .mockResolvedValueOnce({
        session_id: "ast-9",
        code: "ZTK-555-666",
        level: "level2",
        allowed_printer_id: "prt-01",
        allowed_printer_ip: "10.20.1.10",
        allowed_printer_port: 9100,
        expires_at: "2026-12-17T12:00:00Z",
      });
    const extendAssistSession = vi.fn(async () => ({
      session_id: "ast-9",
      expires_at: "2026-12-17T13:00:00Z",
    }));
    const killAssistSession = vi.fn(async () => ({
      session_id: "ast-9",
      termination_reason: "operator_kill_switch",
      duration_ms: 5_000,
      resources_read: [],
      ledger_seq_no: 42,
    }));

    const store = new EdgeCockpitStore({
      startAssistSession,
      extendAssistSession,
      killAssistSession,
    });

    expect(await store.startAssistSession("level2", "prt-01")).toBe(false);
    expect(store.getSnapshot().assistError).toBe("Assist disabled");
    expect(store.getSnapshot().assistStatus.active).toBe(false);

    expect(await store.startAssistSession("level2", "prt-01")).toBe(true);
    expect(store.getSnapshot().assistError).toBeNull();
    expect(store.getSnapshot().assistStatus.code).toBe("ZTK-555-666");

    await store.extendAssistSession();
    expect(store.getSnapshot().assistStatus.expires_at).toBe("2026-12-17T13:00:00Z");

    await store.killAssistSession();
    expect(store.getSnapshot().assistStatus.active).toBe(false);
  });

  it("removes both scale entry and live reading on deleteScale", async () => {
    const deleteScale = vi.fn(async () => {});
    const reading = makeScaleReading("scale-1");
    const store = new EdgeCockpitStore(
      { deleteScale },
      {
        initialState: {
          scales: [makeScaleWithHealth("scale-1", reading)],
          liveScaleReadings: { "scale-1": reading },
        },
      },
    );

    await store.deleteScale("scale-1");

    expect(deleteScale).toHaveBeenCalledWith("scale-1");
    expect(store.getSnapshot().scales).toEqual([]);
    expect(store.getSnapshot().liveScaleReadings).toEqual({});
  });

  it("logs a warning when refreshing paused RFID jobs fails after an event", async () => {
    const refreshError = new Error("edge daemon temporarily unreachable");
    const listPausedRfidJobs = vi.fn(async () => {
      throw refreshError;
    });
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

    try {
      const store = new EdgeCockpitStore({ listPausedRfidJobs });
      store.applyEvent({
        type: "rfid_paused",
        job_id: "job-rfid-err",
        pool_id: "pool-dock-1",
        printer_id: "prt-01",
        sequence: 3,
        consecutive_voids: 3,
      });

      await vi.waitFor(() => {
        expect(warnSpy).toHaveBeenCalledWith(
          "[EdgeCockpitStore] failed to refresh paused RFID jobs after event",
          "rfid_paused",
          refreshError,
        );
      });
    } finally {
      warnSpy.mockRestore();
    }
  });
});
