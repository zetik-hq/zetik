import "@testing-library/jest-dom/vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { StationApp } from "./App.js";
import type {
  PausedRfidJobSummary,
  RfidFailoverEvent,
  RfidPausedEvent,
  RfidResumedEvent,
  RfidReconciliationRequiredEvent,
  RfidReconciliationResolvedEvent,
  RfidVoidedEvent,
  StationApiClient,
  StationProductRecord,
  StationSseHandlers,
  StationStateSnapshot,
  StationWorkOrderView,
} from "./api.js";

const SAMPLE_PRODUCT: StationProductRecord = {
  id: "prod-salmon-250",
  sku: "SALMON-250G",
  gtin: "03760123456789",
  name: "Atlantic Salmon Fillet 250g",
  min_target_mg: 240_000,
  max_target_mg: 265_000,
  photo_mime: "image/png",
  photo_url: "/api/v1/stations/assets/prod-salmon-250",
  metadata: {},
  created_at: "2026-12-08T10:00:00Z",
  updated_at: "2026-12-08T10:00:00Z",
};

const SAMPLE_WORK_ORDER: StationWorkOrderView = {
  id: "wo-1001",
  of_number: "OF-2026-1001",
  product_id: SAMPLE_PRODUCT.id,
  locked_lot: "LOT-26-441A",
  target_quantity: 50,
  printed_quantity: 12,
  status: "ACTIVE",
  metadata: {},
  created_at: "2026-12-08T10:00:00Z",
  updated_at: "2026-12-08T10:00:00Z",
  product: SAMPLE_PRODUCT,
};

