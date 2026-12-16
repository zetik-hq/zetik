import "@testing-library/jest-dom/vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { EdgeCockpitApp } from "../App.js";
import type { EdgeApiClient } from "../api.js";
import type {
  EdgeEvent,
  EdgeScaleRecord,
  PoolOverview,
  ScaleWithHealth,
  StationOperatorRecord,
  StationProductRecord,
  StationProfileRecord,
  StationWorkOrderView,
  TemplateRecord,
} from "../types.js";

function createStationsMockClient(
  seed: Partial<{
    profiles: StationProfileRecord[];
    products: StationProductRecord[];
    workOrders: StationWorkOrderView[];
    operators: StationOperatorRecord[];
    scales: ScaleWithHealth[];
  }> = {},
) {
  let sseListener: ((event: EdgeEvent) => void) | null = null;
  let profiles: StationProfileRecord[] = [...(seed.profiles ?? [])];
  let products: StationProductRecord[] = [...(seed.products ?? [])];
  let workOrders: StationWorkOrderView[] = [...(seed.workOrders ?? [])];
  let operators: StationOperatorRecord[] = [...(seed.operators ?? [])];
  let scales: ScaleWithHealth[] = [...(seed.scales ?? [])];

  const pools: PoolOverview[] = [
    {
      pool: {
        id: "pool-pack-1",
        site_id: "site-eu",
        name: "Packaging Line 1",
        failover_policy: "ACTIVE_STANDBY",
        max_in_flight: 1,
        created_at: "2026-12-08T08:00:00Z",
        updated_at: "2026-12-08T08:00:00Z",
      },
      endpoints: [],
      live_printers: [],
    },
  ];

  const templates: TemplateRecord[] = [
    {
      id: "tpl-catch-weight",
      tenant_id: "tenant-local",
      slug: "catch-weight-gs1",
      name: "Catch-Weight GS1-128",
      description: "Net weight seafood label",
      active_commit_id: "cmt-1",
      status: "ACTIVE",
      created_at: "2026-12-08T08:00:00Z",
      updated_at: "2026-12-08T08:00:00Z",
    },
  ];

  const client: EdgeApiClient = {
    getAuthStatus: vi.fn(async () => ({
      bootstrapped: true,
      authenticated: true,
      actor_id: "admin:methods",
      scope: "admin" as const,
    })),
    bootstrapAdmin: vi.fn(async () => {}),
    loginAdmin: vi.fn(async () => ({
      session_id: "sess-1",
      username: "methods",
      expires_at: "2026-12-09T08:00:00Z",
    })),
    logoutAdmin: vi.fn(async () => {}),
    listApiKeys: vi.fn(async () => []),
    createApiKey: vi.fn(async () => {
      throw new Error("unused");
    }),
    createPairingKey: vi.fn(async () => {
      throw new Error("unused");
    }),
    rotateApiKey: vi.fn(async () => {
      throw new Error("unused");
    }),
    revokeApiKey: vi.fn(async () => {}),
    listPools: vi.fn(async () => pools),
    triggerManualFailover: vi.fn(async () => {
      throw new Error("unused");
    }),
    recoverPrinter: vi.fn(async () => {
      const first = pools[0];
      if (!first) throw new Error("no pool");
      return first;
    }),
    updatePrinterRfidCalibration: vi.fn(async () => {
      throw new Error("unused");
    }),
    listPrinterVoids: vi.fn(async () => []),
    listTemplates: vi.fn(async () => templates),
    listWatchedFolders: vi.fn(async () => []),
    previewWatchedFolder: vi.fn(async () => {
      throw new Error("unused");
    }),
    createWatchedFolder: vi.fn(async () => {
      throw new Error("unused");
    }),
    updateWatchedFolder: vi.fn(async () => {
      throw new Error("unused");
    }),
    deleteWatchedFolder: vi.fn(async () => {}),
    getAssistStatus: vi.fn(async () => ({
      active: false,
      session_id: null,
      code: null,
      level: null,
      allowed_printer_id: null,
      expires_at: null,
    })),
    startAssistSession: vi.fn(async () => {
      throw new Error("unused");
    }),
    extendAssistSession: vi.fn(async () => {
      throw new Error("unused");
    }),
    killAssistSession: vi.fn(async () => {
      throw new Error("unused");
    }),
    verifyLedger: vi.fn(async () => ({
      valid: true,
      total_entries: 4,
      sealed_entries: 1,
      last_seq_no: 4,
      last_entry_hash: "beef",
      last_sealed_seq_no: 4,
    })),
    listStationProfiles: vi.fn(async () => profiles),
    createStationProfile: vi.fn(async (input) => {
      const created: StationProfileRecord = {
        id: input.id ?? `st-${profiles.length + 1}`,
        name: input.name,
        template_id: input.template_id,
        pool_id: input.pool_id,
        scale_id: input.scale_id,
        auto_print_config: input.auto_print_config,
        match_verify_config: input.match_verify_config,
        allow_remote_tare_zero: input.allow_remote_tare_zero,
        reprint_reasons: input.reprint_reasons,
        max_reprints_per_job: input.max_reprints_per_job,
        visible_fields: input.visible_fields,
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      };
      profiles = [created, ...profiles];
      return created;
    }),
    updateStationProfile: vi.fn(async (id, input) => {
      const updated: StationProfileRecord = {
        id,
        name: input.name,
        template_id: input.template_id,
        pool_id: input.pool_id,
        scale_id: input.scale_id,
        auto_print_config: input.auto_print_config,
        match_verify_config: input.match_verify_config,
        allow_remote_tare_zero: input.allow_remote_tare_zero,
        reprint_reasons: input.reprint_reasons,
        max_reprints_per_job: input.max_reprints_per_job,
        visible_fields: input.visible_fields,
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:05:00Z",
      };
      profiles = profiles.map((p) => (p.id === id ? updated : p));
      return updated;
    }),
    deleteStationProfile: vi.fn(async (id) => {
      profiles = profiles.filter((p) => p.id !== id);
    }),
    listStationProducts: vi.fn(async () => products),
    createStationProduct: vi.fn(async (input) => {
      const id = input.id ?? `prod-${products.length + 1}`;
      const created: StationProductRecord = {
        id,
        sku: input.sku,
        gtin: input.gtin,
        name: input.name,
        min_target_mg: input.min_target_mg,
        max_target_mg: input.max_target_mg,
        photo_mime: input.photo_mime ?? null,
        photo_url: input.photo_base64 ? `/api/v1/stations/assets/${id}` : null,
        metadata: input.metadata ?? {},
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      };
      products = [created, ...products];
      return created;
    }),
    updateStationProduct: vi.fn(async (id, input) => {
      const existing = products.find((p) => p.id === id);
      const updated: StationProductRecord = {
        id,
        sku: input.sku,
        gtin: input.gtin,
        name: input.name,
        min_target_mg: input.min_target_mg,
        max_target_mg: input.max_target_mg,
        photo_mime: input.photo_mime ?? existing?.photo_mime ?? null,
        photo_url: input.photo_base64
          ? `/api/v1/stations/assets/${id}`
          : existing?.photo_url ?? null,
        metadata: input.metadata ?? existing?.metadata ?? {},
        created_at: existing?.created_at ?? "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:05:00Z",
      };
      products = products.map((p) => (p.id === id ? updated : p));
      return updated;
    }),
    deleteStationProduct: vi.fn(async (id) => {
      products = products.filter((p) => p.id !== id);
    }),
    listStationWorkOrders: vi.fn(async () => workOrders),
    createStationWorkOrder: vi.fn(async (input) => {
      const prod = products.find((p) => p.id === input.product_id) ?? products[0];
      if (!prod) throw new Error("missing product");
      const created: StationWorkOrderView = {
        id: input.id ?? `wo-${workOrders.length + 1}`,
        of_number: input.of_number,
        product_id: input.product_id,
        locked_lot: input.locked_lot,
        target_quantity: input.target_quantity,
        printed_quantity: 0,
        status: input.status,
        metadata: input.metadata ?? {},
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
        product: prod,
      };
      workOrders = [created, ...workOrders];
      return created;
    }),
    updateStationWorkOrder: vi.fn(async (id, input) => {
      const prod = products.find((p) => p.id === input.product_id) ?? products[0];
      if (!prod) throw new Error("missing product");
      const existing = workOrders.find((w) => w.id === id);
      const updated: StationWorkOrderView = {
        id,
        of_number: input.of_number,
        product_id: input.product_id,
        locked_lot: input.locked_lot,
        target_quantity: input.target_quantity,
        printed_quantity: existing?.printed_quantity ?? 0,
        status: input.status,
        metadata: input.metadata ?? {},
        created_at: existing?.created_at ?? "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:05:00Z",
        product: prod,
      };
      workOrders = workOrders.map((w) => (w.id === id ? updated : w));
      return updated;
    }),
    deleteStationWorkOrder: vi.fn(async (id) => {
      workOrders = workOrders.filter((w) => w.id !== id);
    }),
    listStationOperators: vi.fn(async () => operators),
    createStationOperator: vi.fn(async (input) => {
      const created: StationOperatorRecord = {
        id: input.id ?? `op-${operators.length + 1}`,
        display_name: input.display_name,
        role: input.role,
        active: input.active,
        has_pin: Boolean(input.pin && input.pin.trim().length > 0),
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      };
      operators = [created, ...operators];
      return created;
    }),
    updateStationOperator: vi.fn(async (id, input) => {
      const existing = operators.find((o) => o.id === id);
      const updated: StationOperatorRecord = {
        id,
        display_name: input.display_name,
        role: input.role,
        active: input.active,
        has_pin:
          input.pin && input.pin.trim().length > 0
            ? true
            : existing?.has_pin ?? false,
        created_at: existing?.created_at ?? "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:05:00Z",
      };
      operators = operators.map((o) => (o.id === id ? updated : o));
      return updated;
    }),
    deleteStationOperator: vi.fn(async (id) => {
      operators = operators.filter((o) => o.id !== id);
    }),
    listScales: vi.fn(async () => scales),
    createScale: vi.fn(async (input) => {
      const created: EdgeScaleRecord = {
        id: input.id ?? `scale-${scales.length + 1}`,
        name: input.name,
        protocol: input.protocol,
        transport_type: input.transport_type,
        host: input.host ?? null,
        port: input.port ?? null,
        device_path: input.device_path ?? null,
        baud_rate: input.baud_rate ?? 9600,
        data_bits: input.data_bits ?? 8,
        parity: input.parity ?? "NONE",
        stop_bits: input.stop_bits ?? 1,
        poll_interval_ms: input.poll_interval_ms ?? 250,
        allow_remote_tare_zero: input.allow_remote_tare_zero ?? false,
        enabled: input.enabled ?? true,
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      };
      scales = [
        {
          scale: created,
          health: {
            scale_id: created.id,
            connected: created.transport_type === "VIRTUAL",
            status: created.transport_type === "VIRTUAL" ? "OK" : "DISCONNECTED",
            last_reading: null,
            last_error: null,
            permission_hint: null,
            reconnect_count: 0,
            frames_parsed: 0,
            parse_errors: 0,
          },
        },
        ...scales,
      ];
      return created;
    }),
    updateScale: vi.fn(async (id, input) => {
      const existing = scales.find((s) => s.scale.id === id);
      if (!existing) throw new Error("missing scale");
      const updated: EdgeScaleRecord = {
        ...existing.scale,
        ...input,
        updated_at: "2026-12-08T10:05:00Z",
      };
      scales = scales.map((s) =>
        s.scale.id === id ? { ...s, scale: updated } : s,
      );
      return updated;
    }),
    deleteScale: vi.fn(async (id) => {
      scales = scales.filter((s) => s.scale.id !== id);
    }),
    tareScale: vi.fn(async (id) => ({
      scale_id: id,
      weight_mg: 0,
      gross_mg: 250_000,
      tare_mg: 250_000,
      net_mg: 0,
      unit: "mg",
      unit_raw: "g",
      stable: true,
      status: "OK" as const,
      timestamp_utc: "2026-12-08T10:05:00Z",
    })),
    zeroScale: vi.fn(async (id) => ({
      scale_id: id,
      weight_mg: 0,
      gross_mg: 0,
      tare_mg: 0,
      net_mg: 0,
      unit: "mg",
      unit_raw: "g",
      stable: true,
      status: "OK" as const,
      timestamp_utc: "2026-12-08T10:05:00Z",
    })),
    subscribeEvents: vi.fn((onEvent, onStateChange) => {
      sseListener = onEvent;
      onStateChange?.(true);
      return () => {
        sseListener = null;
      };
    }),
    getLicense: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    uploadZlic: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    importDelegation: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    submitFountainFrame: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    resetFountain: vi.fn(async () => {}),
    exportZdiag: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    previewZfix: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    applyZfix: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    getOtStatus: vi.fn(async () => ({ enabled: false, lines: [] })),
    listOtProfiles: vi.fn(async () => []),
    createOtProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateOtProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteOtProfile: vi.fn(async () => {}),
    listOtCameras: vi.fn(async () => []),
    createOtCamera: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteOtCamera: vi.fn(async () => {}),
    getOtEscalationPolicy: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    putOtEscalationPolicy: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    listOtCoders: vi.fn(async () => []),
    createOtCoder: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteOtCoder: vi.fn(async () => {}),
    subscribeOtEvents: vi.fn(() => () => {}),
    getErpStatus: vi.fn(async () => ({ enabled: false, connectors: [] })),
    listErpProfiles: vi.fn(async () => []),
    createErpProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateErpProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteErpProfile: vi.fn(async () => {}),
    testErpConnection: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    listErpMappings: vi.fn(async () => []),
    upsertErpMapping: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteErpMapping: vi.fn(async () => {}),
    listErpSubscriptions: vi.fn(async () => []),
    subscribeErpEvents: vi.fn(() => () => {}),
  };

  return {
    client,
    emitSse: (event: EdgeEvent) => {
      act(() => {
        sseListener?.(event);
      });
    },
  };
}

