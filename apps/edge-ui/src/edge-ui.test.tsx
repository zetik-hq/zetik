import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { EdgeCockpitApp } from "./App.js";
import type { CreateWatchedFolderInput, EdgeApiClient } from "./api.js";
import type {
  ApiKeyRecord,
  AssistStatusResponse,
  AuthStatusResponse,
  EdgeEvent,
  LicenseView,
  PoolOverview,
  TemplateRecord,
  WatchedFolderRuleRecord,
} from "./types.js";
import { computeWearSummary } from "./wear.js";

function createMockPools(): PoolOverview[] {
  return [
    {
      pool: {
        id: "pool-dock-1",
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
          pool_id: "pool-dock-1",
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
        {
          id: "prt-02",
          pool_id: "pool-dock-1",
          name: "Printer 02",
          host: "10.20.1.11",
          port: 9100,
          protocol: "ZPL",
          role: "STANDBY_FAILOVER",
          dpi: 203,
          head_odometer_um: 5_000_000_000,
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
          vision_grade: "A",
        },
        {
          id: "prt-02",
          name: "Printer 02",
          role: "STANDBY_FAILOVER",
          health: { state: "online" },
          printed_labels: 120,
          head_odometer_mm: 5_000_000,
          total_um: 5_000_000_000,
          head_limit_mm: 50_000_000,
          wear_level: "NORMAL",
        },
      ],
    },
  ];
}