function createMockClient() {
  let sseHandlers: StationSseHandlers | null = null;
  let currentState: StationStateSnapshot = {
    station_id: "station-line-1",
    station_name: "Packaging Line 1",
    template_id: "tpl-salmon",
    pool_id: "pool-line-1",
    scale_id: null,
    active_operator: null,
    active_work_order: null,
    auto_print_enabled: false,
    match_verify_locked: false,
    last_job_id: null,
    updated_at: "2026-12-08T10:00:00Z",
  };

  const client: StationApiClient = {
    listKiosks: vi.fn(async () => [
      {
        id: "station-line-1",
        name: "Packaging Line 1",
        template_id: "tpl-salmon",
        pool_id: "pool-line-1",
        scale_id: null,
      },
    ]),
    getProfile: vi.fn(async () => ({
      id: "station-line-1",
      name: "Packaging Line 1",
      template_id: "tpl-salmon",
      pool_id: "pool-line-1",
      scale_id: null,
      auto_print_config: {},
      match_verify_config: {},
      allow_remote_tare_zero: false,
      reprint_reasons: ["DAMAGED_LABEL", "ROLL_CHANGE", "PRINT_DEFECT", "PEEL_ERROR", "OTHER"],
      max_reprints_per_job: null,
      visible_fields: [],
      created_at: "2026-12-08T10:00:00Z",
      updated_at: "2026-12-08T10:00:00Z",
    })),
    getState: vi.fn(async () => {
      throw new Error("Unauthorized");
    }),
    login: vi.fn(async (_stationId, creds) => {
      if (creds.badge === "RFID-ALICE-001" || creds.pin === "2580") {
        currentState = {
          ...currentState,
          active_operator: {
            id: "op-alice",
            display_name: "Alice Martin",
            role: "OPERATOR",
          },
          active_work_order: SAMPLE_WORK_ORDER,
        };
        return currentState;
      }
      throw new Error("invalid badge or PIN");
    }),
    logout: vi.fn(async () => {
      currentState = { ...currentState, active_operator: null };
      return currentState;
    }),
    listWorkOrders: vi.fn(async () => [SAMPLE_WORK_ORDER]),
    listProducts: vi.fn(async () => [SAMPLE_PRODUCT]),
    selectWorkOrder: vi.fn(async (_stationId, selector) => {
      if (
        selector.of_number === "OF-2026-1001" ||
        selector.product_id === SAMPLE_PRODUCT.id ||
        selector.work_order_id === SAMPLE_WORK_ORDER.id
      ) {
        currentState = { ...currentState, active_work_order: SAMPLE_WORK_ORDER };
        return currentState;
      }
      throw new Error("matching work order not found");
    }),
    renderPreview: vi.fn(async () => ({
      template_commit_id: "commit-salmon-v1",
      dpi: 203,
      width_px: 800,
      height_px: 400,
      png_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC",
      diagnostics: [],
    })),
    printManual: vi.fn(async (_stationId, payload) => {
      currentState = {
        ...currentState,
        last_job_id: "job_0001",
        active_work_order: currentState.active_work_order
          ? {
              ...currentState.active_work_order,
              printed_quantity:
                currentState.active_work_order.printed_quantity + payload.quantity,
            }
          : null,
      };
      return {
        job_id: "job_0001",
        status: "COMPLETED",
        deduplicated: false,
        total_labels: payload.quantity,
        ledger_ref: "seq:42",
      };
    }),
    listRecentJobs: vi.fn(async () => []),
    reprintJob: vi.fn(async () => {
      throw new Error("not used in core test");
    }),
    decideRfidReconciliation: vi.fn(async (decisionId, decision) => ({
      decision_id: decisionId,
      decision,
      actor_id: "apikey:station-line-1",
    })),
    listPausedRfidJobs: vi.fn(async (): Promise<PausedRfidJobSummary[]> => []),
    resumePausedRfidJob: vi.fn(async (jobId: string) => ({
      job_id: jobId,
      status: "COMPLETED",
      deduplicated: false,
      total_labels: 6,
      void_count: 3,
      ledger_ref: "sha512:resumed91",
    })),
    subscribeEvents: vi.fn((handlers) => {
      sseHandlers = handlers;
      handlers.onConnectionChange(true);
      return () => {
        sseHandlers = null;
      };
    }),
  };

  return {
    client,
    emitConnectionChange: (connected: boolean) => sseHandlers?.onConnectionChange(connected),
    emitRfidVoided: (event: RfidVoidedEvent) => sseHandlers?.onRfidVoided?.(event),
    emitRfidFailover: (event: RfidFailoverEvent) => sseHandlers?.onRfidFailover?.(event),
    emitRfidPaused: (event: RfidPausedEvent) => sseHandlers?.onRfidPaused?.(event),
    emitRfidResumed: (event: RfidResumedEvent) => sseHandlers?.onRfidResumed?.(event),
    emitRfidReconciliationRequired: (event: RfidReconciliationRequiredEvent) =>
      sseHandlers?.onRfidReconciliationRequired?.(event),
    emitRfidReconciliationResolved: (event: RfidReconciliationResolvedEvent) =>
      sseHandlers?.onRfidReconciliationResolved?.(event),
  };
}

