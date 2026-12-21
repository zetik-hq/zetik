import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  IR_HANDOFF_PREFIX,
  MAX_LEGACY_STREAM_BYTES,
  decodeIrHandoffFragment,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "../App.js";

describe("@zetik/web-portal Zetik Playground (/playground & /fr/playground)", () => {
  let fetchSpy: ReturnType<typeof vi.spyOn> | null = null;

  beforeEach(() => {
    window.history.replaceState(null, "", "/playground");
    if (typeof globalThis.fetch === "function") {
      fetchSpy = vi.spyOn(globalThis, "fetch").mockRejectedValue(
        new Error("Zero external network requests allowed in Zetik Playground"),
      );
    }
  });

  afterEach(() => {
    fetchSpy?.mockRestore();
    fetchSpy = null;
  });

  it("switches scenarios via UI tabs and ?scenario= query params across EN and FR with zero network calls", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=2"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("playground-page")).toBeInTheDocument();
    expect(screen.getByTestId("playground-tab-2")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("scenario-2-panel")).toBeInTheDocument();

    // Switch to Scenario 1 via UI tab.
    await user.click(screen.getByTestId("playground-tab-1"));
    expect(window.location.pathname).toBe("/playground");
    expect(window.location.search).toBe("?scenario=1");
    expect(screen.getByTestId("scenario-1-panel")).toBeInTheDocument();

    // Switch to Scenario 3 & 4 real interactive panels.
    await user.click(screen.getByTestId("playground-tab-3"));
    expect(window.location.search).toBe("?scenario=3");
    expect(screen.getByTestId("scenario-3-panel")).toBeInTheDocument();

    await user.click(screen.getByTestId("playground-tab-4"));
    expect(window.location.search).toBe("?scenario=4");
    expect(screen.getByTestId("scenario-4-panel")).toBeInTheDocument();

    // Switch back to Scenario 1 and toggle EN -> FR, preserving ?scenario=1.
    await user.click(screen.getByTestId("playground-tab-1"));
    const langGroup = screen.getByRole("group", { name: "Language" });
    await user.click(within(langGroup).getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/playground");
    expect(window.location.search).toBe("?scenario=1");
    expect(screen.getByTestId("playground-page")).toHaveTextContent(/Agroalimentaire UE INCO/i);

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("Scenario 1 live-highlights EU INCO allergens across languages, renders 203 & 600 DPI canvases, and hands off via #ir=", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const openedUrls: string[] = [];
    const downloaded: Array<{ name: string; blob: Blob }> = [];

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=1"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        studioUrl="https://studio.zetik.local/"
        onOpenStudioUrl={(url) => openedUrls.push(url)}
        onDownloadFile={(name, blob) => downloaded.push({ name, blob })}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("inco-canvas-203")).toBeInTheDocument();
      expect(screen.getByTestId("inco-canvas-600")).toBeInTheDocument();
    });

    expect(screen.getByTestId("inco-dpi-card-203")).toHaveTextContent(/125\.0 µm/);
    expect(screen.getByTestId("inco-dpi-card-600")).toHaveTextContent(/42\.3 µm/);
    expect(screen.getByTestId("inco-floor-badge")).toHaveTextContent(/Compliant/i);
    expect(screen.getAllByTestId("inco-allergen-mark").length).toBeGreaterThanOrEqual(4);

    // Switch language to DE and verify German compound allergens are highlighted.
    await user.click(screen.getByTestId("inco-lang-de"));
    expect(screen.getByTestId("inco-highlighted-preview")).toHaveTextContent(/Weizenmehl/);
    const deMarks = screen.getAllByTestId("inco-allergen-mark").map((el) => el.textContent);
    expect(deMarks.some((text) => text?.includes("Weizenmehl"))).toBe(true);
    expect(deMarks.some((text) => text?.includes("Vollmilchpulver"))).toBe(true);

    // Edit ingredients live in FR and confirm real-time highlighting updates.
    await user.click(screen.getByTestId("inco-lang-fr"));
    const ingredientsInput = screen.getByTestId("inco-ingredients-input");
    fireEvent.change(ingredientsInput, {
      target: { value: "Eau, œufs frais, moutarde de Dijon, beurre de cacao." },
    });
    const frMarks = screen.getAllByTestId("inco-allergen-mark").map((el) => el.textContent);
    expect(frMarks).toEqual(["œufs", "moutarde"]);

    // Wait for updated Wasm preview, then click #ir= handoff.
    await waitFor(() => {
      expect(screen.getByTestId("inco-handoff-button")).not.toBeDisabled();
    });
    await user.click(screen.getByTestId("inco-handoff-button"));

    await waitFor(() => {
      expect(openedUrls).toHaveLength(1);
    });
    const handoffUrl = openedUrls[0] ?? "";
    expect(handoffUrl.startsWith(`https://studio.zetik.local/${IR_HANDOFF_PREFIX}`)).toBe(true);
    const decodedDoc = await decodeIrHandoffFragment(
      handoffUrl.slice("https://studio.zetik.local/".length),
    );
    const incoLayer = decodedDoc.layers.find(
      (layer) => layer.type === "rich_text" && layer.inco_formatter !== undefined,
    );
    expect(incoLayer).toBeDefined();
    if (incoLayer && incoLayer.type === "rich_text") {
      expect(incoLayer.inco_formatter?.language).toBe("fr");
    }

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("Scenario 2 runs Zetik Migrate Live on presets, custom .zpl drop, overlay toggles, errors, and #ir= handoff", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const migrateSpy = vi.spyOn(wasmClient, "migrateLegacyStream");
    const openedUrls: string[] = [];

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=2"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        studioUrl="https://studio.zetik.local/"
        onOpenStudioUrl={(url) => openedUrls.push(url)}
      />,
    );

    // Initial BarTender ZPL II preset decompiles automatically.
    await waitFor(() => {
      expect(screen.getByTestId("migrate-verdict-badge")).toHaveTextContent(/Optical Equivalent/i);
    });
    expect(migrateSpy).toHaveBeenCalled();
    expect(screen.getByTestId("migrate-comparison-canvas")).toBeInTheDocument();
    expect(screen.getByTestId("migrate-overlay-legend")).toBeInTheDocument();
    expect(screen.getByTestId("migrate-layers-list")).toHaveTextContent(/layer_1/);

    // Toggle comparison views: Reference -> Reconstructed -> Pixel Overlay.
    await user.click(screen.getByTestId("migrate-view-reference"));
    expect(screen.queryByTestId("migrate-overlay-legend")).not.toBeInTheDocument();
    await user.click(screen.getByTestId("migrate-view-reconstructed"));
    expect(screen.getByTestId("migrate-comparison-canvas")).toBeInTheDocument();
    await user.click(screen.getByTestId("migrate-view-overlay"));
    expect(screen.getByTestId("migrate-overlay-legend")).toBeInTheDocument();

    // Switch to NiceLabel ZPL preset -> extracts variables and skipped commands.
    await user.click(screen.getByTestId("migrate-preset-nicelabel-zpl-variables"));
    await waitFor(() => {
      expect(screen.getByTestId("migrate-verdict-badge")).toHaveTextContent(/Incomplete/i);
    });
    expect(screen.getByTestId("migrate-variables-list")).toHaveTextContent(/fn_1/);
    expect(screen.getByTestId("migrate-diagnostics-list")).toHaveTextContent(/\^XX/);

    // Switch to TSPL2 preset -> detects TSPL.
    await user.click(screen.getByTestId("migrate-preset-tspl2-industrial"));
    await waitFor(() => {
      expect(screen.getByTestId("migrate-verdict-badge")).toHaveTextContent(/Optical Equivalent/i);
    });
    expect(screen.getByTestId("scenario-2-panel")).toHaveTextContent(/Language: TSPL/i);

    // Drop a custom .zpl file via file input.
    const customZpl = "^XA^PW400^LL240^FO10,10^GB100,50,4^FS^FN7^FDCUSTOM^FS^XZ";
    const fileInput = screen.getByTestId("migrate-file-input");
    const zplFile = new File([customZpl], "custom-export.zpl", { type: "text/plain" });
    Object.defineProperty(zplFile, "text", { value: async () => customZpl });
    fireEvent.change(fileInput, { target: { files: [zplFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("migrate-variables-list")).toHaveTextContent(/fn_7/);
    });

    // Click #ir= handoff for reconstructed Zetik IR.
    await user.click(screen.getByTestId("migrate-handoff-button"));
    await waitFor(() => {
      expect(openedUrls).toHaveLength(1);
    });
    const handoffUrl = openedUrls[0] ?? "";
    expect(handoffUrl.startsWith(`https://studio.zetik.local/${IR_HANDOFF_PREFIX}`)).toBe(true);
    const decodedDoc = await decodeIrHandoffFragment(
      handoffUrl.slice("https://studio.zetik.local/".length),
    );
    expect(decodedDoc.layers.length).toBeGreaterThan(0);

    // Malformed stream shows clear error banner gracefully.
    const textarea = screen.getByTestId("migrate-stream-textarea");
    fireEvent.change(textarea, { target: { value: "INVALID_GARBAGE_PAYLOAD" } });
    await user.click(screen.getByTestId("migrate-run-button"));
    await waitFor(() => {
      expect(screen.getByTestId("migrate-error-banner")).toHaveTextContent(
        /could not detect legacy printer language/i,
      );
    });

    // Oversized file (> 512 KiB) is rejected gracefully before calling Wasm.
    const callsBeforeOversized = migrateSpy.mock.calls.length;
    const oversizedFile = new File(["x"], "huge.zpl", { type: "text/plain" });
    Object.defineProperty(oversizedFile, "size", { value: MAX_LEGACY_STREAM_BYTES + 1 });
    fireEvent.change(fileInput, { target: { files: [oversizedFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("migrate-error-banner")).toHaveTextContent(/512 KiB/i);
    });
    expect(migrateSpy.mock.calls.length).toBe(callsBeforeOversized);

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("mounts /fr/playground?scenario=2 directly in French", async () => {
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/fr/playground?scenario=2"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("migrate-verdict-badge")).toHaveTextContent(/Équivalent optique/i);
    });
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("Scenario 3 renders in dark-mode shop-floor ergonomics, auto-prints thermal preview on stable weight, increments counter, and runs Match & Verify in EN and FR", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const renderSpy = vi.spyOn(wasmClient, "renderPreview");

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=3"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    const panel = screen.getByTestId("scenario-3-panel");
    expect(panel).toHaveAttribute("data-theme", "dark");
    expect(screen.getByTestId("station-phase-badge")).toHaveAttribute("data-phase", "IDLE");
    expect(screen.getByTestId("station-print-counter")).toHaveTextContent(/0 printed/i);

    // Adjust parcel weight via slider -> UNSTABLE -> STABILIZING -> STABLE -> AUTO_PRINTED.
    const slider = screen.getByTestId("station-weight-slider");
    fireEvent.change(slider, { target: { value: "1450" } });
    expect(screen.getByTestId("station-weight-readout")).toHaveTextContent("1.450 kg");
    expect(screen.getByTestId("station-phase-badge")).toHaveAttribute("data-phase", "UNSTABLE");

    await waitFor(
      () => {
        expect(screen.getByTestId("station-phase-badge")).toHaveAttribute(
          "data-phase",
          "AUTO_PRINTED",
        );
      },
      { timeout: 3000 },
    );

    expect(screen.getByTestId("station-print-counter")).toHaveTextContent(/1 printed/i);
    expect(screen.getByTestId("station-sics-frame")).toHaveTextContent("S S 1.450 kg");
    await waitFor(() => {
      expect(screen.getByTestId("station-thermal-canvas")).toBeInTheDocument();
    });
    expect(renderSpy).toHaveBeenCalled();

    // Match & Verify: valid scan -> MATCH
    await user.click(screen.getByTestId("station-scan-valid-button"));
    expect(screen.getByTestId("station-verify-result")).toHaveAttribute("data-status", "MATCH");
    expect(screen.getByTestId("station-verify-result")).toHaveTextContent(/MATCH VERIFIED/i);

    // Match & Verify: wrong parcel scan -> MISMATCH
    await user.click(screen.getByTestId("station-scan-mismatch-button"));
    expect(screen.getByTestId("station-verify-result")).toHaveAttribute("data-status", "MISMATCH");
    expect(screen.getByTestId("station-verify-result")).toHaveTextContent(/MISMATCH ALARM/i);

    // Toggle to French and confirm accented FR Match & Verify feedback.
    const langGroup = screen.getByRole("group", { name: "Language" });
    await user.click(within(langGroup).getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/playground");
    expect(window.location.search).toBe("?scenario=3");
    expect(screen.getByTestId("station-verify-result")).toHaveTextContent(/ALERTE NON-CONFORMITÉ/i);

    await user.click(screen.getByTestId("station-scan-valid-button"));
    expect(screen.getByTestId("station-verify-result")).toHaveTextContent(/CONFORMITÉ VALIDÉE/i);

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("Scenario 4 renders baseline vs revised pharma labels in FourEyesComparator, signs Ed25519+ML-DSA-65 seal, and proves intact pass vs 1-bit tamper rejection", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const signSpy = vi.spyOn(wasmClient, "signDemoApproval");
    const verifySpy = vi.spyOn(wasmClient, "verifyDemoApproval");

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=4"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("scenario-4-panel")).toBeInTheDocument();
    expect(screen.getByTestId("pqc-ephemeral-notice")).toHaveTextContent(/ephemeral_demo: true/i);

    // FourEyesComparator renders baseline & revised pharma canvases and reports structural changes.
    await waitFor(() => {
      expect(screen.getByTestId("four-eyes-diff-summary")).toBeInTheDocument();
    });
    expect(screen.getAllByTestId("comparator-canvas").length).toBeGreaterThanOrEqual(2);

    // Submit 21 CFR Part 11 approval form.
    await user.click(screen.getByTestId("pqc-sign-button"));

    await waitFor(() => {
      expect(screen.getByTestId("pqc-seal-card")).toBeInTheDocument();
    });
    expect(signSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("pqc-suite-id")).toHaveTextContent("Ed25519+ML-DSA-65");
    expect(screen.getByTestId("pqc-domain")).toHaveTextContent("zetik.v1.sig.template-approval");
    expect(screen.getByTestId("pqc-ephemeral-badge")).toHaveTextContent(/ephemeral_demo: true/i);
    expect(screen.getByTestId("pqc-pk-fingerprint")).toHaveTextContent(/^SHA512:/);
    expect(screen.getByTestId("pqc-sig-bytes")).toHaveTextContent(/3374 bytes/);

    // Positive verification on intact composite signature.
    await user.click(screen.getByTestId("pqc-verify-intact-button"));
    await waitFor(() => {
      expect(screen.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "true");
    });
    expect(screen.getByTestId("pqc-verify-result")).toHaveTextContent(/SIGNATURE VALID/i);

    // 1-bit tamper on post-quantum ML-DSA-65 signature -> rejected.
    await user.click(screen.getByTestId("pqc-tamper-mldsa-button"));
    await waitFor(() => {
      expect(screen.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "false");
    });
    expect(screen.getByTestId("pqc-verify-result")).toHaveAttribute("data-target", "ml_dsa_65");
    expect(screen.getByTestId("pqc-verify-result")).toHaveTextContent(/TAMPER REJECTED/i);

    // 1-bit tamper on classical Ed25519 signature -> rejected.
    await user.click(screen.getByTestId("pqc-tamper-ed25519-button"));
    await waitFor(() => {
      expect(screen.getByTestId("pqc-verify-result")).toHaveAttribute("data-target", "ed25519");
    });
    expect(screen.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "false");
    expect(verifySpy).toHaveBeenCalledTimes(3);

    if (fetchSpy) {
      expect(fetchSpy).not.toHaveBeenCalled();
    }
    wasmClient.dispose();
  });

  it("frames Playground in the graphite hero band and unified Studio chrome with carbon-dark ink on active orange controls", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/playground?scenario=1"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("playground-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();
    expect(screen.getByTestId("playground-studio-chrome")).toBeInTheDocument();

    const activeLang = screen.getByTestId("inco-lang-en");
    expect(activeLang.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(activeLang.className).not.toContain("text-white");

    await user.click(screen.getByTestId("playground-tab-2"));
    await waitFor(() => {
      expect(screen.getByTestId("migrate-view-overlay")).toBeInTheDocument();
    });
    for (const id of [
      "migrate-preset-bartender-zpl-shipping",
      "migrate-dpi-203",
      "migrate-view-overlay",
    ]) {
      const btn = screen.getByTestId(id);
      expect(btn.className).toContain("text-[var(--color-thermal-orange-ink)]");
      expect(btn.className).not.toContain("text-white");
    }

    wasmClient.dispose();
  });
});
