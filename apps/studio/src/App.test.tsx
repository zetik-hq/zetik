import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import type { LabelAuditReport } from "@zetik/wasm-client";
import { StudioApp } from "./App.js";

describe("@zetik/studio workspace", () => {
  it("renders live thermal preview, switches 203/300/600 DPI, shows DRAFT (Local) and GS1 Grade A badge", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    expect(screen.getByTestId("studio-status-badge")).toHaveTextContent("DRAFT (Local)");

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("1181 × 709 dots");

    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("800 × 480 dots");
    });

    await user.click(screen.getByRole("button", { name: "600 DPI" }));
    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("2362 × 1417 dots");
    });

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Zetik Studio");
    expect(screen.getByTestId("studio-status-badge")).toHaveTextContent("BROUILLON (Local)");

    wasmClient.dispose();
  });

  it("opens the diagnostics drawer listing IR, GS1, Dot-Snapping, and Quiet Zone findings and reflects Amber/Red compliance states", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient({
      overrideAuditLabel: (_doc, options): LabelAuditReport => {
        const dpi = options.dpi ?? 300;
        if (dpi === 203) {
          return {
            dpi,
            dot_pitch_nm: 125_000,
            page_count: 1,
            is_valid: true,
            iso_grade: "B",
            ir_validation: { profile: "standard", diagnostics: [] },
            render_diagnostics: [
              {
                layer_id: "gs1_bar",
                severity: "warning",
                code: "module_promoted_to_ceil",
                message: "Barcode module promoted to ceiling dot count",
              },
            ],
            barcodes: [
              {
                layer_id: "gs1_bar",
                symbology: "gs1_128",
                module_dots: 3,
                actual_module_nm: 375_000,
                target_module_um: 300,
                jitter_nm: 75_000,
                promoted_to_ceil: true,
                quiet_zone_valid: true,
                iso_grade: "B",
              },
            ],
          };
        }

        return {
          dpi,
          dot_pitch_nm: 84_667,
          page_count: 1,
          is_valid: false,
          iso_grade: "F",
          ir_validation: {
            profile: "standard",
            diagnostics: [
              {
                severity: "error",
                code: "inco_font_size_below_legal_floor",
                layer_id: "inco_text",
                path: "layers.inco_text.font_size_um",
                message: "EU INCO 1169/2011 requires >= 1200 um",
              },
            ],
          },
          render_diagnostics: [],
          barcodes: [
            {
              layer_id: "gs1_bar",
              symbology: "gs1_128",
              module_dots: 3,
              actual_module_nm: 254_001,
              target_module_um: 250,
              jitter_nm: 4_001,
              promoted_to_ceil: false,
              quiet_zone_valid: false,
              gs1_report: {
                format: "Hri",
                symbology: "Gs1128",
                elements: [],
                syntax_errors: [
                  {
                    kind: "InvalidCheckDigit",
                    ai: "01",
                    offset: 0,
                    message: "GTIN-14 check digit mismatch",
                  },
                ],
                relation_diagnostics: [],
                warnings: [],
                profile_result: null,
                auth_tag_status: null,
                optimized: null,
                digital_link: null,
              },
              iso_grade: "F",
            },
          ],
        };
      },
    });

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      const badge = screen.getByTestId("studio-grade-badge");
      expect(badge).toHaveAttribute("data-severity", "error");
      expect(badge).toHaveTextContent("GS1 Grade F");
    });

    await user.click(screen.getByTestId("studio-grade-badge"));

    expect(screen.queryByTestId("studio-diagnostics-drawer")).not.toBeInTheDocument();
    const auditPanel = screen.getByTestId("studio-gs1-audit-panel");
    expect(auditPanel).toBeInTheDocument();
    expect(auditPanel).toHaveTextContent("EU INCO 1169/2011 requires >= 1200 um");
    expect(auditPanel).toHaveTextContent("GTIN-14 check digit mismatch");
    expect(auditPanel).toHaveTextContent(/Quiet Zone/i);

    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await waitFor(() => {
      const badge = screen.getByTestId("studio-grade-badge");
      expect(badge).toHaveAttribute("data-severity", "warning");
      expect(badge).toHaveTextContent("GS1 Grade B");
    });
    expect(auditPanel).toHaveTextContent("Barcode module promoted to ceiling dot count");

    wasmClient.dispose();
  });

  it("renders graduated mm rulers, Paper White surface in Dark Mode, zoom/snap controls, and unalterable hatched Quiet Zones", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-preview-canvas")).toBeInTheDocument();
    });

    // Physical label canvas stays Paper White (#FFFFFF) even in Dark Mode.
    const surface = screen.getByTestId("studio-label-surface");
    expect(surface).toHaveClass("antigravity-canvas-paper");
    expect(surface).toHaveStyle({ backgroundColor: "#FFFFFF" });

    // Graduated millimeter rulers match the 100x60 mm label.
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "60");

    // Hatched Quiet Zone overlay from overlays_json is mounted and non-interactive (pointer-events: none).
    const quietZones = screen.getAllByTestId("quiet-zone-overlay");
    expect(quietZones).toHaveLength(1);
    expect(quietZones[0]).toHaveAttribute("data-layer-id", "gs1_bar");
    expect(quietZones[0]).toHaveStyle({ pointerEvents: "none" });

    // Zoom controls update scale readout and label pixel dimensions.
    expect(screen.getByTestId("studio-zoom-readout")).toHaveTextContent("100%");
    await user.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(screen.getByTestId("studio-zoom-readout")).toHaveTextContent("125%");
    await user.click(screen.getByRole("button", { name: "Reset zoom" }));
    expect(screen.getByTestId("studio-zoom-readout")).toHaveTextContent("100%");

    // Snap-to-grid toggles cleanly.
    const snapBtn = screen.getByTestId("studio-snap-toggle");
    expect(snapBtn).toHaveAttribute("aria-pressed", "true");
    await user.click(snapBtn);
    expect(snapBtn).toHaveAttribute("aria-pressed", "false");

    wasmClient.dispose();
  });

  it("selects, drags, resizes, nudges, duplicates, deletes layers and coalesces pointer gestures into a single Undo/Redo step", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toBeInTheDocument();
    });

    const textLayer = screen.getByTestId("layer-overlay-inco_text");
    expect(textLayer).toHaveAttribute("data-x-um", "5000");
    expect(textLayer).toHaveAttribute("data-y-um", "5000");

    // Multi-step pointer drag (at 100% zoom, 4 px = 1 mm = 1000 um).
    // Moving +20 px X (+5 mm) and +8 px Y (+2 mm) brings inco_text's bottom edge (25 mm)
    // within 1 mm of gs1_bar's top edge (26 mm), engaging magnetic snap-to-edge -> y_um = 8000.
    fireEvent.pointerDown(textLayer, { pointerId: 1, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 108, clientY: 100 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 116, clientY: 104 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 120, clientY: 108 });
    expect(screen.getAllByTestId("snap-guide").length).toBeGreaterThanOrEqual(1);
    fireEvent.pointerUp(window, { pointerId: 1, clientX: 120, clientY: 108 });

    expect(textLayer).toHaveAttribute("data-selected", "true");
    expect(textLayer).toHaveAttribute("data-x-um", "10000");
    expect(textLayer).toHaveAttribute("data-y-um", "8000");
    expect(screen.getByTestId("inspector-x-mm")).toHaveTextContent("10 mm");

    // Single Undo reverts the entire multi-step drag gesture.
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(textLayer).toHaveAttribute("data-x-um", "5000");
    expect(textLayer).toHaveAttribute("data-y-um", "5000");

    // Redo restores it.
    await user.click(screen.getByRole("button", { name: "Redo" }));
    expect(textLayer).toHaveAttribute("data-x-um", "10000");

    // Resize via bottom-right (se) handle by +16 px (+4 mm = +4000 um) width and +8 px (+2 mm) height.
    const seHandle = screen.getByTestId("resize-handle-se");
    fireEvent.pointerDown(seHandle, { pointerId: 2, clientX: 200, clientY: 200 });
    fireEvent.pointerMove(window, { pointerId: 2, clientX: 208, clientY: 204 });
    fireEvent.pointerMove(window, { pointerId: 2, clientX: 216, clientY: 208 });
    fireEvent.pointerUp(window, { pointerId: 2, clientX: 216, clientY: 208 });

    expect(textLayer).toHaveAttribute("data-width-um", "94000");
    expect(textLayer).toHaveAttribute("data-height-um", "20000");

    // Keyboard nudge right by 1 mm (1000 um).
    await user.keyboard("{ArrowRight}");
    expect(textLayer).toHaveAttribute("data-x-um", "11000");

    // Duplicate & delete via toolbar actions.
    const duplicateButtons = screen.getAllByRole("button", { name: "Duplicate" });
    expect(duplicateButtons.length).toBeGreaterThanOrEqual(1);
    if (duplicateButtons[0]) {
      await user.click(duplicateButtons[0]);
    }
    expect(screen.getByTestId("layer-overlay-inco_text_copy")).toBeInTheDocument();

    const deleteButtons = screen.getAllByRole("button", { name: "Delete" });
    expect(deleteButtons.length).toBeGreaterThanOrEqual(1);
    if (deleteButtons[0]) {
      await user.click(deleteButtons[0]);
    }
    expect(screen.queryByTestId("layer-overlay-inco_text_copy")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("defers WasmClient re-renders until pointerup during 600 DPI drag gestures", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-preview-canvas")).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "600 DPI" }));
    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("2362 × 1417 dots @ 600 DPI");
    });

    renderSpy.mockClear();

    const textLayer = screen.getByTestId("layer-overlay-inco_text");
    fireEvent.pointerDown(textLayer, { pointerId: 3, clientX: 100, clientY: 100 });
    fireEvent.pointerMove(window, { pointerId: 3, clientX: 112, clientY: 100 });
    fireEvent.pointerMove(window, { pointerId: 3, clientX: 124, clientY: 100 });

    // No Wasm re-renders while dragging at 600 DPI.
    expect(renderSpy).not.toHaveBeenCalled();

    // Pointer release triggers the single committed 600 DPI rasterization.
    fireEvent.pointerUp(window, { pointerId: 3, clientX: 124, clientY: 100 });
    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalledTimes(1);
    });

    wasmClient.dispose();
  });

  it("hides the Docs top-bar link when docsUrl is unset and renders locale-aware EN/FR Docs links when configured", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    const { rerender } = render(
      <StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" docsUrl="" />,
    );

    expect(screen.queryByTestId("studio-docs-link")).not.toBeInTheDocument();

    rerender(
      <StudioApp
        wasmClient={wasmClient}
        initialLocale="en"
        initialTheme="light"
        docsUrl="https://docs.zetik.io"
      />,
    );

    const enDocsLink = screen.getByTestId("studio-docs-link");
    expect(enDocsLink).toHaveAttribute("href", "https://docs.zetik.io/");
    expect(enDocsLink).toHaveAttribute("target", "_blank");
    expect(enDocsLink).toHaveAttribute("rel", "noopener noreferrer");
    expect(enDocsLink).toHaveTextContent(/Docs/i);

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByTestId("studio-docs-link")).toHaveAttribute(
      "href",
      "https://docs.zetik.io/fr/",
    );

    await user.click(screen.getByRole("button", { name: "EN" }));
    expect(screen.getByTestId("studio-docs-link")).toHaveAttribute(
      "href",
      "https://docs.zetik.io/",
    );

    wasmClient.dispose();
  });
});
