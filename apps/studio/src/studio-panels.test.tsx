import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@zetik/ui";
import type { LabelAuditReport } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";
import { ZplCodeTab } from "./components/right-inspector/ZplCodeTab.js";
import { EMPTY_VARIABLES } from "./lib/erp-variables.js";
import { StudioStoreProvider } from "./store/StudioStoreProvider.js";

describe("@zetik/studio IDE panels reorganization (#285)", () => {
  it("exposes non-truncated Layers | Fragments | Variables | Templates (25) tabs and pins Live Variables beneath the layer stack", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const leftPanel = screen.getByTestId("studio-left-panel");
    const tablist = within(leftPanel).getByRole("tablist");
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent?.trim())).toEqual([
      "Layers",
      "Fragments",
      "Variables",
      "Templates (25)",
    ]);
    for (const tab of tabs) {
      expect(tab.innerHTML).not.toContain("truncate");
    }

    // Layer stack and pinned Live Variables are both visible in the default Layers tab.
    expect(screen.getByTestId("layer-list-item-inco_text")).toBeInTheDocument();
    const liveVars = screen.getByTestId("studio-live-variables");
    expect(liveVars).toBeInTheDocument();

    const lotInput = within(liveVars).getByTestId("live-variable-input-lot");
    expect(lotInput).toHaveValue("LOT2026A");

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    renderSpy.mockClear();
    await user.clear(lotInput);
    await user.type(lotInput, "LOT99Z");

    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalled();
      const lastDataJson = renderSpy.mock.calls.at(-1)?.[1] ?? "";
      expect(lastDataJson).toContain('"lot":"LOT99Z"');
    });

    // Switch locale to French and verify accented, non-truncated tab labels.
    await user.click(screen.getByRole("button", { name: "FR" }));
    const frTabs = within(tablist).getAllByRole("tab");
    expect(frTabs.map((tab) => tab.textContent?.trim())).toEqual([
      "Calques",
      "Fragments",
      "Variables",
      "Gabarits (25)",
    ]);

    wasmClient.dispose();
  });

  it("exposes Inspector | GS1 Audit | ZPL Code tabs and redirects the grade badge click to the inline GS1 Audit tab with no floating drawer", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient({
      overrideAuditLabel: (_doc, options): LabelAuditReport => {
        if (options.dpi === 203) {
          return {
            dpi: 203,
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
          dpi: options.dpi ?? 300,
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
              iso_grade: "F",
            },
          ],
        };
      },
    });

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const rightPanel = screen.getByTestId("studio-right-panel");
    const tablist = within(rightPanel).getByRole("tablist");
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent?.trim())).toEqual([
      "Inspector",
      "GS1 Audit",
      "ZPL Code",
    ]);

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "error");
    });

    await user.click(screen.getByTestId("studio-grade-badge"));
    expect(screen.queryByTestId("studio-diagnostics-drawer")).not.toBeInTheDocument();
    expect(screen.getByTestId("right-panel-tab-audit")).toHaveAttribute("aria-selected", "true");

    const auditPanel = screen.getByTestId("studio-gs1-audit-panel");
    expect(auditPanel).toHaveTextContent("ERROR");
    expect(auditPanel).toHaveTextContent("EU INCO 1169/2011 requires >= 1200 um");
    expect(auditPanel).toHaveTextContent(/Quiet Zone/i);

    // Live DPI switch updates inline GS1 Audit status immediately with icon + text.
    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await waitFor(() => {
      expect(auditPanel).toHaveTextContent("WARNING");
    });
    const renderDiagMessage = await within(auditPanel).findByText(
      "Barcode module promoted to ceiling dot count",
    );
    const renderDiagItem = renderDiagMessage.closest("li");
    expect(renderDiagItem).not.toBeNull();
    expect(renderDiagItem).toHaveTextContent("WARNING");

    wasmClient.dispose();
  });

  it("compiles live ZPL II locally via zetik-wasm in ZPL Code tab with byte length, timing, and clipboard confirmation", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    const wasmClient = createFakeWasmClient();
    const compileSpy = vi.spyOn(wasmClient, "compile");

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });
    // Lazy compilation: ZPL Code tab does not compile until opened.
    expect(compileSpy).not.toHaveBeenCalled();

    await user.click(screen.getByTestId("right-panel-tab-zpl"));

    const zplOutput = await screen.findByTestId("zpl-code-output");
    expect(zplOutput).toHaveTextContent("^XA");
    expect(zplOutput).toHaveTextContent("^XZ");
    expect(compileSpy).toHaveBeenCalledTimes(1);
    expect(compileSpy.mock.calls[0]?.[2]?.target).toBe("zpl2");

    const meta = screen.getByTestId("zpl-code-meta");
    expect(meta).toHaveTextContent(/\d+\s+bytes/);
    expect(meta).toHaveTextContent(/\d+(\.\d+)?\s*ms/);

    // Copy triggers clipboard write and crisp .zetik-icon-swap confirmation.
    const copyBtn = screen.getByTestId("zpl-copy-button");
    await user.click(copyBtn);
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(expect.stringContaining("^XA"));
    });
    expect(copyBtn).toHaveTextContent("Copied");
    expect(copyBtn.querySelector(".zetik-icon-swap")).toBeInTheDocument();

    // Switching DPI recompiles live ZPL II.
    compileSpy.mockClear();
    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await waitFor(() => {
      expect(compileSpy).toHaveBeenCalledTimes(1);
      expect(compileSpy.mock.calls[0]?.[2]?.dpi).toBe(203);
    });

    wasmClient.dispose();
  });

  it("surfaces clipboard write failures honestly instead of showing Copied", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockRejectedValue(new Error("Clipboard blocked"));
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    const wasmClient = createFakeWasmClient();
    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    await user.click(screen.getByTestId("right-panel-tab-zpl"));
    await screen.findByTestId("zpl-code-output");

    const copyBtn = screen.getByTestId("zpl-copy-button");
    await user.click(copyBtn);

    await waitFor(() => {
      expect(screen.getByTestId("zpl-copy-error")).toBeInTheDocument();
    });
    expect(copyBtn).not.toHaveTextContent("Copied");

    wasmClient.dispose();
  });

  it("keeps DLC Formula Wizard and SKU Data Stepping as keyboard-accessible collapsible sections inside Inspector and preserves locked fragment blocking", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="dark" />);

    const formulaToggle = screen.getByTestId("inspector-toggle-formula");
    const dataToggle = screen.getByTestId("inspector-toggle-data");
    expect(formulaToggle).toHaveAttribute("aria-expanded", "false");
    expect(dataToggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("dlc-wizard-expression")).not.toBeInTheDocument();

    // Open via keyboard Enter / Space.
    formulaToggle.focus();
    await user.keyboard("{Enter}");
    expect(formulaToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("dlc-wizard-expression")).toBeInTheDocument();

    dataToggle.focus();
    await user.keyboard(" ");
    expect(dataToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByLabelText("Paste CSV or JSON catalog")).toBeInTheDocument();

    // Insert locked Legal Address fragment -> fields inside DLC Formula Wizard stay disabled.
    await user.click(screen.getByTestId("left-panel-tab-fragments"));
    const legalCard = screen.getByTestId("master-fragment-legal_address");
    await user.click(within(legalCard).getByTestId("fragment-insert-legal_address"));
    const lockedFrame = await screen.findByTestId("layer-overlay-legal_address/frame");
    await user.click(lockedFrame);

    expect(screen.getByTestId("inspector-locked-fragment-banner")).toBeInTheDocument();
    expect(screen.getByLabelText("Formula type")).toBeDisabled();

    // Collapse via click; disclosure trigger stays interactive even when layer is locked.
    fireEvent.click(formulaToggle);
    expect(formulaToggle).toHaveAttribute("aria-expanded", "false");

    wasmClient.dispose();
  });

  it("uses properly accented French labels across Studio right-inspector tabs and dictionaries", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="fr" initialTheme="dark" />);

    const rightPanel = screen.getByTestId("studio-right-panel");
    const tablist = within(rightPanel).getByRole("tablist");
    expect(within(tablist).getAllByRole("tab").map((tab) => tab.textContent?.trim())).toEqual([
      "Inspecteur",
      "Audit GS1",
      "Code ZPL",
    ]);

    expect(screen.getByTestId("inspector-toggle-formula")).toHaveTextContent(/Formule DLC/i);
    expect(screen.getByTestId("inspector-toggle-data")).toHaveTextContent(/Données \/ SKU/i);

    await user.click(screen.getByTestId("right-panel-tab-zpl"));
    await screen.findByTestId("zpl-code-output");
    expect(screen.getByTestId("zpl-code-meta")).toHaveTextContent(/\d+\s+octets/);

    wasmClient.dispose();
  });

  it("forwards an explicit referenceDate prop in ZplCodeTab and exposes a frozen EMPTY_VARIABLES fallback", async () => {
    expect(Object.isFrozen(EMPTY_VARIABLES)).toBe(true);
    expect(Object.keys(EMPTY_VARIABLES)).toEqual([]);

    const wasmClient = createFakeWasmClient();
    const compileSpy = vi.spyOn(wasmClient, "compile");

    render(
      <I18nProvider initialLocale="en">
        <StudioStoreProvider>
          <ZplCodeTab client={wasmClient} referenceDate="2027-01-15" />
        </StudioStoreProvider>
      </I18nProvider>,
    );

    await waitFor(() => {
      expect(compileSpy).toHaveBeenCalledTimes(1);
    });
    expect(compileSpy.mock.calls[0]?.[2]?.reference_date).toBe("2027-01-15");

    wasmClient.dispose();
  });
});
