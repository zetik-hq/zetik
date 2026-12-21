import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type LabelDocument,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";
import { createInMemoryPersistence } from "./lib/indexeddb.js";
import { encodeIrHandoffPayload } from "./lib/ir-handoff.js";
import { getTemplateById } from "./lib/templates-catalog.js";

function createAlternateDocument(id: string, widthUm: number, heightUm: number): LabelDocument {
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

describe("@zetik/studio ?template=<id> deep-link startup integration", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  });

  it("loads a valid bundled template from ?template=<id> with localized title and zero network calls", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const xhrOpenSpy = vi.spyOn(XMLHttpRequest.prototype, "open");
    const persistence = createInMemoryPersistence();
    const expected = getTemplateById("logistics-gs1-a5-pallet");
    expect(expected).toBeDefined();

    window.history.replaceState(null, "", "/?template=logistics-gs1-a5-pallet");
    const wasmClient = createFakeWasmClient();

    const { unmount } = render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "148");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "210");
      expect(screen.getByTestId("studio-document-name")).toHaveTextContent(
        expected?.title.en ?? "",
      );
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("@ 300 DPI");
    });

    expect(screen.queryByTestId("studio-template-warning")).not.toBeInTheDocument();
    expect(window.location.search).toBe("?template=logistics-gs1-a5-pallet");
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(xhrOpenSpy).not.toHaveBeenCalled();

    unmount();
    wasmClient.dispose();

    // French startup locale loads the French title of the same template.
    const wasmClientFr = createFakeWasmClient();
    render(
      <StudioApp
        wasmClient={wasmClientFr}
        persistence={persistence}
        initialLocale="fr"
        initialTheme="dark"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-document-name")).toHaveTextContent(
        expected?.title.fr ?? "",
      );
    });
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(xhrOpenSpy).not.toHaveBeenCalled();

    wasmClientFr.dispose();
  });

  it("applies the template target DPI and ignores stale saved active drafts and datasets", async () => {
    const persistence = createInMemoryPersistence();
    const staleDoc = createAlternateDocument(
      "0195f2c0-7a1b-7000-8000-000000000011",
      90_000,
      40_000,
    );
    await persistence.saveDraft({
      id: "draft-stale",
      name: "Old Saved Draft",
      document: staleDoc,
      sampleData: SAMPLE_LABEL_DATA,
      dpi: 600,
      updatedAt: 1000,
    });
    await persistence.setActiveDraftId("draft-stale");
    await persistence.saveDataset({
      id: "ds-unrelated",
      name: "unrelated.csv",
      format: "csv",
      rows: [{ product_title: "WRONG DATASET OVERRIDE", gtin: "03456789012340" }],
      updatedAt: 1000,
    });

    window.history.replaceState(null, "", "/?template=logistics-case-itf14");
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "150");
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("@ 203 DPI");
    });

    const lastCallData = renderSpy.mock.calls.at(-1)?.[1] as Record<string, unknown> | undefined;
    expect(lastCallData?.["product_title"]).not.toBe("WRONG DATASET OVERRIDE");

    // Existing saved draft remains intact in IndexedDB.
    expect(await persistence.getDraft("draft-stale")).not.toBeNull();
    wasmClient.dispose();
  });

  it("gives valid #ir= strict precedence over valid and unknown ?template= and clears both on handoff", async () => {
    const persistence = createInMemoryPersistence();
    const handoffDoc = createAlternateDocument(
      "0195f2c0-7a1b-7000-8000-000000000099",
      75_000,
      45_000,
    );
    const hash = await encodeIrHandoffPayload({
      document: handoffDoc,
      sampleData: SAMPLE_LABEL_DATA,
      name: "Checker Precedence Label",
    });

    window.history.replaceState(
      null,
      "",
      `/?keep=1&template=logistics-gs1-a5-pallet${hash}`,
    );
    const wasmClient1 = createFakeWasmClient();

    const { unmount } = render(
      <StudioApp
        wasmClient={wasmClient1}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "75");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "45");
      expect(screen.getByTestId("studio-document-name")).toHaveTextContent(
        "Checker Precedence Label",
      );
    });

    expect(screen.queryByTestId("studio-template-warning")).not.toBeInTheDocument();
    expect(screen.getByTestId("studio-persistence-notice")).toHaveTextContent(
      "Loaded label from #ir= handoff and saved locally.",
    );
    expect(window.location.hash).toBe("");
    expect(window.location.search).toBe("?keep=1");

    unmount();
    wasmClient1.dispose();

    // Reloading preserves the #ir= draft without reverting to ?template=.
    const wasmClient2 = createFakeWasmClient();
    const { unmount: unmount2 } = render(
      <StudioApp
        wasmClient={wasmClient2}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );
    await waitFor(() => {
      expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "75");
      expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "45");
    });
    unmount2();
    wasmClient2.dispose();

    // Valid #ir= with an unknown ?template= also suppresses the fallback warning.
    window.history.replaceState(null, "", `/?template=stale-unknown-id${hash}`);
    const wasmClient3 = createFakeWasmClient();
    render(
      <StudioApp
        wasmClient={wasmClient3}
        persistence={persistence}
        initialLocale="fr"
        initialTheme="dark"
      />,
    );
    await waitFor(() => {
      expect(screen.getByTestId("studio-document-name")).toHaveTextContent(
        "Checker Precedence Label",
      );
    });
    expect(screen.getByTestId("studio-persistence-notice")).toHaveTextContent(
      "Étiquette chargée depuis #ir= et sauvegardée localement.",
    );
    expect(screen.queryByTestId("studio-template-warning")).not.toBeInTheDocument();
    wasmClient3.dispose();
  });

  it("keeps #ir= precedence when #ir= is malformed alongside a valid ?template=", async () => {
    const persistence = createInMemoryPersistence();
    window.history.replaceState(
      null,
      "",
      "/?template=logistics-gs1-a5-pallet#ir=***corrupt-payload***",
    );
    const wasmClient = createFakeWasmClient();

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-persistence-error")).toBeInTheDocument();
    });
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    expect(screen.queryByTestId("studio-template-warning")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("falls back to the default template with a localized, keyboard-dismissible non-blocking notice on unknown ?template=", async () => {
    const user = userEvent.setup();
    const persistence = createInMemoryPersistence();
    await persistence.saveDraft({
      id: "draft-prev",
      name: "Previous Draft",
      document: createAlternateDocument(
        "0195f2c0-7a1b-7000-8000-000000000022",
        80_000,
        50_000,
      ),
      sampleData: SAMPLE_LABEL_DATA,
      dpi: 203,
      updatedAt: 1000,
    });
    await persistence.setActiveDraftId("draft-prev");

    window.history.replaceState(null, "", "/?template=stale-unknown-id");
    const wasmClient = createFakeWasmClient();

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="en"
        initialTheme="dark"
      />,
    );

    const notice = await screen.findByTestId("studio-template-warning");
    expect(notice).toHaveAttribute("role", "status");
    expect(notice).toHaveAttribute("aria-live", "polite");
    expect(notice).toHaveAttribute("data-reason", "unknown");
    expect(notice).toHaveTextContent(
      "Unknown template requested in URL. Loaded the default label template instead.",
    );
    expect(notice).not.toHaveTextContent("stale-unknown-id");
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    expect(screen.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "60");

    // Switching language updates the visible notice live with proper French accents.
    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(notice).toHaveTextContent(
      "Modèle inconnu demandé dans l'URL. Le modèle d'étiquette par défaut a été chargé.",
    );

    // Dismiss button is keyboard-accessible.
    const dismissButton = screen.getByTestId("studio-template-warning-dismiss");
    dismissButton.focus();
    expect(dismissButton).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("studio-template-warning")).not.toBeInTheDocument();

    wasmClient.dispose();
  });

  it("never injects markup or fetches remote URLs on malformed ?template= values and shows a localized FR warning", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const persistence = createInMemoryPersistence();
    const xssPayload = "<img src=x onerror=alert(1)>";
    window.history.replaceState(
      null,
      "",
      `/?template=${encodeURIComponent(xssPayload)}`,
    );
    const wasmClient = createFakeWasmClient();

    render(
      <StudioApp
        wasmClient={wasmClient}
        persistence={persistence}
        initialLocale="fr"
        initialTheme="light"
      />,
    );

    const notice = await screen.findByTestId("studio-template-warning");
    expect(notice).toHaveAttribute("role", "status");
    expect(notice).toHaveAttribute("data-reason", "malformed");
    expect(notice).toHaveTextContent(
      "Paramètre de modèle invalide dans l'URL. Le modèle d'étiquette par défaut a été chargé.",
    );
    expect(notice.querySelector("img")).toBeNull();
    expect(notice.textContent).not.toContain("<img");
    expect(screen.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    expect(fetchSpy).not.toHaveBeenCalled();

    wasmClient.dispose();
  });
});
