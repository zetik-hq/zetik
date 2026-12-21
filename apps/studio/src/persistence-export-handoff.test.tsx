import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type LabelDocument,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";
import type { BinaryDownloader } from "./lib/exporters.js";
import { createInMemoryPersistence } from "./lib/indexeddb.js";
import { encodeIrHandoffPayload } from "./lib/ir-handoff.js";
import { serializeCanonicalZetikJson } from "./lib/zetik-file.js";

function createAlternateDocument(id: string, widthUm = 80_000, heightUm = 50_000): LabelDocument {
  return {
    ...structuredClone(SAMPLE_LABEL_DOCUMENT),
    id,
    canvas: {
      ...SAMPLE_LABEL_DOCUMENT.canvas,
      width_um: widthUm,
      height_um: heightUm,
    },
  };
}

describe("@zetik/studio #41 persistence, .zetik.json import/export, printer/PDF export & #ir= handoff", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("persists label drafts, Master Fragments, and datasets across full reloads via persistence adapter", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    await persistence.saveDataset({
      id: "ds-1",
      name: "eu-dairy-batch.csv",
      format: "csv",
      rows: [{ gtin: "03456789012340", lot: "LOT2026B" }],
      updatedAt: 1000,
    });

    const wasmClient1 = createFakeWasmClient();
    const { unmount } = render(
      <StudioApp
        wasmClient={wasmClient1}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    // Switch to 203 DPI and open Drafts dialog to save named draft + a Master Fragment.
    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await user.click(screen.getByTestId("studio-drafts-button"));

    const nameInput = screen.getByTestId("draft-name-input");
    await user.clear(nameInput);
    await user.type(nameInput, "Cold Chain Pallet 203");
    await user.click(screen.getByTestId("save-draft-button"));

    await waitFor(() => {
      expect(within(screen.getByTestId("drafts-list")).getByText("Cold Chain Pallet 203")).toBeInTheDocument();
    });

    // Save current layers as a Master Fragment and check Datasets tab.
    await user.click(screen.getByRole("tab", { name: /Fragments/i }));
    await user.click(screen.getByTestId("save-fragment-button"));
    await waitFor(() => {
      expect(screen.getByTestId("fragments-list")).toHaveTextContent("Cold Chain Pallet 203");
    });

    await user.click(screen.getByRole("tab", { name: /Datasets/i }));
    expect(screen.getByTestId("datasets-list")).toHaveTextContent("eu-dairy-batch.csv");

    unmount();
    wasmClient1.dispose();

    // Simulate a full page reload with a fresh StudioApp instance sharing the same IndexedDB persistence.
    const wasmClient2 = createFakeWasmClient();
    render(
      <StudioApp
        wasmClient={wasmClient2}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("800 × 480 dots @ 203 DPI");
    });

    await user.click(screen.getByTestId("studio-drafts-button"));
    expect(screen.getByTestId("draft-name-input")).toHaveValue("Cold Chain Pallet 203");
    wasmClient2.dispose();
  });

  it("imports valid .zetik.json files, rejects invalid ones with schema feedback, and exports canonical .zetik.json", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    const wasmClient = createFakeWasmClient();
    const downloader: BinaryDownloader = vi.fn();

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        binaryDownloader={downloader}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    });

    // Export canonical .zetik.json locally.
    await user.click(screen.getByTestId("studio-save-json-button"));
    expect(downloader).toHaveBeenCalledTimes(1);
    const [exportedBytes, exportedFilename, exportedMime] = (
      downloader as ReturnType<typeof vi.fn>
    ).mock.calls[0] as [Uint8Array, string, string];
    expect(exportedFilename).toMatch(/\.zetik\.json$/);
    expect(exportedMime).toBe("application/json;charset=utf-8");
    const exportedJson = JSON.parse(new TextDecoder().decode(exportedBytes)) as Record<
      string,
      unknown
    >;
    expect(exportedJson["ir_version"]).toBe("1.0");

    // Import an invalid .zetik.json file -> shows schema error without replacing canvas.
    const fileInput = screen.getByTestId("studio-import-file-input") as HTMLInputElement;
    const badFile = new File([JSON.stringify({ ir_version: "2.0" })], "broken.zetik.json", {
      type: "application/json",
    });
    fireEvent.change(fileInput, { target: { files: [badFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("studio-persistence-error")).toHaveTextContent(/ir_version/i);
    });
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");

    // Import a valid 80x50 mm .zetik.json file -> updates canvas immediately.
    const validDoc = createAlternateDocument("0195f2c0-7a1b-7000-8000-000000000077", 80_000, 50_000);
    const goodFile = new File([serializeCanonicalZetikJson(validDoc)], "eu-battery.zetik.json", {
      type: "application/json",
    });
    fireEvent.change(fileInput, { target: { files: [goodFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "80");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "50");
    });

    wasmClient.dispose();
  });

  it("exports ZPL II, TSPL2, SBPL, DPL, and PDF/A-2b (single & A4 multi-up) via WasmClient.compile()", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    const wasmClient = createFakeWasmClient();
    const compileSpy = vi.spyOn(wasmClient, "compile");
    const downloader: BinaryDownloader = vi.fn();

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        binaryDownloader={downloader}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-export-button")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("studio-export-button"));
    expect(screen.getByTestId("studio-export-dialog")).toBeInTheDocument();

    // Configure ZPL II with copies=2, force_full_raster=true, and compile.
    const copiesInput = screen.getByTestId("export-copies-input");
    await user.clear(copiesInput);
    await user.type(copiesInput, "2");
    await user.click(screen.getByTestId("export-force-raster-switch"));
    await user.click(screen.getByTestId("export-submit-button"));

    await waitFor(() => {
      expect(compileSpy).toHaveBeenCalledTimes(1);
    });
    expect(compileSpy.mock.calls[0]?.[2]).toMatchObject({
      target: "zpl2",
      dpi: 300,
      copies: 2,
      force_full_raster: true,
    });

    // Switch to PDF/A-2b A4 Multi-up and compile.
    await user.selectOptions(screen.getByTestId("export-target-select"), "pdf_a2b");
    await user.click(screen.getByTestId("export-pdf-multiup-radio"));
    await user.click(screen.getByTestId("export-submit-button"));

    await waitFor(() => {
      expect(compileSpy).toHaveBeenCalledTimes(2);
    });
    expect(compileSpy.mock.calls[1]?.[2]).toMatchObject({
      target: "pdf_a2b",
      sheet_layout: {
        page_width_um: 210_000,
        page_height_um: 297_000,
        columns: 2,
        rows: 4,
      },
    });
    expect(downloader).toHaveBeenCalledTimes(2);
    expect((downloader as ReturnType<typeof vi.fn>).mock.calls[1]?.[1]).toMatch(
      /-a4-multiup\.pdf$/,
    );

    wasmClient.dispose();
  });

  it("decodes a valid #ir= handoff hash on startup, clears the hash, and preserves the draft across reload", async () => {
    const persistence = createInMemoryPersistence();
    const handoffDoc = createAlternateDocument(
      "0195f2c0-7a1b-7000-8000-000000000088",
      75_000,
      45_000,
    );
    const hash = await encodeIrHandoffPayload({
      document: handoffDoc,
      sampleData: SAMPLE_LABEL_DATA,
      name: "Sunrise 2027 Checker Import",
    });
    window.history.replaceState(null, "", `/${hash}`);

    const wasmClient1 = createFakeWasmClient();
    const { unmount } = render(
      <StudioApp
        wasmClient={wasmClient1}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "75");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "45");
    });

    // Hash is cleanly cleared after loading and saving into IndexedDB.
    expect(window.location.hash).toBe("");

    unmount();
    wasmClient1.dispose();

    // Reloading with empty hash restores the persisted handoff draft from IndexedDB.
    const wasmClient2 = createFakeWasmClient();
    render(
      <StudioApp
        wasmClient={wasmClient2}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "75");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "45");
    });

    wasmClient2.dispose();
  });

  it("shows a dismissible error banner for malformed #ir= hashes without crashing Studio", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    const wasmClient = createFakeWasmClient();

    window.history.replaceState(null, "", "/#ir=***corrupt-payload***");

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-persistence-error")).toBeInTheDocument();
    });
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");

    await user.click(screen.getByTestId("studio-persistence-error-dismiss"));
    expect(screen.queryByTestId("studio-persistence-error")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("autosaves fresh sessions without manual Save Draft and persists Master Fragments, CSV datasets, and ERP variable required flags across reloads", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    const wasmClient1 = createFakeWasmClient();

    const { unmount } = render(
      <StudioApp
        wasmClient={wasmClient1}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("GS1 Grade A");
    });

    // 1. Edit on a fresh session (no manual Save Draft click): switch to 600 DPI.
    await user.click(screen.getByRole("button", { name: "600 DPI" }));

    // 2. Author & lock a custom Master Fragment and insert it onto the canvas.
    await user.click(screen.getByRole("tab", { name: /Fragments/i }));
    await user.click(screen.getByTestId("fragment-new-toggle"));
    await user.type(screen.getByLabelText(/Fragment name/i), "EU Cold Chain");
    await user.type(screen.getByLabelText(/Alias/i), "eu_cold_chain");
    await user.type(screen.getByLabelText(/Text content/i), "KEEP +2C");
    await user.click(screen.getByTestId("fragment-create-submit"));

    const fragCard = await screen.findByTestId("master-fragment-eu_cold_chain");
    await user.click(within(fragCard).getByTestId("fragment-lock-eu_cold_chain"));
    await user.click(within(fragCard).getByTestId("fragment-insert-eu_cold_chain"));
    expect(await screen.findByTestId("layer-overlay-eu_cold_chain/frame")).toBeInTheDocument();

    // 3. Define an optional (required = false) ERP variable and verify flag survives tab switch.
    await user.click(screen.getByRole("tab", { name: /Variables/i }));
    await user.click(screen.getByTestId("variable-new-toggle"));
    await user.type(screen.getByLabelText(/Variable name/i), "batch_note");
    await user.type(screen.getByLabelText(/Sample value/i), "FRAGILE");
    const requiredCheckbox = screen.getByLabelText(/Required/i) as HTMLInputElement;
    expect(requiredCheckbox.checked).toBe(true);
    await user.click(requiredCheckbox);
    expect(requiredCheckbox.checked).toBe(false);
    await user.click(screen.getByTestId("variable-save-submit"));

    const varRow = await screen.findByTestId("erp-variable-batch_note");
    expect(varRow).not.toHaveTextContent("*");

    // Switch away to Layers tab and back to Variables -> optional flag persists.
    await user.click(screen.getByRole("tab", { name: /Layers/i }));
    await user.click(screen.getByRole("tab", { name: /Variables/i }));
    expect(screen.getByTestId("erp-variable-batch_note")).not.toHaveTextContent("*");

    // 4. Import a CSV dataset in the Right Inspector Data/SKUs collapsible section.
    await user.click(screen.getByTestId("inspector-toggle-data"));
    await user.click(screen.getByRole("button", { name: /Sample Batch/i }));
    await waitFor(() => {
      expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("1 / ");
    });

    // Wait for debounced autosave + IndexedDB sync to flush all edits.
    await waitFor(
      async () => {
        const savedId = await persistence.getActiveDraftId();
        expect(savedId).not.toBeNull();
        const savedDraft = savedId ? await persistence.getDraft(savedId) : null;
        expect(savedDraft?.dpi).toBe(600);
        expect(
          savedDraft?.document.layers.some((l) => l.layer_id === "eu_cold_chain/frame"),
        ).toBe(true);
        expect(savedDraft?.variableRequiredFlags?.batch_note).toBe(false);
        expect((await persistence.listFragments()).some((f) => f.alias === "eu_cold_chain")).toBe(
          true,
        );
        expect((await persistence.listDatasets()).length).toBeGreaterThanOrEqual(1);
      },
      { timeout: 3_000 },
    );

    unmount();
    wasmClient1.dispose();

    // 5. Simulate full page reload with a brand-new StudioApp sharing the same persistence adapter.
    const wasmClient2 = createFakeWasmClient();
    render(
      <StudioApp
        wasmClient={wasmClient2}
        persistence={persistence}
        initialLocale="en"
        initialTheme="light"
      />,
    );

    // Fresh-session edit (600 DPI + inserted fragment layer) survived without manual Save Draft!
    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("@ 600 DPI");
      expect(screen.getByTestId("layer-overlay-eu_cold_chain/frame")).toBeInTheDocument();
    });

    // Master Fragment restored in Fragments tab with lock state preserved.
    await user.click(screen.getByRole("tab", { name: /Fragments/i }));
    const restoredFrag = await screen.findByTestId("master-fragment-eu_cold_chain");
    expect(within(restoredFrag).getByTestId("fragment-lock-eu_cold_chain")).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    // Optional ERP variable required=false flag survived full reload.
    await user.click(screen.getByRole("tab", { name: /Variables/i }));
    const restoredVar = await screen.findByTestId("erp-variable-batch_note");
    expect(restoredVar).not.toHaveTextContent("*");

    // Imported CSV dataset restored in Data/SKUs collapsible section and loadable from DraftsDialog.
    await user.click(screen.getByTestId("inspector-toggle-data"));
    await waitFor(() => {
      expect(screen.getByTestId("sku-position-readout")).toHaveTextContent("1 / ");
    });

    await user.click(screen.getByTestId("studio-drafts-button"));
    await user.click(screen.getByRole("tab", { name: /Datasets/i }));
    expect(screen.getByTestId("datasets-list")).toHaveTextContent("sample-erp.csv");
    const persistedDatasets = await persistence.listDatasets();
    const firstDatasetId = persistedDatasets[0]?.id;
    expect(firstDatasetId).toBeDefined();
    await user.click(screen.getByTestId(`dataset-load-${firstDatasetId}`));

    wasmClient2.dispose();
  });
});