describe("Zetik Station kiosk (Issue #68)", () => {
  it("authenticates by gloved PIN keypad, displays OF + reference photo + thermal preview, prints, and warns on SSE disconnect", async () => {
    const user = userEvent.setup();
    const { client, emitConnectionChange } = createMockClient();

    render(<StationApp apiClient={client} />);

    // Wait for kiosk login screen with Tier 2 badge
    expect(await screen.findByText("Packaging Line 1")).toBeInTheDocument();
    expect(screen.getByTestId("station-tier2-badge")).toBeInTheDocument();

    // Tap gloved PIN keypad: 2-5-8-0 then Validate
    await user.click(screen.getByRole("button", { name: "2" }));
    await user.click(screen.getByRole("button", { name: "5" }));
    await user.click(screen.getByRole("button", { name: "8" }));
    await user.click(screen.getByRole("button", { name: "0" }));
    await user.click(screen.getByRole("button", { name: /Sign In|Connexion/i }));

    // Operator signed in, active OF, locked lot, local reference photo, and monochrome thermal preview visible
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();
    expect(screen.getByText("OF-2026-1001")).toBeInTheDocument();
    expect(screen.getByText("LOT-26-441A")).toBeInTheDocument();

    const refPhoto = screen.getByAltText("Atlantic Salmon Fillet 250g") as HTMLImageElement;
    expect(refPhoto.src).toContain("/api/v1/stations/assets/prod-salmon-250");

    await waitFor(() => {
      const preview = screen.getByAltText(/Thermal label preview/i) as HTMLImageElement;
      expect(preview.src).toContain("data:image/png;base64,");
    });

    // Tap giant Thermal Orange IMPRIMER button
    const printBtn = screen.getByRole("button", { name: /IMPRIMER/i });
    expect(printBtn.className).toContain("station-btn-primary");
    await user.click(printBtn);

    expect(client.printManual).toHaveBeenCalledWith("station-line-1", { quantity: 1 });
    expect(await screen.findByText(/job_0001/i)).toBeInTheDocument();

    // Simulate SSE disconnect -> Safety Red disconnected-edge warning banner appears
    act(() => {
      emitConnectionChange(false);
    });
    expect(
      await screen.findByRole("alert"),
    ).toHaveTextContent(/Disconnected from Zetik Edge/i);

    // Reconnect clears banner
    act(() => {
      emitConnectionChange(true);
    });
    await waitFor(() => {
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });
  });

  it("supports 1-second badge scan sign-in and visual product / OF switcher", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");

    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    // Open OF / Product visual picker and tap product card
    await user.click(screen.getByRole("button", { name: /Change OF \/ Product/i }));
    const productCard = await screen.findByRole("button", {
      name: /SALMON-250G/i,
    });
    await user.click(productCard);

    expect(client.selectWorkOrder).toHaveBeenCalledWith("station-line-1", {
      product_id: "prod-salmon-250",
    });
  });

  it("re-fetches station state on SSE reconnect to recover missed locks or Work Order changes", async () => {
    const user = userEvent.setup();
    const { client, emitConnectionChange } = createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const freshSnapshot: StationStateSnapshot = {
      station_id: "station-line-1",
      station_name: "Packaging Line 1",
      template_id: "tpl-salmon",
      pool_id: "pool-line-1",
      scale_id: null,
      active_operator: {
        id: "op-alice",
        display_name: "Alice Martin",
        role: "OPERATOR",
      },
      active_work_order: {
        ...SAMPLE_WORK_ORDER,
        of_number: "OF-2026-9999",
        locked_lot: "LOT-RECOVERED",
      },
      auto_print_enabled: false,
      match_verify_locked: false,
      last_job_id: "job_missed_1",
      visible_fields: [],
      updated_at: "2026-12-08T10:05:00Z",
    };
    vi.mocked(client.getState).mockResolvedValueOnce(freshSnapshot);
    const callsBeforeDisconnect = vi.mocked(client.getState).mock.calls.length;

    act(() => {
      emitConnectionChange(false);
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(/Disconnected from Zetik Edge/i);

    act(() => {
      emitConnectionChange(true);
    });

    await waitFor(() => {
      expect(vi.mocked(client.getState).mock.calls.length).toBe(callsBeforeDisconnect + 1);
    });
    expect(await screen.findByText("OF-2026-9999")).toBeInTheDocument();
    expect(screen.getByText("LOT-RECOVERED")).toBeInTheDocument();
  });

  it("renders gloved inputs only for operator-editable visible_fields and sends them on print", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();

    vi.mocked(client.login).mockResolvedValueOnce({
      station_id: "station-line-1",
      station_name: "Packaging Line 1",
      template_id: "tpl-salmon",
      pool_id: "pool-line-1",
      scale_id: null,
      active_operator: {
        id: "op-alice",
        display_name: "Alice Martin",
        role: "OPERATOR",
      },
      active_work_order: SAMPLE_WORK_ORDER,
      auto_print_enabled: false,
      match_verify_locked: false,
      last_job_id: null,
      visible_fields: ["weight", "tare", "sku", "gtin", "photo", "batch_note", "best_before"],
      updated_at: "2026-12-08T10:00:00Z",
    });

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const batchInput = await screen.findByLabelText("batch_note");
    const bestBeforeInput = screen.getByLabelText("best_before");
    expect(batchInput.className).toContain("min-h-[64px]");
    expect(bestBeforeInput.className).toContain("min-h-[64px]");

    // Read-only/automatic fields and unlisted fields must NOT be rendered as inputs
    expect(screen.queryByLabelText("weight")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("tare")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("sku")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("gtin")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("photo")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("secret_internal")).not.toBeInTheDocument();

    await user.type(batchInput, "LINE-A-SHIFT-2");
    await user.type(bestBeforeInput, "2027-06-30");

    await user.click(screen.getByRole("button", { name: /IMPRIMER/i }));

    expect(client.printManual).toHaveBeenCalledWith("station-line-1", {
      quantity: 1,
      variables: {
        batch_note: "LINE-A-SHIFT-2",
        best_before: "2027-06-30",
      },
    });
  });

  it("shows the per-job RFID VOID counter in a Safety Red banner and clears it on a clean job (Issue #80)", async () => {
    const user = userEvent.setup();
    const { client, emitRfidVoided } = createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const voided = (overrides: Partial<RfidVoidedEvent>): RfidVoidedEvent => ({
      type: "rfid_voided",
      job_id: "job_0002",
      pool_id: "pool-line-1",
      sequence: 1,
      sscc: "006141410000000029",
      attempt: 1,
      reason: "no_read_back",
      intended_epc: "3154257BF400000002000000",
      void_count: 1,
      ...overrides,
    });

    // A VOID on another pool's printer is not this station's concern.
    act(() => {
      emitRfidVoided(voided({ pool_id: "pool-other" }));
    });
    expect(screen.queryByTestId("rfid-void-banner")).not.toBeInTheDocument();

    // The edge streams each VOID while the job prints, then reports the total.
    vi.mocked(client.printManual).mockImplementationOnce(async () => {
      emitRfidVoided(voided({ void_count: 1 }));
      emitRfidVoided(voided({ void_count: 2, attempt: 2 }));
      return {
        job_id: "job_0002",
        status: "COMPLETED",
        deduplicated: false,
        total_labels: 1,
        void_count: 2,
        ledger_ref: "seq:43",
      };
    });
    await user.click(screen.getByRole("button", { name: /IMPRIMER/i }));

    const banner = await screen.findByTestId("rfid-void-banner");
    expect(banner).toHaveAttribute("role", "alert");
    expect(banner.className).toContain("bg-[#EF4444]");
    expect(banner).toHaveTextContent("job_0002");
    expect(banner).toHaveTextContent("006141410000000029");
    expect(screen.getByTestId("rfid-void-counter")).toHaveTextContent("VOID 2");

    // The next job prints every tag on the first try: the banner clears.
    await user.click(screen.getByRole("button", { name: /IMPRIMER/i }));
    await waitFor(() => {
      expect(screen.queryByTestId("rfid-void-banner")).not.toBeInTheDocument();
    });
  });

  it("shows a Safety Red banner when an RFID job fails over to a backup printer (Issue #82)", async () => {
    const user = userEvent.setup();
    const { client, emitRfidFailover } = createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const failover = (pool_id: string): RfidFailoverEvent => ({
      type: "rfid_failover",
      job_id: "job_0003",
      pool_id,
      sscc: "006141410000000036",
      consecutive_voids: 3,
      record: {
        from_printer_id: "printer-primary",
        to_printer_id: "printer-backup",
        reason: "rfid_consecutive_voids",
        at_sequence: 1,
      },
    });

    act(() => {
      emitRfidFailover(failover("pool-other"));
    });
    expect(screen.queryByTestId("rfid-failover-banner")).not.toBeInTheDocument();

    act(() => {
      emitRfidFailover(failover("pool-line-1"));
    });
    const banner = await screen.findByTestId("rfid-failover-banner");
    expect(banner).toHaveAttribute("role", "alert");
    expect(banner.className).toContain("bg-[#EF4444]");
    expect(banner).toHaveTextContent("job_0003");
    expect(banner).toHaveTextContent("printer-primary");
    expect(banner).toHaveTextContent("printer-backup");
    expect(banner).toHaveTextContent("3 dead chips in a row");
  });

  it("shows a Safety Red banner when an RFID job pauses with no RFID backup (Issue #82)", async () => {
    const user = userEvent.setup();
    const { client, emitRfidPaused } = createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const paused: RfidPausedEvent = {
      type: "rfid_paused",
      job_id: "job_0004",
      pool_id: "pool-line-1",
      printer_id: "printer-primary",
      sequence: 0,
      sscc: "006141410000000029",
      consecutive_voids: 3,
    };
    act(() => {
      emitRfidPaused(paused);
    });

    const banner = await screen.findByTestId("rfid-paused-banner");
    expect(banner).toHaveAttribute("role", "alert");
    expect(banner.className).toContain("bg-[#EF4444]");
    expect(banner).toHaveTextContent("RFID JOB PAUSED");
    expect(banner).toHaveTextContent("job_0004");
    expect(banner).toHaveTextContent("006141410000000029");

    // Clicking Resume dispatches POST /api/v1/jobs/{job_id}/resume and clears the banner (Issue #91).
    await user.click(screen.getByTestId("rfid-resume-btn"));
    expect(client.resumePausedRfidJob).toHaveBeenCalledWith("job_0004");
    await waitFor(() => {
      expect(screen.queryByTestId("rfid-paused-banner")).not.toBeInTheDocument();
    });
  });

  it("loads persisted paused RFID jobs on login and surfaces resume errors cleanly (Issue #91)", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    const pausedJob: PausedRfidJobSummary = {
      job_id: "job_paused_91",
      pool_id: "pool-line-1",
      printer_id: "printer-primary",
      paused_sequence: 2,
      total_labels: 6,
      confirmed_count: 2,
      remaining_labels: 4,
      void_count: 3,
      consecutive_voids: 3,
      next_sscc: "006141410000000036",
      pause_reason: "RFID label 2 voided 3 times in a row",
      paused_at: "2026-12-16T08:00:00Z",
      updated_at: "2026-12-16T08:00:00Z",
    };
    if (!client.listPausedRfidJobs || !client.resumePausedRfidJob) {
      throw new Error("missing paused RFID mock methods");
    }
    vi.mocked(client.listPausedRfidJobs).mockResolvedValueOnce([pausedJob]).mockResolvedValueOnce([]);
    vi.mocked(client.resumePausedRfidJob).mockRejectedValueOnce(
      new Error("no RFID-capable printer is online in pool `pool-line-1`"),
    );

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const banner = await screen.findByTestId("rfid-paused-banner");
    expect(banner).toHaveTextContent("job_paused_91");
    expect(banner).toHaveTextContent("2/6 verified");
    expect(banner).toHaveTextContent("006141410000000036");

    await user.click(screen.getByTestId("rfid-resume-btn"));
    expect(await screen.findByTestId("rfid-resume-error")).toHaveTextContent(
      "no RFID-capable printer is online",
    );

    // Retry succeeds and clears the paused banner.
    await user.click(screen.getByTestId("rfid-resume-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("rfid-paused-banner")).not.toBeInTheDocument();
    });
  });

  it("prompts the operator to confirm or void an unexplained lost RFID read-back (Issue #83)", async () => {
    const user = userEvent.setup();
    const { client, emitRfidReconciliationRequired, emitRfidReconciliationResolved } =
      createMockClient();

    render(<StationApp apiClient={client} />);
    const badgeInput = await screen.findByLabelText(/Badge scan/i);
    await user.type(badgeInput, "RFID-ALICE-001{Enter}");
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    const required = (
      overrides: Partial<RfidReconciliationRequiredEvent>,
    ): RfidReconciliationRequiredEvent => ({
      type: "rfid_reconciliation_required",
      decision_id: "rfd-1",
      job_id: "job_0003",
      pool_id: "pool-line-1",
      printer_id: "zt411-a",
      sequence: 4,
      sscc: "006141410000000043",
      intended_epc: "3154257BF400000004000000",
      expected: { valid: 3, void: 0 },
      observed: { valid: 4, void: 1 },
      ...overrides,
    });

    // A decision on another pool's printer is not this station's concern.
    act(() => {
      emitRfidReconciliationRequired(required({ pool_id: "pool-other" }));
    });
    expect(screen.queryByTestId("rfid-decision-prompt")).not.toBeInTheDocument();

    act(() => {
      emitRfidReconciliationRequired(required({}));
    });
    const prompt = await screen.findByTestId("rfid-decision-prompt");
    expect(prompt).toHaveAttribute("role", "alertdialog");
    expect(prompt).toHaveTextContent("job_0003");
    expect(prompt).toHaveTextContent("006141410000000043");
    expect(prompt).toHaveTextContent("3154257BF400000004000000");

    await user.click(screen.getByRole("button", { name: /Void the label/i }));
    expect(client.decideRfidReconciliation).toHaveBeenCalledWith("rfd-1", "void");

    // The edge confirms the recorded choice: the prompt closes.
    act(() => {
      emitRfidReconciliationResolved({
        type: "rfid_reconciliation_resolved",
        decision_id: "rfd-1",
        job_id: "job_0003",
        pool_id: "pool-line-1",
        decision: "void",
        actor_id: "apikey:station-line-1",
      });
    });
    await waitFor(() => {
      expect(screen.queryByTestId("rfid-decision-prompt")).not.toBeInTheDocument();
    });
  });
});

