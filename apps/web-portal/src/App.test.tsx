import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  IR_HANDOFF_PREFIX,
  SAMPLE_LABEL_DOCUMENT,
  decodeIrHandoffFragment,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";

describe("@zetik/web-portal 6-route bilingual shell & Home Zetik Studio Live", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("navigates across all 6 routes and synchronizes EN <-> FR with History API paths", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/zero bytes leave/i);
    expect(screen.getByTestId("studio-live-widget")).toBeInTheDocument();

    // Navigate through all 6 canonical English routes.
    const routeChecks = [
      { nav: "nav-checker", path: "/checker", testId: "checker-page" },
      { nav: "nav-playground", path: "/playground", testId: "playground-page" },
      { nav: "nav-tco", path: "/tco", testId: "tco-page" },
      { nav: "nav-pricing", path: "/pricing", testId: "pricing-page" },
      { nav: "nav-downloads", path: "/downloads", testId: "downloads-page" },
      { nav: "nav-home", path: "/", testId: "studio-live-widget" },
    ] as const;

    for (const check of routeChecks) {
      await user.click(screen.getByTestId(check.nav));
      expect(window.location.pathname).toBe(check.path);
      expect(screen.getByTestId(check.testId)).toBeInTheDocument();
    }

    // Toggle EN -> FR on /checker and verify History API path and UI locale synchronize.
    await user.click(screen.getByTestId("nav-checker"));
    expect(window.location.pathname).toBe("/checker");

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/checker");
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);
    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Conforme/i);
    });

    // Navigating while in FR keeps the /fr/* prefix.
    await user.click(screen.getByTestId("nav-pricing"));
    expect(window.location.pathname).toBe("/fr/pricing");
    expect(screen.getByTestId("pricing-page")).toBeInTheDocument();

    // Toggle FR -> EN restores the canonical English path.
    await user.click(screen.getByRole("button", { name: "EN" }));
    expect(window.location.pathname).toBe("/pricing");
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/zero bytes leave/i);

    // Browser popstate back to a French route updates both route and locale.
    act(() => {
      window.history.pushState(null, "", "/fr/downloads");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(screen.getByTestId("downloads-page")).toBeInTheDocument();
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);

    wasmClient.dispose();
  });

  it("renders Zetik Studio Live on / with live Lot/GTIN/Best-Before edits, 203/300/600 DPI toggle, #ir= handoff, and dual CTAs", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const openedUrls: string[] = [];

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        studioUrl="https://studio.zetik.local/"
        onOpenStudioUrl={(url) => openedUrls.push(url)}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("studio-live-iso-grade")).toHaveTextContent(/ISO Grade A/i);
    });
    expect(screen.getByTestId("studio-live-canvas")).toBeInTheDocument();
    expect(screen.getByTestId("studio-live-metrics")).toHaveTextContent(/300 DPI/);

    // Edit Lot, GTIN, and Best-Before fields.
    const lotInput = screen.getByTestId("studio-live-lot-input");
    fireEvent.change(lotInput, { target: { value: "LOT2027Z" } });

    const gtinInput = screen.getByTestId("studio-live-gtin-input");
    fireEvent.change(gtinInput, { target: { value: "03456789012340" } });

    const bbdInput = screen.getByTestId("studio-live-best-before-input");
    fireEvent.change(bbdInput, { target: { value: "280630" } });

    // Switch DPI: 203 -> 600.
    await user.click(screen.getByTestId("studio-live-dpi-203"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-live-metrics")).toHaveTextContent(/203 DPI/);
    });

    await user.click(screen.getByTestId("studio-live-dpi-600"));
    await waitFor(() => {
      expect(screen.getByTestId("studio-live-metrics")).toHaveTextContent(/600 DPI/);
      expect(screen.getByTestId("studio-live-iso-grade")).toHaveTextContent(/ISO Grade A/i);
    });

    // Verify #ir= handoff encodes the pallet label and edited variables.
    await user.click(screen.getByTestId("studio-live-handoff-button"));
    await waitFor(() => {
      expect(openedUrls).toHaveLength(1);
    });
    const handoffUrl = openedUrls[0] ?? "";
    expect(handoffUrl.startsWith(`https://studio.zetik.local/${IR_HANDOFF_PREFIX}`)).toBe(true);
    const fragment = handoffUrl.slice("https://studio.zetik.local/".length);
    const decodedDoc = await decodeIrHandoffFragment(fragment);
    expect(decodedDoc.ir_version).toBe("1.0");
    expect(decodedDoc.layers.some((l) => l.type === "barcode_1d")).toBe(true);
    expect(decodedDoc.layers.some((l) => l.type === "barcode_2d")).toBe(true);

    // Primary CTA 1 routes to /downloads.
    await user.click(screen.getByTestId("home-cta-downloads"));
    expect(window.location.pathname).toBe("/downloads");
    expect(screen.getByTestId("downloads-page")).toBeInTheDocument();

    // Return home and verify Primary CTA 2 routes to /playground?scenario=2.
    await user.click(screen.getByTestId("nav-home"));
    await user.click(screen.getByTestId("home-cta-migrate"));
    expect(window.location.pathname).toBe("/playground");
    expect(window.location.search).toBe("?scenario=2");
    expect(screen.getByTestId("scenario-2-panel")).toBeInTheDocument();

    wasmClient.dispose();
  });
});

