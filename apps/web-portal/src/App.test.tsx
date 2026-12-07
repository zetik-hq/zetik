import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import {
  IR_HANDOFF_PREFIX,
  SAMPLE_LABEL_DOCUMENT,
  decodeIrHandoffFragment,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";

describe("@zetik/web-portal GS1 & Sunrise 2027 Readiness Checker", () => {
  it("renders the zero-cloud privacy banner, runs the 5-point audit, and switches EN/FR", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<WebPortalApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/zero bytes leave/i);
    expect(screen.getByRole("link", { name: /Zetik Community/i })).toHaveAttribute(
      "href",
      expect.stringContaining("github.com/zetik-hq/zetik"),
    );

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
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Conforme/i);
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);

    wasmClient.dispose();
  });

  it("extracts .zpl print files, shows the Zetik Migrate partial notice, and audits extracted GS1", async () => {
    const wasmClient = createFakeWasmClient();

    render(<WebPortalApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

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

    render(<WebPortalApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    const textarea = screen.getByTestId("checker-input-textarea");
    fireEvent.change(textarea, { target: { value: JSON.stringify(brokenIr) } });
    fireEvent.click(screen.getByTestId("checker-run-button"));

    await waitFor(() => {
      expect(screen.getByTestId("regulatory-inco")).toHaveTextContent(/1200 um|Violation|Non-Compliant/i);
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
        initialLocale="en"
        initialTheme="light"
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
        initialLocale="en"
        initialTheme="light"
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

    // Now force the oversized threshold to verify automatic .zetik.json fallback.
    const spyOpen = vi.fn();
    rerender(
      <WebPortalApp
        wasmClient={wasmClient}
        initialLocale="en"
        initialTheme="light"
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
