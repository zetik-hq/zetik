import "@testing-library/jest-dom/vitest";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StationApp } from "../App.js";
import type {
  AutoPrintTriggeredEvent,
  ScaleWeightSnapshot,
  StationApiClient,
  StationProductRecord,
  StationSseHandlers,
  StationStateSnapshot,
  StationWorkOrderView,
} from "../api.js";
import { createStationAudioFeedback } from "../audio.js";
import { WeighingZone } from "./WeighingZone.js";

const SAMPLE_PRODUCT: StationProductRecord = {
  id: "prod-salmon-250",
  sku: "SALMON-250G",
  gtin: "03760123456784",
  name: "Atlantic Salmon Fillet 250g",
  min_target_mg: 240_000,
  max_target_mg: 265_000,
  photo_mime: null,
  photo_url: null,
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

function baseState(overrides: Partial<StationStateSnapshot> = {}): StationStateSnapshot {
  return {
    station_id: "station-weigh-1",
    station_name: "Weighing Table 1",
    template_id: "tpl-salmon",
    pool_id: "pool-weigh-1",
    scale_id: "scale-1",
    active_operator: {
      id: "op-alice",
      display_name: "Alice Martin",
      role: "OPERATOR",
    },
    active_work_order: SAMPLE_WORK_ORDER,
    auto_print_enabled: true,
    allow_remote_tare_zero: false,
    weighing_phase: "IDLE",
    weighing_alert: null,
    last_weight: null,
    match_verify_locked: false,
    last_job_id: null,
    updated_at: "2026-12-08T10:00:00Z",
    ...overrides,
  };
}

function makeWeight(overrides: Partial<ScaleWeightSnapshot> = {}): ScaleWeightSnapshot {
  return {
    scale_id: "scale-1",
    weight_mg: 252_000,
    gross_mg: 272_000,
    tare_mg: 20_000,
    net_mg: 252_000,
    unit: "mg",
    unit_raw: "g",
    stable: true,
    status: "OK",
    timestamp_utc: "2026-12-08T10:00:01Z",
    ...overrides,
  };
}

describe("WeighingZone & Local Audio Feedback (Issue #70)", () => {
  afterEach(() => {
    window.localStorage.clear();
    vi.restoreAllMocks();
  });

  it("renders giant tabular-nums net weight, tare/gross reminders, and Optical Green stable banner", () => {
    render(
      <WeighingZone
        stationState={baseState({ weighing_phase: "STABLE_PENDING" })}
        liveWeight={makeWeight()}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );

    const netEl = screen.getByTestId("live-net-weight");
    expect(netEl).toHaveTextContent("0.252 kg");
    expect(netEl.className).toContain("font-mono");
    expect(netEl.className).toContain("tabular-nums");

    expect(screen.getByTestId("tare-reminder")).toHaveTextContent("20 g");
    expect(screen.getByTestId("gross-reminder")).toHaveTextContent("272 g");

    const banner = screen.getByTestId("weighing-status-banner");
    expect(banner).toHaveTextContent("POIDS STABLE — Impression Auto");
    expect(banner.getAttribute("data-tone")).toBe("green");
    expect(banner.className).toContain("#10B981");
    expect(banner.className).not.toContain("#F97316");

    // Tare / Zero buttons must NOT be rendered when allow_remote_tare_zero is false
    expect(screen.queryByRole("button", { name: /Tare/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Zero/i })).not.toBeInTheDocument();
  });

  it("renders out-of-tolerance, overload, underload, disconnected, and zero-return alerts", () => {
    const { rerender } = render(
      <WeighingZone
        stationState={baseState({
          weighing_phase: "OUT_OF_TOLERANCE",
          weighing_alert: "Underweight: 180 g < min 240 g",
        })}
        liveWeight={makeWeight({ net_mg: 180_000, gross_mg: 200_000 })}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(/HORS TOLÉRANCE/i);
    expect(screen.getByRole("alert")).toHaveTextContent(/Underweight: 180 g/i);

    rerender(
      <WeighingZone
        stationState={baseState({ weighing_phase: "SCALE_FAULT" })}
        liveWeight={makeWeight({ status: "OVERLOAD", stable: false })}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(/OVERLOAD/i);

    rerender(
      <WeighingZone
        stationState={baseState({ weighing_phase: "SCALE_FAULT" })}
        liveWeight={makeWeight({ status: "UNDERLOAD", stable: false })}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(/UNDERLOAD/i);

    rerender(
      <WeighingZone
        stationState={baseState({ weighing_phase: "SCALE_FAULT" })}
        liveWeight={makeWeight({ status: "DISCONNECTED", stable: false })}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(/DÉCONNECTÉE/i);

    rerender(
      <WeighingZone
        stationState={baseState({ weighing_phase: "WAIT_ZERO_RETURN" })}
        liveWeight={makeWeight()}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
      />,
    );
    expect(screen.getByTestId("weighing-status-banner")).toHaveTextContent(/Retirez le plateau/i);
  });

  it("renders Auto-Print toggle as a >=64px gloved target without Optical Green #10B981", async () => {
    const user = userEvent.setup();
    const onToggleAutoPrint = vi.fn();

    render(
      <WeighingZone
        stationState={baseState({ auto_print_enabled: true })}
        liveWeight={makeWeight()}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
        onToggleAutoPrint={onToggleAutoPrint}
      />,
    );

    const toggleBtn = screen.getByRole("button", { name: /Auto: ON/i });
    expect(toggleBtn.className).toContain("min-h-[64px]");
    expect(toggleBtn.className).toContain("border-[var(--color-thermal-orange)]");
    expect(toggleBtn.className).not.toContain("#10B981");

    await user.click(toggleBtn);
    expect(onToggleAutoPrint).toHaveBeenCalledWith(false);
  });

  it("shows Tare and Zero buttons only when opt-in allow_remote_tare_zero is enabled", async () => {
    const user = userEvent.setup();
    const onTare = vi.fn();
    const onZero = vi.fn();

    render(
      <WeighingZone
        stationState={baseState({ allow_remote_tare_zero: true })}
        liveWeight={makeWeight()}
        lastPrint={null}
        lastAutoPrint={null}
        busy={false}
        onTare={onTare}
        onZero={onZero}
      />,
    );

    const tareBtn = screen.getByRole("button", { name: /Tare \(T\)/i });
    const zeroBtn = screen.getByRole("button", { name: /Zero \(Z\)/i });
    expect(tareBtn.className).toContain("station-btn-touch");
    expect(zeroBtn.className).toContain("station-btn-touch");

    await user.click(tareBtn);
    await user.click(zeroBtn);
    expect(onTare).toHaveBeenCalledTimes(1);
    expect(onZero).toHaveBeenCalledTimes(1);
  });

  it("synthesizes local Web Audio tones on stable/auto-print events and persists Mute toggle", async () => {
    const user = userEvent.setup();
    const oscStart = vi.fn();
    const oscStop = vi.fn();

    class FakeAudioContext {
      currentTime = 0;
      state = "running";
      destination = {};
      createOscillator() {
        return {
          type: "sine",
          frequency: { setValueAtTime: vi.fn() },
          connect: vi.fn(),
          start: oscStart,
          stop: oscStop,
        };
      }
      createGain() {
        return {
          gain: {
            setValueAtTime: vi.fn(),
            linearRampToValueAtTime: vi.fn(),
            exponentialRampToValueAtTime: vi.fn(),
          },
          connect: vi.fn(),
        };
      }
    }

    vi.stubGlobal("AudioContext", FakeAudioContext);

    let sseHandlers: StationSseHandlers | null = null;
    const signedInState = baseState({ allow_remote_tare_zero: true });

    const client: StationApiClient = {
      listKiosks: vi.fn(async () => [
        {
          id: "station-weigh-1",
          name: "Weighing Table 1",
          template_id: "tpl-salmon",
          pool_id: "pool-weigh-1",
          scale_id: "scale-1",
        },
      ]),
      getProfile: vi.fn(async () => ({
        id: "station-weigh-1",
        name: "Weighing Table 1",
        template_id: "tpl-salmon",
        pool_id: "pool-weigh-1",
        scale_id: "scale-1",
        auto_print_config: {},
        match_verify_config: {},
        allow_remote_tare_zero: true,
        reprint_reasons: ["DAMAGED_LABEL", "OTHER"],
        max_reprints_per_job: null,
        visible_fields: [],
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      })),
      getState: vi.fn(async () => signedInState),
      login: vi.fn(async () => signedInState),
      logout: vi.fn(async () => baseState({ active_operator: null })),
      listWorkOrders: vi.fn(async () => [SAMPLE_WORK_ORDER]),
      listProducts: vi.fn(async () => [SAMPLE_PRODUCT]),
      selectWorkOrder: vi.fn(async () => signedInState),
      renderPreview: vi.fn(async () => ({
        template_commit_id: "commit-1",
        dpi: 203,
        width_px: 800,
        height_px: 400,
        png_base64: "",
        diagnostics: [],
      })),
      printManual: vi.fn(async () => ({
        job_id: "job_manual_1",
        status: "COMPLETED",
        deduplicated: false,
        total_labels: 1,
        ledger_ref: "sha512:abc",
      })),
      scaleTare: vi.fn(async () => makeWeight({ net_mg: 0, tare_mg: 252_000 })),
      scaleZero: vi.fn(async () => makeWeight({ net_mg: 0, tare_mg: 0, gross_mg: 0 })),
      listRecentJobs: vi.fn(async () => []),
      reprintJob: vi.fn(async () => {
        throw new Error("not used");
      }),
      subscribeEvents: vi.fn((handlers) => {
        sseHandlers = handlers;
        handlers.onConnectionChange(true);
        return () => {
          sseHandlers = null;
        };
      }),
    };

    const audio = createStationAudioFeedback();
    render(<StationApp apiClient={client} audioFeedback={audio} />);

    expect(await screen.findByTestId("live-net-weight")).toBeInTheDocument();

    // Emit live stable scale weight -> triggers stable tick oscillator
    act(() => {
      sseHandlers?.onScaleWeight?.(makeWeight());
    });
    expect(screen.getByTestId("live-net-weight")).toHaveTextContent("0.252 kg");
    expect(oscStart).toHaveBeenCalledTimes(1);

    // Emit auto_print_triggered -> triggers two-note print confirmation chime and updates job card
    const autoEvt: AutoPrintTriggeredEvent = {
      station_id: "station-weigh-1",
      scale_id: "scale-1",
      job_id: "job_auto_70",
      cycle_id: 1,
      weight_net_mg: 252_000,
      weight_tare_mg: 20_000,
      weight_gross_mg: 272_000,
      gs1_310n_ai: "3103",
      gs1_310n_value: "000252",
      ledger_ref: "sha512:def",
      triggered_at: "2026-12-08T10:00:02Z",
    };
    act(() => {
      sseHandlers?.onAutoPrintTriggered?.(autoEvt);
    });
    expect(screen.getByText(/job_auto_70/i)).toBeInTheDocument();
    expect(screen.getByText(/\(3103\)000252/)).toBeInTheDocument();
    expect(oscStart).toHaveBeenCalledTimes(3); // 1 tick + 2 chime notes

    // Tap Mute toggle -> persisted in localStorage and silences further tones
    const muteBtn = screen.getByRole("button", { name: /Mute audio feedback/i });
    expect(muteBtn).toHaveAttribute("aria-pressed", "false");
    await user.click(muteBtn);
    expect(muteBtn).toHaveAttribute("aria-pressed", "true");
    expect(window.localStorage.getItem("zetik.station.audio.muted")).toBe("1");

    act(() => {
      sseHandlers?.onAutoPrintTriggered?.({ ...autoEvt, cycle_id: 2, job_id: "job_auto_71" });
    });
    expect(oscStart).toHaveBeenCalledTimes(3); // still 3: muted!
  });
});