describe("@zetik/web-portal GS1 & Sunrise 2027 Readiness Checker (/checker)", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "/checker");
  });

  it("renders the zero-cloud privacy banner, runs the 5-point audit, and switches EN/FR", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/zero bytes leave/i);

    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Compliant/i);
    });

    // Multi-DPI comparison renders all 3 thermal resolutions.
    expect(screen.getByTestId("dpi-card-203")).toBeInTheDocument();
    expect(screen.getByTestId("dpi-card-300")).toBeInTheDocument();
    expect(screen.getByTestId("dpi-card-600")).toBeInTheDocument();
    expect(screen.getByTestId("sunrise-digital-link")).toHaveTextContent(
      "https://id.gs1.org/01/03456789012340",
    );
    expect(screen.getByTestId("regulatory-battery")).toBeInTheDocument();
    expect(screen.getByTestId("regulatory-inco")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/checker");
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Conforme/i);
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);

    wasmClient.dispose();
  });

  it("mounts /fr/checker directly in French", async () => {
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/fr/checker"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);
    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Conforme/i);
    });

    wasmClient.dispose();
  });

  it("extracts .zpl print files, shows the Zetik Migrate partial notice, and audits extracted GS1", async () => {
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    const zplContent = [
      "^XA",
      "^PW812",
      "^LL480",
      "^FO40,120^BCN,120,Y,N,N^FH\\^FD>;>8010345678901234010LOT2026A\\1d21SN7788^FS",
      "^XZ",
    ].join("\n");

    const fileInput = screen.getByTestId("checker-file-input");
    const zplFile = new File([zplContent], "bartender-export.zpl", { type: "text/plain" });
    Object.defineProperty(zplFile, "text", {
      value: async () => zplContent,
    });

    fireEvent.change(fileInput, { target: { files: [zplFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("partial-extraction-notice")).toBeInTheDocument();
    });
    expect(screen.getByTestId("partial-extraction-notice")).toHaveTextContent(/Zetik Migrate/i);
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Compliant/i);
    expect(screen.getByTestId("regulatory-battery")).toHaveTextContent(/Ready|Pass|Compliant/i);

    wasmClient.dispose();
  });

  it("audits Zetik IR JSON with an EU INCO 1.2 mm violation in Safety Red", async () => {
    const wasmClient = createFakeWasmClient();
    const brokenIr = structuredClone(SAMPLE_LABEL_DOCUMENT);
    const incoLayer = brokenIr.layers.find((l) => l.type === "rich_text");
    if (incoLayer && incoLayer.type === "rich_text") {
      incoLayer.font_size_um = 900;
    }

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    const textarea = screen.getByTestId("checker-input-textarea");
    fireEvent.change(textarea, { target: { value: JSON.stringify(brokenIr) } });
    fireEvent.click(screen.getByTestId("checker-run-button"));

    await waitFor(() => {
      expect(screen.getByTestId("regulatory-inco")).toHaveTextContent(
        /1200 um|Violation|Non-Compliant/i,
      );
    });

    wasmClient.dispose();
  });

  it("lazy-loads pdf-lib and downloads a valid non-empty PDF audit report with zero email prompt", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const downloaded: Array<{ name: string; blob: Blob }> = [];

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        onDownloadFile={(name, blob) => downloaded.push({ name, blob })}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Compliant/i);
    });

    await user.click(screen.getByTestId("download-pdf-button"));

    await waitFor(() => {
      expect(downloaded).toHaveLength(1);
    });

    const first = downloaded[0];
    expect(first?.name).toMatch(/\.pdf$/i);
    expect(first?.blob.type).toBe("application/pdf");
    expect(first?.blob.size ?? 0).toBeGreaterThan(1_000);
    const bytes = await new Promise<Uint8Array>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(new Uint8Array(reader.result as ArrayBuffer));
      reader.onerror = () => reject(reader.error);
      reader.readAsArrayBuffer(first?.blob as Blob);
    });
    const header = new TextDecoder().decode(bytes.subarray(0, 5));
    expect(header).toBe("%PDF-");

    wasmClient.dispose();
  });

  it("encodes a valid #ir= Studio handoff URL and falls back to .zetik.json when oversized", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const openedUrls: string[] = [];
    const downloaded: Array<{ name: string; blob: Blob }> = [];

    const { rerender } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        studioUrl="https://studio.zetik.local/"
        onOpenStudioUrl={(url) => openedUrls.push(url)}
        onDownloadFile={(name, blob) => downloaded.push({ name, blob })}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Compliant/i);
    });

    await user.click(screen.getByTestId("studio-handoff-button"));

    await waitFor(() => {
      expect(openedUrls).toHaveLength(1);
    });

    const handoffUrl = openedUrls[0] ?? "";
    expect(handoffUrl.startsWith(`https://studio.zetik.local/${IR_HANDOFF_PREFIX}`)).toBe(true);
    const fragment = handoffUrl.slice("https://studio.zetik.local/".length);
    const decodedDoc = await decodeIrHandoffFragment(fragment);
    expect(decodedDoc.ir_version).toBe("1.0");
    expect(decodedDoc.layers.length).toBeGreaterThan(0);

    // Force oversized threshold to verify automatic .zetik.json fallback.
    const spyOpen = vi.fn();
    rerender(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        studioUrl="https://studio.zetik.local/"
        maxHandoffFragmentLength={32}
        onOpenStudioUrl={spyOpen}
        onDownloadFile={(name, blob) => downloaded.push({ name, blob })}
      />,
    );

    await user.click(screen.getByTestId("studio-handoff-button"));

    await waitFor(() => {
      expect(downloaded.some((d) => d.name.endsWith(".zetik.json"))).toBe(true);
    });
    expect(spyOpen).not.toHaveBeenCalled();
    expect(screen.getByTestId("handoff-fallback-notice")).toBeInTheDocument();

    wasmClient.dispose();
  });
});
