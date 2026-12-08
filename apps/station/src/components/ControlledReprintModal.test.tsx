import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { StationApp } from "../App.js";
import type {
  ControlledReprintRequest,
  ControlledReprintResponse,
  StationApiClient,
  StationOperatorPublic,
  StationPrintJobSummary,
  StationProductRecord,
  StationProfileRecord,
  StationStateSnapshot,
  StationWorkOrderView,
} from "../api.js";

const SAMPLE_PRODUCT: StationProductRecord = {
  id: "prod-cod-500",
  sku: "COD-500G",
  gtin: "03760123450001",
  name: "Fresh Cod Fillet 500g",
  min_target_mg: 490_000,
  max_target_mg: 520_000,
  photo_mime: null,
  photo_url: null,
  metadata: {},
  created_at: "2026-12-08T10:00:00Z",
  updated_at: "2026-12-08T10:00:00Z",
};

const SAMPLE_WO: StationWorkOrderView = {
  id: "wo-8801",
  of_number: "OF-2026-8801",
  product_id: SAMPLE_PRODUCT.id,
  locked_lot: "LOT-26-901C",
  target_quantity: 100,
  printed_quantity: 15,
  status: "ACTIVE",
  metadata: {},
  created_at: "2026-12-08T10:00:00Z",
  updated_at: "2026-12-08T10:00:00Z",
  product: SAMPLE_PRODUCT,
};

const SAMPLE_PROFILE: StationProfileRecord = {
  id: "station-line-1",
  name: "Packaging Line 1",
  template_id: "tpl-cod",
  pool_id: "pool-line-1",
  scale_id: null,
  auto_print_config: {},
  match_verify_config: {},
  allow_remote_tare_zero: false,
  reprint_reasons: ["DAMAGED_LABEL", "ROLL_CHANGE", "PRINT_DEFECT", "PEEL_ERROR", "OTHER"],
  max_reprints_per_job: 2,
  visible_fields: ["lot", "sscc"],
  created_at: "2026-12-08T10:00:00Z",
  updated_at: "2026-12-08T10:00:00Z",
};

const SAMPLE_JOBS: StationPrintJobSummary[] = [
  {
    job_id: "job_orig_01",
    station_id: "station-line-1",
    pool_id: "pool-line-1",
    template_commit_id: "commit-cod-v1",
    quantity: 1,
    work_order_id: SAMPLE_WO.id,
    of_number: SAMPLE_WO.of_number,
    sku: SAMPLE_PRODUCT.sku,
    locked_lot: SAMPLE_WO.locked_lot,
    sscc: "337601234500000124",
    operator_id: "op-alice",
    reprint_count: 0,
    max_reprints_per_job: 2,
    created_at: "2026-12-08T10:15:00Z",
  },
];

function createReprintMockClient(operator: StationOperatorPublic) {
  const state: StationStateSnapshot = {
    station_id: "station-line-1",
    station_name: "Packaging Line 1",
    template_id: "tpl-cod",
    pool_id: "pool-line-1",
    scale_id: null,
    active_operator: operator,
    active_work_order: SAMPLE_WO,
    auto_print_enabled: false,
    match_verify_locked: false,
    last_job_id: "job_orig_01",
    updated_at: "2026-12-08T10:15:00Z",
  };

  const reprintJob = vi.fn(
    async (
      _stationId: string,
      payload: ControlledReprintRequest,
    ): Promise<ControlledReprintResponse> => {
      if (payload.supervisor_pin === "0000") {
        throw new Error("invalid supervisor badge or PIN");
      }
      return {
        job_id: "job_reprint_99",
        original_job_id: payload.original_job_id,
        status: "COMPLETED",
        deduplicated: false,
        total_labels: 1,
        reprint_count: 1,
        max_reprints_per_job: 2,
        reprint_reason: payload.reason,
        ...(payload.note ? { reprint_note: payload.note } : {}),
        reprint_operator: operator.id,
        ...(payload.supervisor_badge || payload.supervisor_pin
          ? { approver_operator: "op-sup" }
          : {}),
        ledger_ref: "sha512:abcdef123456",
      };
    },
  );

  const client: StationApiClient = {
    listKiosks: vi.fn(async () => [
      {
        id: "station-line-1",
        name: "Packaging Line 1",
        template_id: "tpl-cod",
        pool_id: "pool-line-1",
        scale_id: null,
      },
    ]),
    getProfile: vi.fn(async () => SAMPLE_PROFILE),
    getState: vi.fn(async () => state),
    login: vi.fn(async () => state),
    logout: vi.fn(async () => ({ ...state, active_operator: null })),
    listWorkOrders: vi.fn(async () => [SAMPLE_WO]),
    listProducts: vi.fn(async () => [SAMPLE_PRODUCT]),
    selectWorkOrder: vi.fn(async () => state),
    renderPreview: vi.fn(async () => ({
      template_commit_id: "commit-cod-v1",
      dpi: 203,
      width_px: 800,
      height_px: 400,
      png_base64:
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC",
      diagnostics: [],
    })),
    printManual: vi.fn(async () => ({
      job_id: "job_orig_01",
      status: "COMPLETED",
      deduplicated: false,
      total_labels: 1,
      ledger_ref: "sha512:0001",
    })),
    listRecentJobs: vi.fn(async () => SAMPLE_JOBS),
    reprintJob,
    subscribeEvents: vi.fn((handlers) => {
      handlers.onConnectionChange(true);
      return () => {};
    }),
  };

  return { client, reprintJob };
}

