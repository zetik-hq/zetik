import "@testing-library/jest-dom/vitest";
import { createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "../../App.js";
import { ZETIK_COMPONENT_MIME } from "../../lib/domain-components.js";

describe("Studio Left Panel & 25-Template Gallery (#39)", () => {
  it("inserts domain components via click and drag-and-drop onto the canvas in integer micrometers and triggers Wasm preview + audit", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");
    const auditSpy = vi.spyOn(wasmClient, "auditLabel");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    renderSpy.mockClear();
    auditSpy.mockClear();

    // Click-to-insert GS1 DataMatrix component
    await user.click(screen.getByTestId("domain-component-gs1_datamatrix"));

    const dmOverlay = await screen.findByTestId("layer-overlay-gs1_dm_1");
    expect(dmOverlay).toBeInTheDocument();
    expect(Number(dmOverlay.getAttribute("data-x-um")) % 1_000).toBe(0);
    expect(Number(dmOverlay.getAttribute("data-y-um")) % 1_000).toBe(0);

    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalled();
      expect(auditSpy).toHaveBeenCalled();
    });

    // Drag-and-drop QR / Digital Link component onto canvas surface
    const surface = screen.getByTestId("studio-label-surface");
    vi.spyOn(surface, "getBoundingClientRect").mockReturnValue({
      left: 100,
      top: 50,
      right: 500,
      bottom: 290,
      width: 400,
      height: 240,
      x: 100,
      y: 50,
      toJSON: () => ({}),
    });

    const dataTransfer = {
      getData: (type: string) => (type === ZETIK_COMPONENT_MIME ? "qr_digital_link" : ""),
      setData: vi.fn(),
    };
    fireEvent.dragOver(surface, { dataTransfer });
    const dropEvent = createEvent.drop(surface);
    Object.defineProperty(dropEvent, "dataTransfer", { value: dataTransfer });
    Object.defineProperty(dropEvent, "clientX", { value: 180 }); // +80px at 4px/mm = 20mm = 20_000 um
    Object.defineProperty(dropEvent, "clientY", { value: 110 }); // +60px at 4px/mm = 15mm = 15_000 um
    fireEvent(surface, dropEvent);

    const qrOverlay = await screen.findByTestId("layer-overlay-qr_dl_1");
    expect(qrOverlay).toHaveAttribute("data-x-um", "20000");
    expect(qrOverlay).toHaveAttribute("data-y-um", "15000");

    wasmClient.dispose();
  });

  it("authors, locks, inspects, and inserts a Master Fragment onto the canvas", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-left-panel")).toBeInTheDocument();
    });

    await user.click(screen.getByRole("tab", { name: /Fragments/i }));

    // Author a new Master Fragment
    await user.click(screen.getByTestId("fragment-new-toggle"));
    await user.type(screen.getByLabelText(/Fragment name/i), "EU Importer");
    await user.type(screen.getByLabelText(/Alias/i), "eu_importer");
    await user.type(screen.getByLabelText(/Text content/i), "ZETIK SAS LYON");
    await user.click(screen.getByTestId("fragment-create-submit"));

    const card = await screen.findByTestId("master-fragment-eu_importer");
    expect(card).toBeInTheDocument();

    // Lock the newly created fragment
    const lockBtn = within(card).getByTestId("fragment-lock-eu_importer");
    expect(lockBtn).toHaveAttribute("aria-pressed", "false");
    await user.click(lockBtn);
    expect(lockBtn).toHaveAttribute("aria-pressed", "true");

    // Inspect the fragment metadata
    await user.click(within(card).getByTestId("fragment-inspect-eu_importer"));
    expect(screen.getByTestId("fragment-inspector-panel")).toHaveTextContent("eu_importer");

    // Insert onto canvas -> prefixed layers appear on the thermal canvas
    await user.click(within(card).getByTestId("fragment-insert-eu_importer"));
    expect(await screen.findByTestId("layer-overlay-eu_importer/frame")).toBeInTheDocument();
    expect(screen.getByTestId("layer-overlay-eu_importer/label")).toBeInTheDocument();

    wasmClient.dispose();
  });

  it("prevents moving, resizing, editing, or deleting layers of a locked Master Fragment until unlocked", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-left-panel")).toBeInTheDocument();
    });

    // Legal Address Block is locked by default; insert it onto the canvas.
    await user.click(screen.getByRole("tab", { name: /Fragments/i }));
    const legalCard = screen.getByTestId("master-fragment-legal_address");
    expect(within(legalCard).getByTestId("fragment-lock-legal_address")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await user.click(within(legalCard).getByTestId("fragment-insert-legal_address"));

    const frameLayer = await screen.findByTestId("layer-overlay-legal_address/frame");
    expect(frameLayer).toHaveAttribute("data-locked", "true");
    const initialX = frameLayer.getAttribute("data-x-um");

    // Select the locked layer: no resize handles, locked banner shown in right inspector, inputs disabled.
    await user.click(frameLayer);
    expect(screen.queryByTestId("resize-handle-se")).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector-locked-fragment-banner")).toBeInTheDocument();
    expect(screen.getByTestId("inspector-input-x-mm")).toBeDisabled();

    // Keyboard nudge and Delete must be blocked while locked.
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByTestId("layer-overlay-legal_address/frame")).toHaveAttribute(
      "data-x-um",
      initialX,
    );
    fireEvent.keyDown(window, { key: "Delete" });
    expect(screen.getByTestId("layer-overlay-legal_address/frame")).toBeInTheDocument();

    // Unlock the fragment -> layer becomes movable, resizable, editable, and deletable.
    await user.click(within(legalCard).getByTestId("fragment-lock-legal_address"));
    expect(screen.getByTestId("layer-overlay-legal_address/frame")).toHaveAttribute(
      "data-locked",
      "false",
    );
    expect(screen.queryByTestId("inspector-locked-fragment-banner")).not.toBeInTheDocument();
    expect(screen.getByTestId("resize-handle-se")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByTestId("layer-overlay-legal_address/frame")).toHaveAttribute(
      "data-x-um",
      String(Number(initialX) + 1_000),
    );

    fireEvent.keyDown(window, { key: "Delete" });
    expect(screen.queryByTestId("layer-overlay-legal_address/frame")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("defines, edits, binds to a selected layer, and removes typed ERP variables", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toBeInTheDocument();
    });

    // Select a text layer so we can bind a new ERP variable to it
    await user.click(screen.getByTestId("layer-overlay-inco_text"));

    await user.click(screen.getByRole("tab", { name: /Variables/i }));

    // Add a new typed ERP variable
    await user.click(screen.getByTestId("variable-new-toggle"));
    await user.type(screen.getByLabelText(/Variable name/i), "sku_weight");
    await user.selectOptions(screen.getByLabelText(/Data type/i), "int");
    await user.type(screen.getByLabelText(/Sample value/i), "750");
    await user.click(screen.getByTestId("variable-save-submit"));

    const row = await screen.findByTestId("erp-variable-sku_weight");
    expect(row).toHaveTextContent("sku_weight");
    expect(row).toHaveTextContent("int");
    expect(row).toHaveTextContent("750");

    // Bind variable to selected layer
    renderSpy.mockClear();
    await user.click(within(row).getByTestId("variable-bind-sku_weight"));

    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalled();
    });
    const lastDocJson = renderSpy.mock.calls.at(-1)?.[0] ?? "";
    expect(lastDocJson).toContain('"text_expr":"sku_weight"');

    // Remove the variable
    await user.click(within(row).getByTestId("variable-delete-sku_weight"));
    expect(screen.queryByTestId("erp-variable-sku_weight")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("displays all 25 pre-certified templates, filters by family and search, and opens a template with sample_data and target DPI", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-left-panel")).toBeInTheDocument();
    });

    await user.click(screen.getByRole("tab", { name: /Templates/i }));

    // All 25 templates are listed initially
    expect(screen.getAllByTestId(/^template-card-/)).toHaveLength(25);

    // Filter by Manufacturing family -> 6 templates
    await user.click(screen.getByTestId("template-family-manufacturing"));
    expect(screen.getAllByTestId(/^template-card-/)).toHaveLength(6);

    // Search for PCB 600 dpi template
    await user.type(screen.getByTestId("template-search-input"), "PCB");
    const cards = screen.getAllByTestId(/^template-card-/);
    expect(cards).toHaveLength(1);
    expect(cards[0]).toHaveTextContent("30 × 15 mm");
    expect(cards[0]).toHaveTextContent("600 DPI");

    // Open template onto canvas -> loads 30x15 mm canvas, 600 DPI, and sample_data
    renderSpy.mockClear();
    await user.click(screen.getByTestId("template-open-manufacturing-pcb-micro-datamatrix-600dpi"));

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "30");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "15");
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("@ 600 DPI");
    });

    const lastDataJson = renderSpy.mock.calls.at(-1)?.[1] ?? "";
    expect(lastDataJson).toContain("MCU-480 REV.C");

    wasmClient.dispose();
  });
});