describe("EdgeCockpitApp — Stations Tab (Issue #73)", () => {
  it("creates a station profile with Auto-Print, Match & Verify, opt-in Tare/Zero default off, reprint governance, and a one-click /station/ link", async () => {
    const user = userEvent.setup();
    const { client } = createStationsMockClient({
      scales: [
        {
          scale: {
            id: "scale-line-1",
            name: "Mettler Line 1",
            protocol: "METTLER_TOLEDO_SICS",
            transport_type: "TCP",
            host: "10.20.1.50",
            port: 8001,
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
            scale_id: "scale-line-1",
            connected: true,
            status: "OK",
            last_reading: null,
            last_error: null,
            permission_hint: null,
            reconnect_count: 0,
            frames_parsed: 10,
            parse_errors: 0,
          },
        },
      ],
    });

    render(<EdgeCockpitApp apiClient={client} />);

    const stationsTab = await screen.findByTestId("tab-stations");
    await user.click(stationsTab);

    await user.type(screen.getByTestId("station-name-input"), "Seafood Packing 01");
    await user.selectOptions(screen.getByTestId("station-template-select"), "tpl-catch-weight");
    await user.selectOptions(screen.getByTestId("station-pool-select"), "pool-pack-1");
    await user.selectOptions(screen.getByTestId("station-scale-select"), "scale-line-1");
    await user.clear(screen.getByTestId("station-visible-fields-input"));
    await user.type(screen.getByTestId("station-visible-fields-input"), "lot, best_before");

    // Auto-Print parameters
    await user.click(screen.getByTestId("station-autoprint-toggle"));
    await user.clear(screen.getByTestId("station-debounce-input"));
    await user.type(screen.getByTestId("station-debounce-input"), "650");
    await user.clear(screen.getByTestId("station-min-weight-input"));
    await user.type(screen.getByTestId("station-min-weight-input"), "50000");
    await user.clear(screen.getByTestId("station-zero-return-input"));
    await user.type(screen.getByTestId("station-zero-return-input"), "10000");

    // Match & Verify Pre/Post toggles
    await user.click(screen.getByTestId("station-match-pre-toggle"));
    await user.click(screen.getByTestId("station-match-post-toggle"));

    // Opt-in remote Tare/Zero defaults to unchecked (OIML/MID compliance)
    expect(screen.getByTestId("station-tare-zero-toggle")).not.toBeChecked();

    // Max reprints per job
    await user.type(screen.getByTestId("station-max-reprints-input"), "3");

    await user.click(screen.getByTestId("station-save-btn"));

    await waitFor(() => {
      expect(client.createStationProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          name: "Seafood Packing 01",
          template_id: "tpl-catch-weight",
          pool_id: "pool-pack-1",
          scale_id: "scale-line-1",
          allow_remote_tare_zero: false,
          max_reprints_per_job: 3,
          visible_fields: ["lot", "best_before"],
          auto_print_config: {
            enabled: true,
            debounce_ms: 650,
            min_weight_mg: 50000,
            zero_return_mg: 10000,
          },
          match_verify_config: {
            pre_print_enabled: true,
            post_print_enabled: true,
          },
        }),
      );
    });

    const launchLink = await screen.findByTestId("station-launch-st-1");
    expect(launchLink).toHaveAttribute("href", "/station/?station=st-1");
  });

  it("manages local Air-Gap products, rejects photos > 512 KB, and uploads valid WebP/PNG reference photos", async () => {
    const user = userEvent.setup();
    const { client } = createStationsMockClient();

    render(<EdgeCockpitApp apiClient={client} />);
    await user.click(await screen.findByTestId("tab-stations"));
    await user.click(screen.getByTestId("stations-subtab-products"));

    await user.type(screen.getByTestId("product-sku-input"), "SALMON-400");
    await user.type(screen.getByTestId("product-gtin-input"), "03456789012345");
    await user.type(screen.getByTestId("product-name-input"), "Atlantic Salmon Fillet");
    await user.type(screen.getByTestId("product-min-weight-input"), "380000");
    await user.type(screen.getByTestId("product-max-weight-input"), "420000");

    // Attempt uploading an oversized 600 KB PNG -> should be rejected client-side
    const oversizedFile = new File([new Uint8Array(600 * 1024)], "huge.png", {
      type: "image/png",
    });
    const fileInput = screen.getByTestId("product-photo-input");
    await user.upload(fileInput, oversizedFile);
    expect(await screen.findByRole("alert")).toHaveTextContent(/512 KB/i);

    // Upload a valid small PNG -> should be encoded to base64 and persisted
    const validPng = new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])], "salmon.png", {
      type: "image/png",
    });
    await user.upload(fileInput, validPng);
    await waitFor(() => {
      expect(screen.getByTestId("product-photo-status")).toHaveTextContent(/salmon\.png/i);
    });

    await user.click(screen.getByTestId("product-save-btn"));

    await waitFor(() => {
      expect(client.createStationProduct).toHaveBeenCalledWith(
        expect.objectContaining({
          sku: "SALMON-400",
          gtin: "03456789012345",
          name: "Atlantic Salmon Fillet",
          min_target_mg: 380000,
          max_target_mg: 420000,
          photo_mime: "image/png",
          photo_base64: expect.any(String),
        }),
      );
    });

    expect(await screen.findByText("Atlantic Salmon Fillet")).toBeInTheDocument();
  });

  it("creates Work Orders (OF) with locked lot and target quantity, and manages operators without exposing badge/PIN secrets", async () => {
    const user = userEvent.setup();
    const { client } = createStationsMockClient({
      products: [
        {
          id: "prod-1",
          sku: "SALMON-400",
          gtin: "03456789012345",
          name: "Atlantic Salmon Fillet",
          min_target_mg: 380_000,
          max_target_mg: 420_000,
          photo_mime: null,
          photo_url: null,
          metadata: {},
          created_at: "2026-12-08T08:00:00Z",
          updated_at: "2026-12-08T08:00:00Z",
        },
      ],
    });

    render(<EdgeCockpitApp apiClient={client} />);
    await user.click(await screen.findByTestId("tab-stations"));

    // Work Orders CRUD
    await user.click(screen.getByTestId("stations-subtab-work-orders"));
    await user.type(screen.getByTestId("wo-of-input"), "OF-2026-0099");
    await user.selectOptions(screen.getByTestId("wo-product-select"), "prod-1");
    await user.type(screen.getByTestId("wo-lot-input"), "LOT-DEC08-A");
    await user.clear(screen.getByTestId("wo-target-qty-input"));
    await user.type(screen.getByTestId("wo-target-qty-input"), "250");
    await user.click(screen.getByTestId("wo-save-btn"));

    await waitFor(() => {
      expect(client.createStationWorkOrder).toHaveBeenCalledWith(
        expect.objectContaining({
          of_number: "OF-2026-0099",
          product_id: "prod-1",
          locked_lot: "LOT-DEC08-A",
          target_quantity: 250,
          status: "ACTIVE",
        }),
      );
    });
    expect(await screen.findByText("OF-2026-0099")).toBeInTheDocument();

    // Operators CRUD (create + verify secrets never rendered back)
    await user.click(screen.getByTestId("stations-subtab-operators"));
    await user.type(screen.getByTestId("operator-name-input"), "Claire Moreau");
    await user.type(screen.getByTestId("operator-badge-input"), "RFID-SECRET-9988");
    await user.type(screen.getByTestId("operator-pin-input"), "4821");
    await user.selectOptions(screen.getByTestId("operator-role-select"), "SUPERVISOR");
    await user.click(screen.getByTestId("operator-save-btn"));

    await waitFor(() => {
      expect(client.createStationOperator).toHaveBeenCalledWith(
        expect.objectContaining({
          display_name: "Claire Moreau",
          badge: "RFID-SECRET-9988",
          pin: "4821",
          role: "SUPERVISOR",
          active: true,
        }),
      );
    });

    expect(await screen.findByText("Claire Moreau")).toBeInTheDocument();
    // Stored badge/PIN secrets must never be displayed in the DOM after submission
    expect(screen.queryByText(/RFID-SECRET-9988/)).not.toBeInTheDocument();
    expect(screen.queryByText(/4821/)).not.toBeInTheDocument();

    // Rotate badge/PIN and deactivate
    await user.click(screen.getByTestId("operator-edit-op-1"));
    await user.type(screen.getByTestId("operator-badge-input"), "RFID-ROTATED-77");
    await user.click(screen.getByTestId("operator-active-toggle"));
    await user.click(screen.getByTestId("operator-save-btn"));

    await waitFor(() => {
      expect(client.updateStationOperator).toHaveBeenCalledWith(
        "op-1",
        expect.objectContaining({
          display_name: "Claire Moreau",
          badge: "RFID-ROTATED-77",
          role: "SUPERVISOR",
          active: false,
        }),
      );
    });
  });

  it("commissions industrial scales, streams live SSE weight/fault telemetry, and surfaces Linux dialout/udev diagnostics", async () => {
    const user = userEvent.setup();
    const { client, emitSse } = createStationsMockClient({
      scales: [
        {
          scale: {
            id: "scale-usb-1",
            name: "Ohaus Bench USB",
            protocol: "OHAUS",
            transport_type: "SERIAL",
            host: null,
            port: null,
            device_path: "/dev/ttyUSB0",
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
            scale_id: "scale-usb-1",
            connected: false,
            status: "DISCONNECTED",
            last_reading: null,
            last_error: "Permission denied opening /dev/ttyUSB0",
            permission_hint:
              "Add the zetik-edge service user to the `dialout` group (`sudo usermod -aG dialout zetik`) or install a udev rule for /dev/ttyUSB0.",
            reconnect_count: 3,
            frames_parsed: 0,
            parse_errors: 0,
          },
        },
      ],
    });

    render(<EdgeCockpitApp apiClient={client} />);
    await user.click(await screen.findByTestId("tab-stations"));
    await user.click(screen.getByTestId("stations-subtab-scales"));

    // Linux dialout/udev permission diagnostic hint must be prominently surfaced
    const diagBanner = await screen.findByTestId("scale-permission-hint-scale-usb-1");
    expect(diagBanner).toHaveTextContent(/dialout/i);
    expect(diagBanner).toHaveTextContent(/udev/i);

    // Remote Tare/Zero buttons must be disabled when opt-in allow_remote_tare_zero is false
    expect(screen.getByTestId("scale-tare-scale-usb-1")).toBeDisabled();
    expect(screen.getByTestId("scale-zero-scale-usb-1")).toBeDisabled();

    // Stream live SSE weight reading -> gross_mg, tare_mg, net_mg, stable update in real time
    emitSse({
      type: "scale_weight",
      scale_id: "scale-usb-1",
      weight_mg: 1_250_000,
      gross_mg: 1_500_000,
      tare_mg: 250_000,
      net_mg: 1_250_000,
      unit: "mg",
      unit_raw: "kg",
      stable: true,
      status: "OK",
      timestamp_utc: "2026-12-08T10:15:00Z",
    });

    const telemetry = await screen.findByTestId("scale-telemetry-scale-usb-1");
    expect(telemetry).toHaveTextContent("1.250 kg");
    expect(telemetry).toHaveTextContent("1.500 kg");
    expect(telemetry).toHaveTextContent("250.0 g");
    expect(telemetry).toHaveTextContent(/STABLE/i);

    // Stream an OVERLOAD fault event
    emitSse({
      type: "scale_weight",
      scale_id: "scale-usb-1",
      weight_mg: 0,
      gross_mg: 0,
      tare_mg: 0,
      net_mg: 0,
      unit: "mg",
      unit_raw: "kg",
      stable: false,
      status: "OVERLOAD",
      timestamp_utc: "2026-12-08T10:15:02Z",
    });

    await waitFor(() => {
      expect(screen.getByTestId("scale-status-scale-usb-1")).toHaveTextContent(
        "OVERLOAD",
      );
    });

    // Create a new TCP Mettler Toledo scale
    await user.type(screen.getByTestId("scale-name-input"), "Mettler Dock 2");
    await user.selectOptions(
      screen.getByTestId("scale-protocol-select"),
      "METTLER_TOLEDO_SICS",
    );
    await user.selectOptions(screen.getByTestId("scale-transport-select"), "TCP");
    await user.type(screen.getByTestId("scale-host-input"), "10.20.1.55");
    await user.clear(screen.getByTestId("scale-port-input"));
    await user.type(screen.getByTestId("scale-port-input"), "8001");
    await user.click(screen.getByTestId("scale-save-btn"));

    await waitFor(() => {
      expect(client.createScale).toHaveBeenCalledWith(
        expect.objectContaining({
          name: "Mettler Dock 2",
          protocol: "METTLER_TOLEDO_SICS",
          transport_type: "TCP",
          host: "10.20.1.55",
          port: 8001,
          allow_remote_tare_zero: false,
        }),
      );
    });
  });

  it("inspects raw vs normalized payloads in the live USB HID scanner test widget and flags AZERTY/QWERTY drift", async () => {
    const user = userEvent.setup();
    const { client } = createStationsMockClient();

    render(<EdgeCockpitApp apiClient={client} />);
    await user.click(await screen.findByTestId("tab-stations"));
    await user.click(screen.getByTestId("stations-subtab-scanner"));

    const input = screen.getByTestId("hid-scanner-input");
    await user.type(input, '&é"\'(-è_çà{Enter}');

    expect(await screen.findByTestId("hid-raw-payload")).toHaveTextContent(
      '&é"\'(-è_çà',
    );
    expect(screen.getByTestId("hid-normalized-payload")).toHaveTextContent(
      "1234567890",
    );
    expect(screen.getByTestId("hid-drift-warning")).toHaveTextContent(/AZERTY/i);

    // Clean ASCII scan clears the drift warning
    await user.type(input, "0103456789012345{Enter}");
    expect(screen.getByTestId("hid-normalized-payload")).toHaveTextContent(
      "0103456789012345",
    );
    expect(screen.queryByTestId("hid-drift-warning")).not.toBeInTheDocument();
  });
});
