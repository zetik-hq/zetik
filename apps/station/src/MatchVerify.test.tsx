import "@testing-library/jest-dom/vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { StationApp } from "./App.js";
import type {
  MatchVerifyLockInfo,
  MatchVerifyLockedEvent,
  MatchVerifyUnlockResponse,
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

function createMatchVerifyMockClient() {
  let sseHandlers: StationSseHandlers | null = null;
  const defaultMatchVerify = {
    pre_print_enabled: true,
    post_print_enabled: true,
    pre_print_verified: false,
    post_print_pending: false,
    post_print_job_id: null,
    locked: false,
    lock_info: null,
  };
  let currentState: StationStateSnapshot = {
    station_id: "station-mv-1",
    station_name: "Line 1 Match & Verify",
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
    match_verify: defaultMatchVerify,
    last_job_id: null,
    updated_at: "2026-12-08T10:00:00Z",
  };

  const client: StationApiClient = {
    listKiosks: vi.fn(async () => [
      {
        id: "station-mv-1",
        name: "Line 1 Match & Verify",
        template_id: "tpl-salmon",
        pool_id: "pool-line-1",
        scale_id: null,
      },
    ]),
    getProfile: vi.fn(async () => ({
      id: "station-mv-1",
      name: "Line 1 Match & Verify",
      template_id: "tpl-salmon",
      pool_id: "pool-line-1",
      scale_id: null,
      auto_print_config: {},
      match_verify_config: {},
      allow_remote_tare_zero: false,
      reprint_reasons: ["Damaged label"],
      max_reprints_per_job: 3,
      visible_fields: [],
      created_at: "2026-12-08T10:00:00Z",
      updated_at: "2026-12-08T10:00:00Z",
    })),
    getState: vi.fn(async () => currentState),
    login: vi.fn(async () => currentState),
    logout: vi.fn(async () => ({ ...currentState, active_operator: null })),
    listWorkOrders: vi.fn(async () => [SAMPLE_WORK_ORDER]),
    listProducts: vi.fn(async () => [SAMPLE_PRODUCT]),
    selectWorkOrder: vi.fn(async () => currentState),
    renderPreview: vi.fn(async () => ({
      template_commit_id: "commit-salmon-v1",
      dpi: 203,
      width_px: 800,
      height_px: 400,
      png_base64:
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC",
      diagnostics: [],
    })),
    printManual: vi.fn(async () => ({
      job_id: "job_mv_01",
      status: "COMPLETED",
      deduplicated: false,
      total_labels: 1,
      ledger_ref: "seq:99",
    })),
    listRecentJobs: vi.fn(async () => []),
    reprintJob: vi.fn(async () => ({
      job_id: "job_mv_reprint_01",
      original_job_id: "job_mv_01",
      status: "COMPLETED",
      deduplicated: false,
      total_labels: 1,
      reprint_count: 1,
      max_reprints_per_job: 3,
      reprint_reason: "Damaged label",
      reprint_operator: "Alice Martin",
      ledger_ref: "seq:100",
    })),
    verifyMatchScan: vi.fn(async (_stationId: string, { payload }: { payload: string }) => {
      if (payload === "(01)03760123456789(10)LOT-26-441A") {
        currentState = {
          ...currentState,
          match_verify: {
            ...(currentState.match_verify ?? defaultMatchVerify),
            pre_print_verified: true,
          },
        };
        return {
          matched: true,
          locked: false,
          phase: "PRE_PRINT" as const,
          expected: "(01)03760123456789(10)LOT-26-441A",
          scanned: payload,
          message: "PRE_PRINT verification passed",
          ledger_ref: null,
          station_state: currentState,
        };
      }
      const lockInfo: MatchVerifyLockInfo = {
        phase: "PRE_PRINT",
        expected: "(01)03760123456789(10)LOT-26-441A",
        scanned: payload,
        reason: "GTIN mismatch: expected `03760123456789`, scanned `03769999999999`",
        operator_id: "op-alice",
        work_order_id: SAMPLE_WORK_ORDER.id,
        locked_at: "2026-12-08T10:05:00Z",
        ledger_ref: "seq:101",
      };
      currentState = {
        ...currentState,
        match_verify_locked: true,
        match_verify: {
          ...(currentState.match_verify ?? defaultMatchVerify),
          pre_print_verified: false,
          locked: true,
          lock_info: lockInfo,
        },
      };
      return {
        matched: false,
        locked: true,
        phase: "PRE_PRINT" as const,
        expected: lockInfo.expected,
        scanned: payload,
        message: lockInfo.reason,
        ledger_ref: "seq:101",
        station_state: currentState,
      };
    }),
    unlockMatchVerify: vi.fn(
      async (_stationId: string, creds: { badge?: string; pin?: string }) => {
        if (creds.badge === "BADGE-SUP-01" || creds.pin === "9999") {
          currentState = {
            ...currentState,
            match_verify_locked: false,
            match_verify: {
              ...(currentState.match_verify ?? defaultMatchVerify),
              locked: false,
              lock_info: null,
            },
          };
          return {
            unlocked: true,
            supervisor: {
              id: "op-sup",
              display_name: "Claire Supervisor",
              role: "SUPERVISOR" as const,
            },
            ledger_ref: "seq:102",
            station_state: currentState,
          };
        }
        throw new Error("operator lacks SUPERVISOR role required to unlock Match & Verify");
      },
    ),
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
    emitMatchVerifyLocked: (event: MatchVerifyLockedEvent) =>
      sseHandlers?.onMatchVerifyLocked?.(event),
    emitMatchVerifyCleared: () =>
      sseHandlers?.onMatchVerifyCleared?.({
        station_id: "station-mv-1",
        supervisor_id: "op-sup",
        supervisor_name: "Claire Supervisor",
        ledger_ref: "seq:102",
        cleared_at: "2026-12-08T10:06:00Z",
      }),
    getStateSnapshot: () => currentState,
  };
}

/**
 * Replays a scanner burst with a frozen clock.
 *
 * The HID hook frames a burst by inter-key timing (80 ms). With the real clock a GC
 * pause or a starved worker inside this loop split the burst, the scan was dropped,
 * and IMPRIMER never armed. Freezing `performance.now` for the burst keeps the
 * framing deterministic.
 */
function dispatchHidBurst(payload: string) {
  const frozen = performance.now() + 1;
  const nowSpy = vi.spyOn(performance, "now").mockReturnValue(frozen);
  try {
    for (const ch of payload) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: ch, bubbles: true }));
    }
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  } finally {
    nowSpy.mockRestore();
  }
}

