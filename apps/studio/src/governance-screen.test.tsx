import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import type { LabelAuditReport, WasmClient } from "@zetik/wasm-client";
import { StudioApp } from "./App.js";

function overflowReport(): LabelAuditReport {
  return {
    dpi: 300,
    dot_pitch_nm: 84_667,
    page_count: 1,
    is_valid: false,
    iso_grade: "F",
    ir_validation: { profile: "standard", diagnostics: [] },
    render_error: "Text overflow at the 1200 um floor in layer product_name",
    render_diagnostics: [],
    barcodes: [],
  };
}

async function openGovernance(user: ReturnType<typeof userEvent.setup>, name: RegExp) {
  await user.click(screen.getByRole("tab", { name }));
  return screen.findByTestId("governance-screen");
}

describe("Studio Screen 2 — quality governance and Four-Eyes diff", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("hosts the comparator against a captured baseline and approves a clean pass", async () => {
    const user = userEvent.setup();
    const client = createFakeWasmClient();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    render(<StudioApp wasmClient={client} initialLocale="en" initialTheme="light" />);

    const governance = await openGovernance(user, /Quality Governance & Four-Eyes Diff/);
    expect(within(governance).getByRole("heading", { level: 2 })).toHaveTextContent(
      "Quality Governance & Four-Eyes Diff",
    );
    expect(screen.queryByTestId("studio-label-surface")).not.toBeInTheDocument();
    const approve = screen.getByRole("button", { name: "Approve clean pass" });
    expect(approve).toBeDisabled();
    expect(screen.queryByTestId("four-eyes-comparator")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Capture current label as baseline" }));
    await waitFor(() => {
      expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready");
    });
    expect(screen.getByTestId("comparator-identical")).toBeInTheDocument();
    expect(approve).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Run batch pre-check" }));
    await waitFor(() => {
      expect(screen.getByTestId("precheck-summary")).toHaveAttribute("data-state", "clean");
    });
    expect(approve).toBeEnabled();
    await user.click(approve);
    expect(screen.getByTestId("governance-clean-pass-recorded")).toHaveTextContent("Clean pass recorded");
    expect(fetchSpy).not.toHaveBeenCalled();
    client.dispose();
  });

  it("blocks the clean pass when a SKU overflows", async () => {
    const user = userEvent.setup();
    const client = createFakeWasmClient();
    render(<StudioApp wasmClient={client} initialLocale="en" initialTheme="light" />);
    await openGovernance(user, /Quality Governance & Four-Eyes Diff/);
    await user.click(screen.getByRole("button", { name: "Capture current label as baseline" }));
    await waitFor(() => {
      expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready");
    });

    vi.spyOn(client, "auditLabel").mockResolvedValue(overflowReport());
    await user.click(screen.getByRole("button", { name: "Run batch pre-check" }));
    await waitFor(() => {
      expect(screen.getByTestId("precheck-summary")).toHaveAttribute("data-state", "blocked");
    });
    expect(screen.getByTestId("precheck-count-overflow")).toHaveTextContent("1");
    expect(screen.getAllByTestId("precheck-blocked-row")[0]).toHaveTextContent("overflow");
    expect(screen.getByRole("button", { name: "Approve clean pass" })).toBeDisabled();
    client.dispose();
  });

  it("runs the comparator and the pre-check on a dedicated governance client", async () => {
    const user = userEvent.setup();
    const shared = createFakeWasmClient();
    const dedicated = createFakeWasmClient();
    const disposeSpy = vi.spyOn(dedicated, "dispose");
    const renderSpy = vi.spyOn(dedicated, "renderPreview");
    const auditSpy = vi.spyOn(dedicated, "auditLabel");
    const factory = vi.fn((): WasmClient => dedicated);
    const view = render(
      <StudioApp
        wasmClient={shared}
        createGovernanceClient={factory}
        initialLocale="en"
        initialTheme="light"
      />,
    );
    await openGovernance(user, /Quality Governance & Four-Eyes Diff/);
    await user.click(screen.getByRole("button", { name: "Capture current label as baseline" }));
    await waitFor(() => {
      expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready");
    });
    await user.click(screen.getByRole("button", { name: "Run batch pre-check" }));
    await waitFor(() => {
      expect(screen.getByTestId("precheck-summary")).toHaveAttribute("data-state", "clean");
    });
    expect(factory).toHaveBeenCalledTimes(1);
    expect(renderSpy).toHaveBeenCalledTimes(2);
    expect(auditSpy).toHaveBeenCalled();
    // Date expressions resolve against the same calendar as the Screen 1 preview.
    const calendar = { reference_date: expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/), holiday_country: "FR" };
    expect(renderSpy.mock.calls[0]?.[2]).toMatchObject(calendar);
    expect(auditSpy.mock.calls[0]?.[2]).toMatchObject(calendar);

    await user.click(screen.getByRole("tab", { name: /Design/ }));
    expect(disposeSpy).toHaveBeenCalledTimes(1);
    view.unmount();
    shared.dispose();
  });

  it("shows the French Screen 2 title", async () => {
    const user = userEvent.setup();
    const client = createFakeWasmClient();
    render(<StudioApp wasmClient={client} initialLocale="fr" initialTheme="light" />);
    const governance = await openGovernance(user, /Gouvernance Qualité & Diff 4 Yeux/);
    expect(within(governance).getByRole("heading", { level: 2 })).toHaveTextContent(
      "Gouvernance Qualité & Diff 4 Yeux",
    );
    client.dispose();
  });
});
