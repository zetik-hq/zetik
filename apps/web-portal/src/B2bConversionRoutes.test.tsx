import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";
import { RELEASE_MANIFEST } from "./downloads/release-manifest.js";

function readBlobBytes(blob: Blob): Promise<Uint8Array> {
  return new Promise<Uint8Array>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(new Uint8Array(reader.result as ArrayBuffer));
    reader.onerror = () => reject(reader.error);
    reader.readAsArrayBuffer(blob);
  });
}

describe("@zetik/web-portal B2B conversion routes (/tco, /pricing, /downloads)", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "/");
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("drives /tco sliders, tier override, 15% discount, collapsed assumptions drawer, and client-side EN/FR PDF download with zero network calls", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const downloaded: Array<{ name: string; blob: Blob }> = [];

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
        onDownloadFile={(name, blob) => downloaded.push({ name, blob })}
      />,
    );

    // Defaults to Scenario A (1 site, 15 printers, Pro €6,840, Legacy €20,902, Net €14,062).
    expect(screen.getByTestId("tco-page")).toBeInTheDocument();
    expect(screen.getByTestId("tco-zetik-total")).toHaveTextContent("€6,840");
    expect(screen.getByTestId("tco-legacy-total")).toHaveTextContent("€20,902");
    expect(screen.getByTestId("tco-net-savings")).toHaveTextContent("€14,062");

    // Advanced Competitor Assumptions drawer is collapsed by default.
    expect(screen.queryByTestId("tco-assumptions-drawer")).not.toBeInTheDocument();
    await user.click(screen.getByTestId("tco-assumptions-toggle"));
    expect(screen.getByTestId("tco-assumptions-drawer")).toBeInTheDocument();

    // Edit per-printer assumption and verify live recalculation.
    fireEvent.change(screen.getByTestId("tco-assumption-per-printer"), {
      target: { value: "300" },
    });
    expect(screen.getByTestId("tco-legacy-total")).toHaveTextContent("€21,895");

    // Reset assumptions and load Scenario B (3 sites, 80 printers, Part 11).
    await user.click(screen.getByTestId("tco-assumptions-reset"));
    await user.click(screen.getByTestId("tco-preset-scenario-b"));
    expect(screen.getByTestId("tco-sites-value")).toHaveTextContent("3");
    expect(screen.getByTestId("tco-printers-value")).toHaveTextContent("80");
    expect(screen.getByTestId("tco-zetik-total")).toHaveTextContent("€63,720");

    // Manual override to Enterprise €490 + toggle 15% annual discount.
    await user.selectOptions(screen.getByTestId("tco-tier-select"), "enterprise_490");
    expect(screen.getByTestId("tco-zetik-total")).toHaveTextContent("€52,920");

    await user.click(screen.getByTestId("tco-annual-discount-toggle"));
    // 52,920 * 0.85 = 44,982
    expect(screen.getByTestId("tco-zetik-total")).toHaveTextContent("€44,982");

    // Download EN Budget Executive Summary PDF.
    await user.click(screen.getByTestId("tco-download-pdf-button"));
    await waitFor(() => {
      expect(downloaded).toHaveLength(1);
    });
    expect(downloaded[0]?.name).toBe("zetik-tco-budget-summary-2026-04-01-en.pdf");
    expect(downloaded[0]?.blob.type).toBe("application/pdf");
    const enBytes = await readBlobBytes(downloaded[0]?.blob as Blob);
    expect(new TextDecoder().decode(enBytes.subarray(0, 5))).toBe("%PDF-");

    // Switch to FR and download localized FR PDF.
    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/tco");
    await user.click(screen.getByTestId("tco-download-pdf-button"));
    await waitFor(() => {
      expect(downloaded).toHaveLength(2);
    });
    expect(downloaded[1]?.name).toBe("zetik-tco-budget-summary-2026-04-01-fr.pdf");
    const frBytes = await readBlobBytes(downloaded[1]?.blob as Blob);
    expect(new TextDecoder().decode(frBytes.subarray(0, 5))).toBe("%PDF-");

    expect(fetchSpy).not.toHaveBeenCalled();
    wasmClient.dispose();
  });

  it("renders /pricing matrix with Phase 0 notice when VITE_PORTAL_URL is unset and routes commercial CTAs when configured", async () => {
    const wasmClient = createFakeWasmClient();

    const { rerender } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/pricing"
        initialLocale="en"
        initialTheme="light"
        portalUrl=""
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("pricing-page")).toBeInTheDocument();
    expect(screen.getByTestId("pricing-card-community")).toHaveTextContent("€0");
    expect(screen.getByTestId("pricing-card-pro")).toHaveTextContent("€190 HT");
    expect(screen.getByTestId("pricing-card-enterprise")).toHaveTextContent("€490–890 HT");
    expect(screen.getByTestId("pricing-matrix")).toBeInTheDocument();
    expect(screen.getByTestId("pricing-row-printers-users")).toHaveTextContent(/Unlimited/i);

    // Unset portalUrl shows honest Phase 0 guidance notice and no stubbed portal link.
    expect(screen.getByTestId("pricing-phase0-notice")).toBeInTheDocument();
    expect(screen.queryByTestId("pricing-cta-pro")).not.toBeInTheDocument();

    // Configured portalUrl hides Phase 0 notice and routes Pro/Enterprise CTAs to VITE_PORTAL_URL.
    rerender(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/pricing"
        initialLocale="en"
        initialTheme="light"
        portalUrl="https://portal.zetik.example/"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.queryByTestId("pricing-phase0-notice")).not.toBeInTheDocument();
    expect(screen.getByTestId("pricing-cta-pro")).toHaveAttribute(
      "href",
      "https://portal.zetik.example/subscribe?tier=pro",
    );
    expect(screen.getByTestId("pricing-cta-enterprise")).toHaveAttribute(
      "href",
      "https://portal.zetik.example/subscribe?tier=enterprise",
    );

    wasmClient.dispose();
  });

  it("renders /downloads from the static release manifest with copyable SHA-512 checksums, Cold Root fingerprint, NIS2 matrix, and zero runtime fetches", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: writeTextMock },
      configurable: true,
    });

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/downloads"
        initialLocale="en"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("downloads-page")).toBeInTheDocument();
    expect(screen.getByTestId("downloads-section-appliance")).toBeInTheDocument();
    expect(screen.getByTestId("downloads-section-edge")).toBeInTheDocument();
    expect(screen.getByTestId("downloads-section-erp")).toBeInTheDocument();
    expect(screen.getByTestId("nis2-compliance-matrix")).toBeInTheDocument();
    expect(screen.getByTestId("cold-root-card")).toHaveTextContent(
      RELEASE_MANIFEST.coldRoot.sha512Fingerprint,
    );

    // Verify all 3 ERP addons and Appliance formats are visible.
    expect(screen.getByTestId("artifact-row-zetik-os-ova-x86_64")).toBeInTheDocument();
    expect(screen.getByTestId("artifact-row-zetik-os-qcow2-arm64")).toBeInTheDocument();
    expect(screen.getByTestId("artifact-row-zetik-os-img-zst-arm64")).toBeInTheDocument();
    expect(screen.getByTestId("artifact-row-zetik-edge-linux-x86_64-musl")).toBeInTheDocument();
    expect(screen.getAllByTestId("artifact-row-erp-addon-odoo").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByTestId("artifact-row-erp-addon-erpnext")).toBeInTheDocument();
    expect(screen.getByTestId("artifact-row-erp-addon-dolibarr")).toBeInTheDocument();

    // Copy Cold Root fingerprint.
    await user.click(screen.getByTestId("copy-cold-root-fingerprint"));
    expect(writeTextMock).toHaveBeenCalledWith(RELEASE_MANIFEST.coldRoot.sha512Fingerprint);

    // Copy artifact SHA-512 checksum.
    const firstArtifact = RELEASE_MANIFEST.artifacts[0];
    expect(firstArtifact).toBeDefined();
    if (firstArtifact) {
      await user.click(screen.getByTestId(`copy-sha512-${firstArtifact.id}`));
      expect(writeTextMock).toHaveBeenCalledWith(firstArtifact.sha512);
    }

    // Native Linux apt/dnf Community repository section with copyable commands.
    const pkgRepoSection = screen.getByTestId("downloads-section-pkg-repo");
    expect(pkgRepoSection).toBeInTheDocument();
    expect(pkgRepoSection).toHaveTextContent("https://packages.zetik.io/community");
    expect(pkgRepoSection).toHaveTextContent("https://packages.zetik.io/community/gpg.asc");

    const aptCommands = screen.getByTestId("pkg-repo-apt-commands");
    expect(aptCommands).toHaveTextContent("https://packages.zetik.io/community/gpg.asc");
    expect(aptCommands).toHaveTextContent("https://packages.zetik.io/community/apt stable main");
    expect(aptCommands).toHaveTextContent("apt-get install -y zetik-edge");

    const dnfCommands = screen.getByTestId("pkg-repo-dnf-commands");
    expect(dnfCommands).toHaveTextContent("https://packages.zetik.io/community/rpm/$basearch");
    expect(dnfCommands).toHaveTextContent("repo_gpgcheck=1");
    expect(dnfCommands).toHaveTextContent("gpgkey=https://packages.zetik.io/community/gpg.asc");
    expect(dnfCommands).toHaveTextContent("dnf install -y zetik-edge");

    await user.click(screen.getByTestId("copy-pkg-repo-apt"));
    expect(writeTextMock).toHaveBeenCalledWith(aptCommands.textContent);

    await user.click(screen.getByTestId("copy-pkg-repo-dnf"));
    expect(writeTextMock).toHaveBeenCalledWith(dnfCommands.textContent);

    // Zero runtime external fetches.
    expect(fetchSpy).not.toHaveBeenCalled();

    wasmClient.dispose();
  });

  it("renders /fr/downloads in French with apt/dnf Community repository setup instructions and zero runtime fetches", () => {
    const wasmClient = createFakeWasmClient();
    const fetchSpy = vi.spyOn(globalThis, "fetch");

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/fr/downloads"
        initialLocale="fr"
        initialTheme="light"
        referenceDate="2026-04-01"
      />,
    );

    const pkgRepoSection = screen.getByTestId("downloads-section-pkg-repo");
    expect(pkgRepoSection).toBeInTheDocument();
    expect(pkgRepoSection).toHaveTextContent(/Paquets Linux natifs/i);
    expect(pkgRepoSection).toHaveTextContent("https://packages.zetik.io/community");
    expect(pkgRepoSection).toHaveTextContent("https://packages.zetik.io/community/gpg.asc");
    expect(screen.getByTestId("pkg-repo-apt-commands")).toHaveTextContent("zetik-edge");
    expect(screen.getByTestId("pkg-repo-dnf-commands")).toHaveTextContent("zetik-edge");
    expect(fetchSpy).not.toHaveBeenCalled();

    wasmClient.dispose();
  });
});