describe("Match & Verify UI & Global HID Capture (Issue #72)", () => {
  it("blocks IMPRIMER until Pre-Print global HID scan matches, then locks on mismatch with Web Audio alarm and unlocks via Supervisor PIN", async () => {
    const user = userEvent.setup();
    const oscillatorStart = vi.fn();
    class MockAudioContext {
      currentTime = 0;
      destination = {};
      createOscillator() {
        return {
          type: "sine",
          frequency: { setValueAtTime: vi.fn() },
          connect: vi.fn(),
          start: oscillatorStart,
          stop: vi.fn(),
        };
      }
      createGain() {
        return {
          gain: {
            setValueAtTime: vi.fn(),
            exponentialRampToValueAtTime: vi.fn(),
          },
          connect: vi.fn(),
        };
      }
    }
    vi.stubGlobal("AudioContext", MockAudioContext);

    const { client } = createMatchVerifyMockClient();
    render(<StationApp apiClient={client} />);

    // Signed in automatically via getState; Pre-Print scan is required so IMPRIMER is disabled
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();
    expect(screen.getByTestId("match-verify-status")).toHaveTextContent(/Pre-Print Scan Required/i);
    const printBtn = screen.getByRole("button", { name: /IMPRIMER/i });
    expect(printBtn).toBeDisabled();

    // Focus-free USB HID scan of matching tote arms printing
    // The operator name can render before React attaches the global keydown listener
    // (a passive effect), and a burst sent in that gap is lost. Replay the burst until
    // the listener takes it: the call is synchronous, so a taken burst is never replayed.
    await waitFor(() => {
      act(() => {
        dispatchHidBurst("(01)03760123456789(10)LOT-26-441A");
      });
      expect(client.verifyMatchScan).toHaveBeenCalledWith("station-mv-1", {
        payload: "(01)03760123456789(10)LOT-26-441A",
      });
    });
    expect(client.verifyMatchScan).toHaveBeenCalledTimes(1);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /IMPRIMER/i })).toBeEnabled();
    });

    // Focus-free USB HID scan of wrong SKU triggers Safety Red blocking overlay + Web Audio alarm
    oscillatorStart.mockClear();
    act(() => {
      dispatchHidBurst("(01)03769999999999(10)LOT-WRONG");
    });

    const overlay = await screen.findByTestId("match-verify-lock-overlay");
    expect(overlay).toHaveTextContent(/MATCH & VERIFY MISMATCH/i);
    expect(screen.getByTestId("lock-expected-payload")).toHaveTextContent(
      "(01)03760123456789(10)LOT-26-441A",
    );
    expect(screen.getByTestId("lock-scanned-payload")).toHaveTextContent(
      "(01)03769999999999(10)LOT-WRONG",
    );
    expect(oscillatorStart).toHaveBeenCalled();

    // Standard operator badge attempt is rejected and overlay remains locked
    const supBadgeInput = screen.getByLabelText(/Supervisor badge scan/i);
    await user.type(supBadgeInput, "BADGE-OP-STD{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(/lacks SUPERVISOR role/i);
    expect(screen.getByTestId("match-verify-lock-overlay")).toBeInTheDocument();

    // Switch to Supervisor PIN keypad and unlock with 9-9-9-9
    await user.click(screen.getByRole("button", { name: /Supervisor PIN/i }));
    await user.click(screen.getByRole("button", { name: "Supervisor PIN 9" }));
    await user.click(screen.getByRole("button", { name: "Supervisor PIN 9" }));
    await user.click(screen.getByRole("button", { name: "Supervisor PIN 9" }));
    await user.click(screen.getByRole("button", { name: "Supervisor PIN 9" }));
    await user.click(screen.getByRole("button", { name: /Unlock Station with PIN/i }));

    await waitFor(() => {
      expect(screen.queryByTestId("match-verify-lock-overlay")).not.toBeInTheDocument();
    });

    vi.unstubAllGlobals();
  });

  it("renders Safety Red lock overlay reactively when match_verify_locked arrives over SSE", async () => {
    const { client, emitMatchVerifyLocked } = createMatchVerifyMockClient();
    render(<StationApp apiClient={client} />);

    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();

    // The SSE subscription opens in a passive effect that can run after the operator
    // name renders. An event emitted before it is dropped.
    await waitFor(() => {
      expect(client.subscribeEvents).toHaveBeenCalled();
    });

    act(() => {
      emitMatchVerifyLocked({
        station_id: "station-mv-1",
        phase: "POST_PRINT",
        expected: "(01)03760123456789(10)LOT-26-441A",
        scanned: "(01)03760000000000(10)BAD",
        reason: "GTIN mismatch",
        operator_id: "op-alice",
        work_order_id: SAMPLE_WORK_ORDER.id,
        locked_at: "2026-12-08T10:10:00Z",
        ledger_ref: "seq:105",
      });
    });

    const overlay = await screen.findByTestId("match-verify-lock-overlay");
    expect(overlay).toHaveTextContent(/Post-Print carton label mismatch/i);
    expect(screen.getByTestId("lock-scanned-payload")).toHaveTextContent(
      "(01)03760000000000(10)BAD",
    );
  });

  it("accepts a HID scan immediately after SSE match_verify_cleared while unlock HTTP is still in flight", async () => {
    const user = userEvent.setup();
    const { client, emitMatchVerifyLocked, emitMatchVerifyCleared, getStateSnapshot } =
      createMatchVerifyMockClient();

    let resolveUnlock!: (value: MatchVerifyUnlockResponse) => void;
    const stalePreScanSnapshot = {
      ...getStateSnapshot(),
      match_verify_locked: false,
      match_verify: {
        pre_print_enabled: true,
        post_print_enabled: true,
        pre_print_verified: false,
        post_print_pending: false,
        post_print_job_id: null,
        locked: false,
        lock_info: null,
      },
    };
    client.unlockMatchVerify = vi.fn(
      () =>
        new Promise<MatchVerifyUnlockResponse>((resolve) => {
          resolveUnlock = resolve;
        }),
    );

    render(<StationApp apiClient={client} />);
    expect(await screen.findByText("Alice Martin")).toBeInTheDocument();
    await waitFor(() => {
      expect(client.subscribeEvents).toHaveBeenCalled();
    });

    act(() => {
      emitMatchVerifyLocked({
        station_id: "station-mv-1",
        phase: "PRE_PRINT",
        expected: "(01)03760123456789(10)LOT-26-441A",
        scanned: "(01)03769999999999(10)WRONG",
        reason: "GTIN mismatch",
        operator_id: "op-alice",
        work_order_id: SAMPLE_WORK_ORDER.id,
        locked_at: "2026-12-08T10:05:00Z",
        ledger_ref: "seq:101",
      });
    });

    const overlay = await screen.findByTestId("match-verify-lock-overlay");
    expect(overlay).toBeInTheDocument();

    const supBadgeInput = screen.getByLabelText(/Supervisor badge scan/i);
    await user.type(supBadgeInput, "BADGE-SUP-01{Enter}");
    expect(client.unlockMatchVerify).toHaveBeenCalledTimes(1);

    // Simulate backend broadcasting SSE match_verify_cleared before the HTTP response resolves.
    act(() => {
      emitMatchVerifyCleared();
    });

    await waitFor(() => {
      expect(screen.queryByTestId("match-verify-lock-overlay")).not.toBeInTheDocument();
    });
    expect(screen.getByTestId("match-verify-status")).toHaveTextContent(/Pre-Print Scan Required/i);

    // Immediately scan matching barcode while unlockMatchVerify HTTP promise is still pending.
    act(() => {
      dispatchHidBurst("(01)03760123456789(10)LOT-26-441A");
    });

    await waitFor(() => {
      expect(client.verifyMatchScan).toHaveBeenCalledWith("station-mv-1", {
        payload: "(01)03760123456789(10)LOT-26-441A",
      });
    });
    await waitFor(() => {
      expect(screen.getByTestId("match-verify-status")).toHaveTextContent(/Match & Verify Armed/i);
    });

    // Late unlock HTTP response carries stale pre_print_verified: false and must not roll back UI.
    await act(async () => {
      resolveUnlock({
        unlocked: true,
        supervisor: {
          id: "op-sup",
          display_name: "Claire Supervisor",
          role: "SUPERVISOR",
        },
        ledger_ref: "seq:102",
        station_state: stalePreScanSnapshot,
      });
    });

    expect(screen.getByTestId("match-verify-status")).toHaveTextContent(/Match & Verify Armed/i);
    expect(screen.getByRole("button", { name: /IMPRIMER/i })).toBeEnabled();
  });
});