describe("Controlled Reprint modal workflow (Issue #71)", () => {
  it("allows OPERATOR_REPRINT to reprint directly with canonical reason and requires note for OTHER", async () => {
    const user = userEvent.setup();
    const { client, reprintJob } = createReprintMockClient({
      id: "op-bob",
      display_name: "Bob Reprint",
      role: "OPERATOR_REPRINT",
    });

    render(<StationApp apiClient={client} />);
    expect(await screen.findByText("Bob Reprint")).toBeInTheDocument();

    // Open Controlled Reprint modal from the right zone
    await user.click(screen.getByRole("button", { name: /Controlled Reprint/i }));
    expect(await screen.findByRole("dialog", { name: /Controlled Reprint/i })).toBeInTheDocument();
    expect(await screen.findByText(/337601234500000124/)).toBeInTheDocument();

    // Supervisor override inputs must NOT appear for OPERATOR_REPRINT
    expect(screen.queryByLabelText(/Supervisor badge/i)).not.toBeInTheDocument();

    // Pick OTHER reason -> submit button stays disabled until note is entered
    await user.click(screen.getByRole("button", { name: /OTHER/i }));
    const confirmBtn = screen.getByRole("button", { name: /Confirm Reprint/i });
    expect(confirmBtn).toBeDisabled();

    const noteInput = screen.getByLabelText(/Reprint note/i);
    await user.type(noteInput, "Smudged barcode on roll splice");
    expect(confirmBtn).toBeEnabled();

    await user.click(confirmBtn);
    await waitFor(() => {
      expect(reprintJob).toHaveBeenCalledWith("station-line-1", {
        original_job_id: "job_orig_01",
        reason: "OTHER",
        note: "Smudged barcode on roll splice",
      });
    });

    expect(await screen.findByRole("status")).toHaveTextContent(/job_reprint_99/i);
  });

  it("prompts inline SUPERVISOR badge or PIN override for standard OPERATOR without logging out", async () => {
    const user = userEvent.setup();
    const { client, reprintJob } = createReprintMockClient({
      id: "op-alice",
      display_name: "Alice Standard",
      role: "OPERATOR",
    });

    render(<StationApp apiClient={client} />);
    expect(await screen.findByText("Alice Standard")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Controlled Reprint/i }));
    expect(await screen.findByRole("dialog", { name: /Controlled Reprint/i })).toBeInTheDocument();

    // Inline supervisor override section is visible for standard OPERATOR
    expect(screen.getByText(/Supervisor Override Required/i)).toBeInTheDocument();

    // Pick DAMAGED_LABEL reason
    await user.click(screen.getByRole("button", { name: /DAMAGED_LABEL/i }));

    // Confirm stays disabled until supervisor badge or PIN is provided
    const confirmBtn = screen.getByRole("button", { name: /Confirm Reprint/i });
    expect(confirmBtn).toBeDisabled();

    // Enter supervisor badge inline
    const supBadgeInput = screen.getByLabelText(/Supervisor badge/i);
    await user.type(supBadgeInput, "BADGE-SUPERVISOR");
    expect(confirmBtn).toBeEnabled();

    await user.click(confirmBtn);
    await waitFor(() => {
      expect(reprintJob).toHaveBeenCalledWith("station-line-1", {
        original_job_id: "job_orig_01",
        reason: "DAMAGED_LABEL",
        supervisor_badge: "BADGE-SUPERVISOR",
      });
    });

    // Operator remains signed in (not logged out)
    expect(client.logout).not.toHaveBeenCalled();
    expect(screen.getByText("Alice Standard")).toBeInTheDocument();
  });

  it("surfaces clear error feedback inside modal when supervisor PIN override is rejected", async () => {
    const user = userEvent.setup();
    const { client } = createReprintMockClient({
      id: "op-alice",
      display_name: "Alice Standard",
      role: "OPERATOR",
    });

    render(<StationApp apiClient={client} />);
    expect(await screen.findByText("Alice Standard")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Controlled Reprint/i }));
    await screen.findByRole("dialog", { name: /Controlled Reprint/i });

    await user.click(screen.getByRole("button", { name: /ROLL_CHANGE/i }));
    const supPinInput = screen.getByLabelText(/^Supervisor PIN$/i);
    await user.type(supPinInput, "0000");

    await user.click(screen.getByRole("button", { name: /Confirm Reprint/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/invalid supervisor badge or PIN/i);
  });
});