function createMockClient(
  overrides: Partial<{
    authStatus: AuthStatusResponse;
    assistStatus: AssistStatusResponse;
    license: LicenseView;
  }> = {},
) {
  const license: LicenseView = overrides.license ?? {
    status: "community",
    enterprise_features_locked: true,
    edition: "community",
    license_id: null,
    tenant_id: null,
    max_sites: null,
    hardware_fingerprint: "NODE-TEST-0000-0000",
    hardware_fingerprint_qr_svg: null,
    expires_at_unix_ms: null,
    grace_ends_at_unix_ms: null,
    grace_reason: null,
    expired_at_unix_ms: null,
    fountain: null,
  };
  let currentAuth: AuthStatusResponse = overrides.authStatus ?? {
    bootstrapped: true,
    authenticated: true,
    actor_id: "admin:operator",
    scope: "admin",
  };
  let sseListener: ((event: EdgeEvent) => void) | null = null;
  let sseStateListener: ((connected: boolean) => void) | null = null;
  const pools = createMockPools();
  const templates: TemplateRecord[] = [
    {
      id: "tpl-gs1-pallet",
      tenant_id: "tenant-local",
      slug: "gs1-pallet",
      name: "GS1 Pallet Label",
      description: "SSCC + GTIN pallet label",
      active_commit_id: "cmt-1",
      status: "ACTIVE",
      created_at: "2026-12-08T08:00:00Z",
      updated_at: "2026-12-08T08:00:00Z",
    },
  ];
  const rules: WatchedFolderRuleRecord[] = [];
  const apiKeys: ApiKeyRecord[] = [];

  const client: EdgeApiClient = {
    getAuthStatus: vi.fn(async () => currentAuth),
    bootstrapAdmin: vi.fn(async (username: string) => {
      currentAuth = {
        bootstrapped: true,
        authenticated: false,
        actor_id: `admin:${username}`,
        scope: null,
      };
    }),
    loginAdmin: vi.fn(async (username: string) => {
      currentAuth = {
        bootstrapped: true,
        authenticated: true,
        actor_id: `admin:${username}`,
        scope: "admin",
      };
      return {
        session_id: "sess-1",
        username,
        expires_at: "2026-12-08T18:00:00Z",
      };
    }),
    logoutAdmin: vi.fn(async () => {
      currentAuth = {
        bootstrapped: true,
        authenticated: false,
        actor_id: null,
        scope: null,
      };
    }),
    listApiKeys: vi.fn(async () => [...apiKeys]),
    createApiKey: vi.fn(async (name, scope) => {
      const record: ApiKeyRecord = {
        id: "key-1",
        name,
        key_prefix: "ztk_test_key",
        scope,
        revoked_at: null,
        expires_at: null,
        last_used_at: null,
        created_at: "2026-12-08T09:00:00Z",
      };
      apiKeys.push(record);
      return { api_key: "ztk_test_created_value", record };
    }),
    createPairingKey: vi.fn(async () => ({
      id: "pair-1",
      pairing_key: "ztk_pair_eyJlZGdlX3VybCI6Imh0dHA6Ly8xMjcuMC4wLjE6NDE3NSJ9",
      node_id: "edge-test01",
      edge_url: "http://127.0.0.1:4175",
      relay_url: null,
      expires_at: "2026-12-08T09:15:00Z",
      expires_at_ms: 1_765_185_300_000,
    })),
    rotateApiKey: vi.fn(async (id) => ({
      api_key: "ztk_rotated_secret",
      record: apiKeys[0] ?? {
        id,
        name: "rotated",
        key_prefix: "ztk_rot",
        scope: "print",
        revoked_at: null,
        expires_at: null,
        last_used_at: null,
        created_at: "2026-12-08T09:00:00Z",
      },
    })),
    revokeApiKey: vi.fn(async () => {}),
    listPools: vi.fn(async () => pools),
    triggerManualFailover: vi.fn(async (_poolId, fromPrinterId, reason) => ({
      from_printer_id: fromPrinterId,
      to_printer_id: "prt-02",
      reason: reason ?? "Manual operator failover",
      at_sequence: 0,
      failover_latency_ms: 42,
    })),
    recoverPrinter: vi.fn(async () => {
      const first = pools[0];
      if (!first) throw new Error("missing pool");
      return first;
    }),
    updatePrinterRfidCalibration: vi.fn(async (poolId, printerId, calibration) => {
      const endpoint = pools
        .find((p) => p.pool.id === poolId)
        ?.endpoints.find((ep) => ep.id === printerId);
      if (!endpoint) throw new Error("missing printer");
      return { ...endpoint, rfid: calibration };
    }),
    listPrinterVoids: vi.fn(async (_poolId: string, printerId: string) =>
      printerId === "prt-01"
        ? [
            {
              seq_no: 42,
              occurred_at: "2026-12-08T09:15:00Z",
              job_id: "job-rfid-7",
              sscc: "006141410000000029",
              attempt: 1,
              reason: "no_read_back",
              intended_epc: "3114257BF400000000000001",
              read_back_epc: null,
            },
          ]
        : [],
    ),
    listTemplates: vi.fn(async () => templates),
    listWatchedFolders: vi.fn(async () => [...rules]),
    previewWatchedFolder: vi.fn(async (req) => ({
      format: req.file_format,
      detected_fields: ["gtin", "lot", "expiry", "qty"],
      sample_rows: [
        { gtin: "03760123456789", lot: "LOT-26A", expiry: "270630", qty: "4" },
      ],
      total_rows: 1,
    })),
    createWatchedFolder: vi.fn(async (input: CreateWatchedFolderInput) => {
      const created: WatchedFolderRuleRecord = {
        id: "wf-1",
        ...input,
        created_at: "2026-12-08T09:00:00Z",
        updated_at: "2026-12-08T09:00:00Z",
      };
      rules.push(created);
      return created;
    }),
    updateWatchedFolder: vi.fn(async (id, input) => ({
      id,
      ...input,
      created_at: "2026-12-08T09:00:00Z",
      updated_at: "2026-12-08T09:05:00Z",
    })),
    deleteWatchedFolder: vi.fn(async () => {}),
    getAssistStatus: vi.fn(
      async () =>
        overrides.assistStatus ?? {
          active: false,
          session_id: null,
          code: null,
          level: null,
          allowed_printer_id: null,
          expires_at: null,
        },
    ),
    startAssistSession: vi.fn(async (level, printerId) => ({
      session_id: "ast-1",
      code: "ZTK-482-910",
      level,
      allowed_printer_id: printerId ?? null,
      allowed_printer_ip: printerId ? "10.20.1.10" : null,
      allowed_printer_port: printerId ? 9100 : null,
      expires_at: new Date(Date.now() + 7_200_000).toISOString(),
    })),
    extendAssistSession: vi.fn(async () => ({
      session_id: "ast-1",
      expires_at: new Date(Date.now() + 10_800_000).toISOString(),
    })),
    killAssistSession: vi.fn(async () => ({
      session_id: "ast-1",
      termination_reason: "kill_switch",
      duration_ms: 15_000,
      resources_read: ["get_logs"],
      ledger_seq_no: 12,
    })),
    verifyLedger: vi.fn(async () => ({
      valid: true,
      total_entries: 11,
      sealed_entries: 1,
      last_seq_no: 11,
      last_entry_hash: "abcd1234",
      last_sealed_seq_no: 10,
    })),
    listStationProfiles: vi.fn(async () => []),
    createStationProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateStationProfile: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteStationProfile: vi.fn(async () => {}),
    listStationProducts: vi.fn(async () => []),
    createStationProduct: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateStationProduct: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteStationProduct: vi.fn(async () => {}),
    listStationWorkOrders: vi.fn(async () => []),
    createStationWorkOrder: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateStationWorkOrder: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteStationWorkOrder: vi.fn(async () => {}),
    listStationOperators: vi.fn(async () => []),
    createStationOperator: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateStationOperator: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteStationOperator: vi.fn(async () => {}),
    listScales: vi.fn(async () => []),
    createScale: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    updateScale: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    deleteScale: vi.fn(async () => {}),
    tareScale: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    zeroScale: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    subscribeEvents: vi.fn((onEvent, onStateChange) => {
      sseListener = onEvent;
      sseStateListener = onStateChange ?? null;
      onStateChange?.(true);
      return () => {
        sseListener = null;
        sseStateListener = null;
      };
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
    getLicense: vi.fn(async () => license),
    uploadZlic: vi.fn(async () => license),
    importDelegation: vi.fn(async () => ({ cert_id: "ldc-test", license })),
    submitFountainFrame: vi.fn(async () => ({
      complete: false,
      recovered: 1,
      needed: 3,
      license,
    })),
    resetFountain: vi.fn(async () => {}),
    exportZdiag: vi.fn(async () => ({
      blob: new Blob(["zdiag"]),
      filename: "flight-recorder.zdiag",
    })),
    previewZfix: vi.fn(async () => {
      throw new Error("not mocked");
    }),
    applyZfix: vi.fn(async () => {
      throw new Error("not mocked");
    }),
  };

  return {
    client,
    emitSse: (event: EdgeEvent) => {
      act(() => {
        sseListener?.(event);
      });
    },
    setSseConnected: (connected: boolean) => {
      act(() => {
        sseStateListener?.(connected);
      });
    },
  };
}

describe("Thermal printhead wear thresholds", () => {
  it("classifies Optical Green (<80%), Industrial Amber (80%), and Safety Red (95%)", () => {
    const nominal = computeWearSummary(39_900_000, 50_000_000);
    expect(nominal.level).toBe("NORMAL");
    expect(nominal.colorHex).toBe("#10B981");

    const amber = computeWearSummary(40_000_000, 50_000_000);
    expect(amber.level).toBe("AMBER");
    expect(amber.colorHex).toBe("#F59E0B");

    const red = computeWearSummary(47_500_000, 50_000_000);
    expect(red.level).toBe("RED");
    expect(red.colorHex).toBe("#EF4444");
  });
});

describe("EdgeCockpitApp (Screen 4)", () => {
  it("supports initial admin bootstrap flow when unbootstrapped", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient({
      authStatus: {
        bootstrapped: false,
        authenticated: false,
        actor_id: null,
        scope: null,
      },
    });

    render(<EdgeCockpitApp apiClient={client} />);

    expect(
      await screen.findByText("Initialize Edge Administrator"),
    ).toBeInTheDocument();

    await user.type(screen.getByLabelText("Password"), "factory-secret-99");
    await user.type(
      screen.getByLabelText("Confirm Password"),
      "factory-secret-99",
    );
    await user.click(screen.getByRole("button", { name: "Create Admin & Sign In" }));

    expect(await screen.findByText("Dock 1")).toBeInTheDocument();
    expect(client.bootstrapAdmin).toHaveBeenCalledWith("admin", "factory-secret-99");
    expect(client.loginAdmin).toHaveBeenCalledWith("admin", "factory-secret-99");
  });

  it("updates printer failover state and printhead wear bars live via SSE without reload", async () => {
    const { client, emitSse } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    expect(await screen.findByText("Dock 1")).toBeInTheDocument();
    expect(screen.getByTestId("vision-grade-prt-01")).toHaveTextContent(
      "Vision Grade A",
    );

    // Emit live Ribbon Out fault + failover event
    emitSse({
      type: "printer_faulted",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      reason: "Ribbon Out",
    });
    emitSse({
      type: "failover_triggered",
      pool_id: "pool-dock-1",
      record: {
        from_printer_id: "prt-01",
        to_printer_id: "prt-02",
        reason: "Ribbon Out",
        at_sequence: 1421,
        failover_latency_ms: 88,
      },
    });

    const banner = await screen.findByTestId("failover-transition-banner");
    expect(banner).toHaveTextContent("Printer 01");
    expect(banner).toHaveTextContent("Ribbon Out");
    expect(banner).toHaveTextContent("redirected to Printer 02 (Standby Active)");

    // Emit live odometer_updated crossing Amber (82%) then Red (96%)
    emitSse({
      type: "odometer_updated",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      head_odometer_mm: 41_000_000,
      total_um: 41_000_000_000,
      head_limit_mm: 50_000_000,
    });

    await waitFor(() => {
      const wearBars = screen.getAllByTestId("wear-bar");
      expect(wearBars[0]).toHaveAttribute("data-wear-level", "AMBER");
    });

    emitSse({
      type: "odometer_updated",
      pool_id: "pool-dock-1",
      printer_id: "prt-01",
      head_odometer_mm: 48_000_000,
      total_um: 48_000_000_000,
      head_limit_mm: 50_000_000,
    });

    await waitFor(() => {
      const wearBars = screen.getAllByTestId("wear-bar");
      expect(wearBars[0]).toHaveAttribute("data-wear-level", "RED");
    });
  });

  it("opens a zetik-assist Level 2 session, displays the Industrial Amber banner, and severs via Kill Switch", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    expect(screen.queryByTestId("assist-active-banner")).not.toBeInTheDocument();

    await user.click(screen.getByTestId("open-assist-modal-btn"));
    await user.click(screen.getByLabelText(/Level 2 — Sandbox/i));
    await user.click(
      screen.getByRole("button", { name: "Generate ZTK Code & Open Session" }),
    );

    const activeBanner = await screen.findByTestId("assist-active-banner");
    expect(activeBanner).toBeInTheDocument();
    expect(screen.getByTestId("assist-banner-code")).toHaveTextContent("ZTK-482-910");
    expect(screen.getByTestId("assist-banner-level")).toHaveTextContent(
      "Level 2 Sandbox + Printer IP (Printer 01 · 10.20.1.10:9100)",
    );

    await user.click(screen.getByTestId("assist-kill-switch"));

    await waitFor(() => {
      expect(screen.queryByTestId("assist-active-banner")).not.toBeInTheDocument();
    });
    expect(client.killAssistSession).toHaveBeenCalledTimes(1);
  });

  it("drops a sample CSV in the Watched Folder visual mapper, maps fields, and persists the rule", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    await user.click(screen.getByTestId("tab-watched-folders"));

    const fileInput = screen.getByTestId("sample-file-input") as HTMLInputElement;
    const csvFile = new File(
      ["gtin,lot,expiry,qty\n03760123456789,LOT-26A,270630,4\n"],
      "sap-export.csv",
      { type: "text/csv" },
    );
    // jsdom File.text() polyfill safety
    Object.defineProperty(csvFile, "text", {
      value: async () => "gtin,lot,expiry,qty\n03760123456789,LOT-26A,270630,4\n",
    });

    fireEvent.change(fileInput, { target: { files: [csvFile] } });

    expect(
      await screen.findByText(/Detected Fields \(4\)/),
    ).toBeInTheDocument();

    await user.type(screen.getByLabelText("Rule Name"), "SAP Shipping Drops");
    await user.click(
      screen.getByRole("button", { name: /Save & Activate Watched Folder Rule/i }),
    );

    expect(
      await screen.findByText(
        /Saved and activated Watched Folder rule "SAP Shipping Drops"/,
      ),
    ).toBeInTheDocument();
    expect(client.createWatchedFolder).toHaveBeenCalledWith(
      expect.objectContaining({
        name: "SAP Shipping Drops",
        file_format: "CSV",
        field_mapping: expect.objectContaining({
          mappings: expect.objectContaining({
            gtin: "gtin",
            lot: "lot",
            expiry: "expiry",
          }),
        }),
      }),
    );
  });

  it("keeps the cockpit usable under an Expired license and opens the Air-Gap tab", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient({
      license: {
        status: "expired",
        enterprise_features_locked: true,
        edition: "enterprise",
        license_id: "lic-expired",
        tenant_id: "tenant-e2e",
        max_sites: 5,
        hardware_fingerprint: "NODE-TEST-0000-0000",
        hardware_fingerprint_qr_svg: null,
        expires_at_unix_ms: 0,
        grace_ends_at_unix_ms: null,
        grace_reason: null,
        expired_at_unix_ms: 0,
        fountain: null,
      },
    });
    render(<EdgeCockpitApp apiClient={client} />);

    expect(await screen.findByTestId("license-expired-banner")).toHaveTextContent(
      "Printing continues",
    );
    expect(screen.getByText("Dock 1")).toBeInTheDocument();

    await user.click(screen.getByTestId("tab-air-gap"));
    expect(await screen.findByTestId("license-status")).toHaveTextContent("EXPIRED");
    expect(screen.getByTestId("hardware-fingerprint")).toHaveTextContent(
      "NODE-TEST-0000-0000",
    );
  });

  it("creates a scoped API key and displays its one-time plaintext secret", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    await user.click(screen.getByTestId("tab-api-keys"));

    await user.type(screen.getByLabelText("Key Name"), "erp-dock-1");
    await user.click(screen.getByRole("button", { name: "Create API Key" }));

    const secretBanner = await screen.findByTestId("issued-api-key-banner");
    expect(secretBanner).toHaveTextContent("ztk_test_created_value");
    expect(client.createApiKey).toHaveBeenCalledWith("erp-dock-1", "print");
  });

  it("generates a 1-click single-use pairing key for Odoo connectors", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    await user.click(screen.getByTestId("tab-api-keys"));

    await user.click(screen.getByTestId("generate-pairing-key-btn"));

    const pairingBanner = await screen.findByTestId("issued-pairing-key-banner");
    expect(pairingBanner).toHaveTextContent(
      "ztk_pair_eyJlZGdlX3VybCI6Imh0dHA6Ly8xMjcuMC4wLjE6NDE3NSJ9",
    );
    expect(pairingBanner).toHaveTextContent("Zetik Print → Configuration → Edge Nodes");
    expect(client.createPairingKey).toHaveBeenCalledWith("odoo-connector");
  });

  it("rejects an invalid RFID calibration before calling the edge", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    await user.click(screen.getByTestId("rfid-toggle-prt-01"));

    const attempts = screen.getByLabelText("Max Attempts", { selector: "#rfid-prt-01-max-attempts" });
    await user.clear(attempts);
    await user.type(attempts, "11");
    await user.click(screen.getByTestId("rfid-save-prt-01"));
    expect(await screen.findByTestId("rfid-error-prt-01")).toHaveTextContent(
      "Max attempts must be between 1 and 10.",
    );

    await user.clear(attempts);
    await user.type(attempts, "4");
    const position = screen.getByLabelText("Encode Position", {
      selector: "#rfid-prt-01-encode-position",
    });
    await user.type(position, "X10");
    await user.click(screen.getByTestId("rfid-save-prt-01"));
    expect(await screen.findByTestId("rfid-error-prt-01")).toHaveTextContent(
      "Encode position must be F or B",
    );
    expect(client.updatePrinterRfidCalibration).not.toHaveBeenCalled();
  });

  it("saves the RFID calibration and lists the printer VOID log", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    render(<EdgeCockpitApp apiClient={client} />);

    await screen.findByText("Dock 1");
    expect(screen.getByTestId("rfid-capable-prt-01")).toHaveTextContent("No RFID");
    await user.click(screen.getByTestId("rfid-toggle-prt-01"));

    const panel = screen.getByTestId("rfid-panel-prt-01");
    await user.click(
      screen.getByLabelText("RFID-capable (eligible as RFID backup)", {
        selector: "input",
      }),
    );
    const field = (id: string) => panel.querySelector<HTMLInputElement>(`#rfid-prt-01-${id}`);
    const attempts = field("max-attempts");
    const voidLength = field("void-length");
    const power = field("write-power");
    const position = field("encode-position");
    const maxVoids = field("max-voids");
    if (!attempts || !voidLength || !power || !position || !maxVoids) {
      throw new Error("missing calibration field");
    }
    await user.clear(attempts);
    await user.type(attempts, "5");
    await user.type(voidLength, "120");
    await user.type(power, "25");
    await user.type(position, "b30");
    await user.clear(maxVoids);
    await user.type(maxVoids, "2");
    await user.click(screen.getByTestId("rfid-save-prt-01"));

    expect(await screen.findByTestId("rfid-saved-prt-01")).toHaveTextContent(
      "RFID calibration saved.",
    );
    expect(client.updatePrinterRfidCalibration).toHaveBeenCalledWith("pool-dock-1", "prt-01", {
      rfid_capable: true,
      max_attempts: 5,
      void_length_dots: 120,
      write_power: 25,
      encode_position: "B30",
      max_consecutive_voids: 2,
    });
    expect(screen.getByTestId("rfid-capable-prt-01")).toHaveTextContent("RFID-capable");

    const log = await screen.findByTestId("rfid-voids-prt-01");
    const row = within(log).getByTestId("rfid-void-row-42");
    expect(row).toHaveTextContent("2026-12-08T09:15:00Z");
    expect(row).toHaveTextContent("job-rfid-7");
    expect(row).toHaveTextContent("006141410000000029");
    expect(row).toHaveTextContent("no_read_back");
    expect(client.listPrinterVoids).toHaveBeenCalledWith("pool-dock-1", "prt-01");
  });

  it("displays paused RFID jobs on Fleet Pools and resumes them on operator action (Issue #91)", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient({
      authStatus: {
        bootstrapped: true,
        authenticated: true,
        actor_id: "admin:root",
        scope: "admin",
      },
    });
    let pausedJobs = [
      {
        job_id: "job-rfid-paused-91",
        pool_id: "pool-dock-1",
        printer_id: "prt-01",
        paused_sequence: 2,
        total_labels: 6,
        confirmed_count: 2,
        remaining_labels: 4,
        void_count: 3,
        consecutive_voids: 3,
        next_sscc: "006141410000000036",
        pause_reason: "RFID label 2 voided 3 times in a row; no RFID-capable backup printer is online",
        paused_at: "2026-12-16T08:00:00Z",
        updated_at: "2026-12-16T08:00:00Z",
      },
    ];
    client.listPausedRfidJobs = vi.fn(async () => [...pausedJobs]);
    client.resumePausedRfidJob = vi.fn(async (jobId: string) => {
      pausedJobs = pausedJobs.filter((j) => j.job_id !== jobId);
      return {
        job_id: jobId,
        status: "COMPLETED",
        deduplicated: false,
        total_labels: 6,
        void_count: 3,
        printed_by_printer: { "prt-01": 9 },
        failovers: [],
        wear_alerts: [],
        ledger_ref: "sha512:resumed91",
      };
    });

    render(<EdgeCockpitApp apiClient={client} />);

    const card = await screen.findByTestId("edge-paused-rfid-jobs");
    expect(card).toHaveTextContent("job-rfid-paused-91");
    expect(card).toHaveTextContent("2/6 verified");
    expect(card).toHaveTextContent("006141410000000036");

    await user.click(screen.getByTestId("edge-rfid-resume-btn-job-rfid-paused-91"));
    expect(client.resumePausedRfidJob).toHaveBeenCalledWith("job-rfid-paused-91");
    await waitFor(() => {
      expect(screen.queryByTestId("edge-paused-rfid-jobs")).not.toBeInTheDocument();
    });
  });
});
