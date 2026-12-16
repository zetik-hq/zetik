import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import type { LabelAuditReport, LabelDocument } from "@zetik/wasm-client";
import { StudioApp } from "../../App.js";
import { createStudioStore } from "../../store/studio-store.js";

describe("@zetik/studio Right Inspector (#40)", () => {
  it("edits layer mm geometry, rotation, typography, and barcode target module in exact integer micrometers", async () => {
    const user = userEvent.setup();
    const store = createStudioStore();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(
      <StudioApp
        wasmClient={wasmClient}
        store={store}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toBeInTheDocument();
    });

    // Select rich_text layer.
    await user.click(screen.getByTestId("layer-overlay-inco_text"));

    // Edit X coordinate to 12.345 mm -> exact 12345 um without floating-point drift.
    const xInput = screen.getByLabelText("X (mm)");
    await user.clear(xInput);
    await user.type(xInput, "12.345");
    fireEvent.blur(xInput);

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toHaveAttribute(
        "data-x-um",
        "12345",
      );
    });
    expect(screen.getByTestId("inspector-x-mm")).toHaveTextContent("12.345 mm");

    // Edit rotation to 90 deg, font family to OCR-B, font size to 2.5 mm, alignment to center.
    await user.selectOptions(screen.getByLabelText("Rotation"), "90");
    await user.selectOptions(screen.getByLabelText("Font family"), "OCR-B");

    const fontSizeInput = screen.getByLabelText("Font size (mm)");
    await user.clear(fontSizeInput);
    await user.type(fontSizeInput, "2.5");
    fireEvent.blur(fontSizeInput);

    await user.selectOptions(screen.getByLabelText("Alignment"), "center");

    const updatedTextLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(updatedTextLayer?.type).toBe("rich_text");
    if (updatedTextLayer?.type === "rich_text") {
      expect(updatedTextLayer.x_um).toBe(12_345);
      expect(updatedTextLayer.rotation).toBe(90);
      expect(updatedTextLayer.font_family).toBe("OCR-B");
      expect(updatedTextLayer.font_size_um).toBe(2_500);
      expect(updatedTextLayer.align).toBe("center");
    }

    // Select barcode_1d layer and edit target_module_um to 0.375 mm (375 um).
    await user.click(screen.getByTestId("layer-overlay-gs1_bar"));
    const moduleInput = screen.getByLabelText("Module width (mm)");
    await user.clear(moduleInput);
    await user.type(moduleInput, "0.375");
    fireEvent.blur(moduleInput);

    const updatedBarcode = store
      .getState()
      .document.layers.find((l) => l.layer_id === "gs1_bar");
    expect(updatedBarcode?.type).toBe("barcode_1d");
    if (updatedBarcode?.type === "barcode_1d") {
      expect(updatedBarcode.target_module_um).toBe(375);
    }

    await waitFor(() => {
      const lastCall = renderSpy.mock.calls.at(-1);
      expect(lastCall).toBeDefined();
      const sentDoc = JSON.parse(lastCall?.[0] ?? "{}") as LabelDocument;
      const sentBarcode = sentDoc.layers.find((l) => l.layer_id === "gs1_bar");
      expect(sentBarcode?.type === "barcode_1d" ? sentBarcode.target_module_um : null).toBe(375);
    });

    wasmClient.dispose();
  });

  it("enforces EU INCO 1.2 mm / 0.9 mm legal floor controls and displays a blocking Safety Red alert on violation", async () => {
    const user = userEvent.setup();
    const store = createStudioStore();
    const wasmClient = createFakeWasmClient();

    render(
      <StudioApp
        wasmClient={wasmClient}
        store={store}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("layer-overlay-inco_text"));

    // Change EU INCO allergen language and emphasis style.
    await user.selectOptions(screen.getByLabelText("INCO allergen language"), "de");
    await user.selectOptions(screen.getByLabelText("Allergen emphasis"), "bold_underline");

    const textLayer = store.getState().document.layers.find((l) => l.layer_id === "inco_text");
    expect(textLayer?.type === "rich_text" ? textLayer.inco_formatter : null).toEqual({
      language: "de",
      emphasis: "bold_underline",
    });

    // Lower font size to 1.0 mm (1000 um) under Standard 1.2 mm profile -> Safety Red alert appears.
    const fontSizeInput = screen.getByLabelText("Font size (mm)");
    await user.clear(fontSizeInput);
    await user.type(fontSizeInput, "1.0");
    fireEvent.blur(fontSizeInput);

    await waitFor(() => {
      const alert = screen.getByTestId("inco-legal-floor-alert");
      expect(alert).toBeInTheDocument();
      expect(alert).toHaveAttribute("role", "alert");
      expect(alert).toHaveTextContent(/1200 um|1\.2 mm/i);
    });

    // Switch validation profile to Small Package (< 80 cm², 0.9 mm floor) -> 1.0 mm becomes compliant.
    await user.selectOptions(
      screen.getByLabelText("EU INCO legal floor profile"),
      "small_package_inco_900um",
    );

    await waitFor(() => {
      expect(screen.queryByTestId("inco-legal-floor-alert")).not.toBeInTheDocument();
    });

    wasmClient.dispose();
  });

  it("generates valid zetik-expr DSL in the visual DLC formula wizard and applies it to the selected layer", async () => {
    const user = userEvent.setup();
    const store = createStudioStore();
    const wasmClient = createFakeWasmClient();

    render(
      <StudioApp
        wasmClient={wasmClient}
        store={store}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("layer-overlay-inco_text")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("layer-overlay-inco_text"));
    await user.click(screen.getByRole("tab", { name: "Formula" }));

    // Configure DLC date: +14 days, end of month, previous business day (FR).
    const offsetInput = screen.getByLabelText("Offset");
    await user.clear(offsetInput);
    await user.type(offsetInput, "14");

    await user.click(screen.getByLabelText("Snap to end of month"));
    await user.selectOptions(screen.getByLabelText("Weekend / holiday rule"), "previous_business_day");
    await user.selectOptions(screen.getByLabelText("Holiday calendar"), "FR");

    expect(screen.getByTestId("dlc-wizard-expression")).toHaveTextContent(
      'concat("DLC: ", roll_business_day(end_of_month(date_add(today(), 14, "days")), "FR", "previous"))',
    );
    expect(screen.getByTestId("dlc-wizard-preview")).toHaveTextContent(/DLC: \d{4}-\d{2}-\d{2}/);

    // Apply expression to selected rich_text layer.
    await user.click(screen.getByRole("button", { name: "Apply to layer" }));

    const updatedLayer = store
      .getState()
      .document.layers.find((l) => l.layer_id === "inco_text");
    expect(updatedLayer?.type === "rich_text" ? updatedLayer.text_expr : "").toBe(
      'concat("DLC: ", roll_business_day(end_of_month(date_add(today(), 14, "days")), "FR", "previous"))',
    );

    // Save a price/kg formula as a computed variable.
    await user.selectOptions(screen.getByLabelText("Formula type"), "price_per_kg");
    expect(screen.getByTestId("dlc-wizard-expression")).toHaveTextContent(
      'concat(div(price_eur * 1000, net_weight_g, 2, "half_up"), " EUR/kg")',
    );
    await user.click(screen.getByRole("button", { name: "Save computed" }));
    expect(store.getState().document.computed?.["dlc_formula"]).toBe(
      'concat(div(price_eur * 1000, net_weight_g, 2, "half_up"), " EUR/kg")',
    );

    wasmClient.dispose();
  });

  it("imports a 220-SKU JSON catalog, steps across rows, batch-audits errors, and jumps directly to flagged error rows", async () => {
    const user = userEvent.setup();
    const store = createStudioStore();
    const wasmClient = createFakeWasmClient();

    // Flag SKU-0018 and SKU-0181 as 1.2 mm EU INCO legal-floor overflows.
    const baseAudit = wasmClient.auditLabel.bind(wasmClient);
    wasmClient.auditLabel = async (docJson, dataJson = "{}", opts = {}): Promise<LabelAuditReport> => {
      const parsed = JSON.parse(dataJson) as Record<string, unknown>;
      if (parsed["sku"] === "SKU-0018" || parsed["sku"] === "SKU-0181") {
        return {
          dpi: opts.dpi ?? 300,
          dot_pitch_nm: 84_667,
          page_count: 1,
          is_valid: false,
          iso_grade: "F",
          ir_validation: {
            profile: opts.validation_profile ?? "standard",
            diagnostics: [
              {
                severity: "error",
                code: "inco_font_size_below_legal_floor",
                layer_id: "inco_text",
                path: "layers.inco_text.auto_shrink_min_um",
                message: "EU INCO 1169/2011 1.2 mm legal floor overflow on long ingredients",
              },
            ],
          },
          render_diagnostics: [],
          barcodes: [],
        };
      }
      return baseAudit(docJson, dataJson, opts);
    };

    render(
      <StudioApp
        wasmClient={wasmClient}
        store={store}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await user.click(screen.getByRole("tab", { name: "Data / SKUs" }));

    const catalog = Array.from({ length: 220 }, (_, i) => ({
      sku: `SKU-${String(i + 1).padStart(4, "0")}`,
      gtin: "03456789012340",
      lot: `LOT${i + 1}`,
      ingredients: i === 17 || i === 180 ? "Extremely long allergen list overflow" : "Wheat, milk",
    }));

    const pasteBox = screen.getByLabelText("Paste CSV or JSON catalog");
    fireEvent.change(pasteBox, { target: { value: JSON.stringify(catalog) } });
    await user.click(screen.getByRole("button", { name: "Import catalog" }));

    expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("1 / 220");
    expect(store.getState().sampleData["sku"]).toBe("SKU-0001");

    // Step forward and backward.
    await user.click(screen.getByRole("button", { name: "Next SKU" }));
    expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("2 / 220");
    expect(store.getState().sampleData["sku"]).toBe("SKU-0002");

    await user.click(screen.getByRole("button", { name: "Previous SKU" }));
    expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("1 / 220");

    // Run batch audit across all 220 SKUs.
    await user.click(screen.getByRole("button", { name: "Audit all SKUs" }));

    await waitFor(() => {
      expect(screen.getByTestId("sku-audit-summary")).toHaveTextContent("2 errors");
    });

    // Jump directly to first flagged error row (SKU-0018).
    await user.click(screen.getByRole("button", { name: "Next error row" }));
    expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("18 / 220");
    expect(store.getState().sampleData["sku"]).toBe("SKU-0018");

    // Jump to second flagged error row (SKU-0181).
    await user.click(screen.getByRole("button", { name: "Next error row" }));
    expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("181 / 220");
    expect(store.getState().sampleData["sku"]).toBe("SKU-0181");

    // Blocking Safety Red alert is visible for the active error SKU.
    await waitFor(() => {
      expect(screen.getByTestId("inco-legal-floor-alert")).toBeInTheDocument();
    });

    wasmClient.dispose();
  });
});