describe("Zetik Station optical node activation (Issue #151)", () => {
  it("opens the activation panel from the sign-in screen and activates from pasted frames", async () => {
    const user = userEvent.setup();
    const { client } = createMockClient();
    const community = {
      status: "community" as const,
      license_id: null,
      hardware_fingerprint: "NODE-STATION-0001",
      fountain: null,
    };
    const answers = [
      { complete: false, recovered: 1, needed: 2, license: community },
      {
        complete: true,
        recovered: 2,
        needed: 2,
        license: { ...community, status: "valid" as const, license_id: "lic-station" },
      },
    ];
    client.getLicense = vi.fn(async () => community);
    client.submitLicenseFrame = vi.fn(async (frame: string) => {
      const next = answers.shift();
      if (!next) throw new Error(`unexpected frame ${frame}`);
      return next;
    });

    render(<StationApp apiClient={client} />);
    await user.click(await screen.findByRole("button", { name: /Activate node license/i }));

    expect(await screen.findByTestId("station-node-fingerprint")).toHaveTextContent(
      "NODE-STATION-0001",
    );
    await user.click(screen.getByTestId("station-fountain-paste"));
    await user.paste("ZTKF1:00000001:1/2:10:AAA\nZTKF1:00000001:2/2:10:BBB");
    await user.click(screen.getByRole("button", { name: /Submit frames/i }));

    expect(await screen.findByText(/Node activated: license lic-station/)).toBeInTheDocument();
    expect(client.submitLicenseFrame).toHaveBeenCalledTimes(2);
  });

  it("hides the activation entry point when the client cannot post frames", async () => {
    const { client } = createMockClient();
    render(<StationApp apiClient={client} />);
    expect(await screen.findByText("Packaging Line 1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Activate node license/i })).toBeNull();
  });
});
