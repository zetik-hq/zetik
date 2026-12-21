import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";

describe("@zetik/studio chrome, secondary toolbar, and micrometer status bar (#282)", () => {
  it("renders ZetikLogo with STUDIO badge in the primary top bar and document name + IR version badge in the secondary toolbar", async () => {
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const heading = screen.getByRole("heading", { level: 1 });
    expect(heading).toHaveTextContent("Zetik Studio");
    expect(within(heading).getByText("ZETIK")).toBeInTheDocument();
    expect(screen.getByTestId("studio-app-badge")).toHaveTextContent("STUDIO");

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    const toolbar = screen.getByTestId("studio-secondary-toolbar");
    expect(within(toolbar).getByTestId("studio-document-name")).toHaveTextContent(
      "GS1-128 Logistics Label",
    );
    expect(within(toolbar).getByTestId("studio-status-badge")).toHaveTextContent(
      "IR v1.0 · DRAFT (Local)",
    );

    wasmClient.dispose();
  });

  it("displays local zetik-wasm status, live cursor coordinates in µm, target printer synced with ExportDialog, and offline odometer metadata", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const statusBar = screen.getByTestId("studio-status-bar");
    await waitFor(() => {
      expect(within(statusBar).getByTestId("studio-engine-status")).toHaveAttribute(
        "data-state",
        "ready",
      );
    });
    expect(within(statusBar).getByTestId("studio-engine-status")).toHaveTextContent(
      "LOCAL ZETIK-WASM · 0 CLOUD BYTES",
    );
    expect(within(statusBar).getByTestId("studio-cursor-coords")).toHaveTextContent(
      "X — · Y — µm",
    );
    expect(within(statusBar).getByTestId("studio-target-printer")).toHaveTextContent(
      "Zebra ZPL II (300 DPI)",
    );
    expect(within(statusBar).getByTestId("studio-odometer")).toHaveTextContent(
      "Local (offline)",
    );

    // Move pointer across the thermal label surface (at 100% zoom, 4 px = 1 mm = 1 000 µm).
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
    fireEvent.pointerMove(surface, { clientX: 200, clientY: 110 });
    expect(within(statusBar).getByTestId("studio-cursor-coords")).toHaveTextContent(
      "X 25 000 µm · Y 15 000 µm",
    );

    fireEvent.pointerLeave(surface);
    expect(within(statusBar).getByTestId("studio-cursor-coords")).toHaveTextContent(
      "X — · Y — µm",
    );

    // Switch DPI and ExportDialog target printer; status bar reflects both.
    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await user.click(screen.getByTestId("studio-export-button"));
    await user.selectOptions(screen.getByTestId("export-target-select"), "tspl2");
    await user.keyboard("{Escape}");
    expect(within(statusBar).getByTestId("studio-target-printer")).toHaveTextContent(
      "TSC TSPL2 (203 DPI)",
    );

    wasmClient.dispose();
  });

  it("navigates the component toolbar with arrow keys without nudging a selected layer and inserts layers on activation", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const textLayer = await screen.findByTestId("layer-overlay-inco_text");
    await user.click(textLayer);
    expect(textLayer).toHaveAttribute("data-x-um", "5000");

    const toolbar = screen.getByTestId("studio-component-toolbar");
    const firstBtn = within(toolbar).getByTestId("domain-component-gs1_datamatrix");
    firstBtn.focus();
    expect(firstBtn).toHaveFocus();

    await user.keyboard("{ArrowRight}");
    expect(within(toolbar).getByTestId("domain-component-pallet_gs1_128")).toHaveFocus();
    // Selected layer must not move when arrow keys navigate the toolbar.
    expect(textLayer).toHaveAttribute("data-x-um", "5000");

    await user.keyboard("{End}");
    expect(within(toolbar).getByTestId("domain-component-line")).toHaveFocus();
    await user.keyboard("{Home}");
    expect(firstBtn).toHaveFocus();

    // Activate focused toolbar button via Enter to insert a real GS1 DataMatrix layer.
    await user.keyboard("{Enter}");
    expect(await screen.findByTestId("layer-overlay-gs1_dm_1")).toBeInTheDocument();

    wasmClient.dispose();
  });

  it("suppresses layer-editing shortcuts and disables insertion tools on Four-Eyes Governance view, then returns cleanly to Design", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const textLayer = await screen.findByTestId("layer-overlay-inco_text");
    await user.click(textLayer);
    expect(textLayer).toHaveAttribute("data-x-um", "5000");

    // Push one history entry via nudge so Undo would be enabled on Design.
    await user.keyboard("{ArrowRight}");
    expect(textLayer).toHaveAttribute("data-x-um", "6000");
    expect(screen.getByRole("button", { name: "Undo" })).toBeEnabled();

    // Enter Four-Eyes Validation screen.
    await user.click(screen.getByRole("button", { name: "Four-Eyes Validation" }));
    expect(screen.getByTestId("governance-screen")).toBeInTheDocument();
    expect(screen.getByTestId("domain-component-gs1_datamatrix")).toBeDisabled();
    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();

    // Fire layer-editing shortcuts; none should mutate the hidden label.
    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "Delete" });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });

    // Return to Design view and confirm the layer is completely untouched.
    await user.click(screen.getByRole("button", { name: "Back to Design" }));
    const restoredLayer = await screen.findByTestId("layer-overlay-inco_text");
    expect(restoredLayer).toHaveAttribute("data-x-um", "6000");
    expect(screen.queryByTestId("layer-overlay-inco_text_copy")).not.toBeInTheDocument();
    expect(screen.getByTestId("domain-component-gs1_datamatrix")).toBeEnabled();

    wasmClient.dispose();
  });

  it("uses the thermal-orange-ink token on orange/amber surfaces and keeps zero transition classes inside the white thermal canvas", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const surface = await screen.findByTestId("studio-label-surface");
    expect(surface).toHaveStyle({ backgroundColor: "#FFFFFF", color: "#000000" });

    const textLayer = await screen.findByTestId("layer-overlay-inco_text");
    expect(textLayer.className).not.toMatch(/transition-/);

    await user.click(textLayer);
    const selectionTag = within(textLayer).getByText("inco_text");
    expect(selectionTag.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(selectionTag.className).not.toContain("text-white");

    await user.click(screen.getByTestId("studio-export-button"));
    const dialog = screen.getByTestId("studio-export-dialog");
    expect(dialog.innerHTML).not.toContain("bg-[var(--color-thermal-orange)] text-white");
    expect(dialog.innerHTML).toContain(
      "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]",
    );

    wasmClient.dispose();
  });

  it("renders properly accented French chrome, toolbar, and status bar strings", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="fr" initialTheme="dark" />);

    expect(screen.getByTestId("studio-status-badge")).toHaveTextContent(
      "IR v1.0 · BROUILLON (Local)",
    );
    expect(screen.getByRole("button", { name: "Rétablir" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Validation 4 Yeux" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Imprimer / Exporter" })).toBeInTheDocument();
    expect(screen.getByTestId("studio-cursor-coords").textContent).toContain("Curseur\u00a0:");
    expect(screen.getByTestId("studio-target-printer").textContent).toContain("Cible\u00a0:");
    expect(screen.getByTestId("studio-odometer").textContent).toBe(
      "Odomètre\u00a0: Local (hors ligne)",
    );

    await user.click(screen.getByRole("button", { name: "Validation 4 Yeux" }));
    expect(screen.getByRole("button", { name: "Retour à la conception" })).toBeInTheDocument();

    wasmClient.dispose();
  });
});
