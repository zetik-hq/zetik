import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";
import { RELEASE_MANIFEST, type ReleaseManifest } from "./downloads/release-manifest.js";
import { DownloadsPage } from "./pages/DownloadsPage.js";
import { PORTAL_SEO_ROUTES } from "./seo-routes.js";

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

    // Editable legacy assumptions drawer is collapsed by default.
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
    const user = userEvent.setup();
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

    // Unset portalUrl shows honest Phase 0 guidance notice without exposing raw env var names.
    const enNotice = screen.getByTestId("pricing-phase0-notice");
    expect(enNotice).toBeInTheDocument();
    expect(enNotice).not.toHaveTextContent(/VITE_PORTAL_URL/);
    expect(enNotice).not.toHaveTextContent(/EPIC 4\.4/i);
    expect(enNotice).toHaveTextContent(/sales@zetik\.io/i);
    expect(enNotice).toHaveTextContent(/Download Center/i);
    expect(enNotice).toHaveTextContent(/TCO/i);
    expect(screen.queryByTestId("pricing-cta-pro")).not.toBeInTheDocument();

    // French /fr/pricing notice also hides internal env var names and preserves commercial guidance.
    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/pricing");
    const frNotice = screen.getByTestId("pricing-phase0-notice");
    expect(frNotice).toBeInTheDocument();
    expect(frNotice).not.toHaveTextContent(/VITE_PORTAL_URL/);
    expect(frNotice).not.toHaveTextContent(/EPIC 4\.4/i);
    expect(frNotice).toHaveTextContent(/sales@zetik\.io/i);
    expect(frNotice).toHaveTextContent(/Téléchargements/i);
    expect(frNotice).toHaveTextContent(/TCO/i);

    // Switch back to EN and verify configured portalUrl hides Phase 0 notice.
    await user.click(screen.getByRole("button", { name: "EN" }));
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

  it.each([
    { locale: "en", path: "/downloads", connectors: "Native Odoo, ERPNext, and Dolibarr connectors" },
    { locale: "fr", path: "/fr/downloads", connectors: "Connecteurs natifs Odoo, ERPNext et Dolibarr" },
  ] as const)("gives each ERP addon its own license and lists the three connectors as equals ($locale)", ({ locale, path, connectors }) => {
    const wasmClient = createFakeWasmClient();
    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath={path}
        initialLocale={locale}
        referenceDate="2026-04-01"
      />,
    );

    const heading = within(screen.getByTestId("downloads-section-erp")).getByRole("heading", { level: 2 });
    expect(heading).toHaveTextContent("LGPL-3");
    expect(heading).toHaveTextContent("GPL-3.0-or-later");
    expect(screen.getByTestId("downloads-section-erp")).toHaveTextContent(connectors);

    const prerendered = PORTAL_SEO_ROUTES.downloads[locale].bodyHtml;
    expect(prerendered).toMatch(/Odoo \(LGPL-3\)/);
    expect(prerendered).toMatch(/ERPNext (?:and|et) Dolibarr \(GPL-3\.0-or-later\)/);

    wasmClient.dispose();
  });

  it.each([
    { locale: "en", path: "/pricing" },
    { locale: "fr", path: "/fr/pricing" },
  ] as const)("lists the Dolibarr addon on the pricing page without a limit ($locale)", ({ locale, path }) => {
    const wasmClient = createFakeWasmClient();
    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath={path}
        initialLocale={locale}
        referenceDate="2026-04-01"
      />,
    );

    const page = document.body.textContent ?? "";
    const mentions = page.match(/Dolibarr(?: \([^)]*\))?/g) ?? [];
    expect(mentions.length).toBeGreaterThan(0);
    expect([...new Set(mentions)]).toEqual(["Dolibarr"]);

    wasmClient.dispose();
  });

  it("frames /tco with a hero band, proportional comparison bars, working copy-link control, and exactly three presets", () => {
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("tco-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();

    expect(screen.getByTestId("tco-bar-legacy")).toBeInTheDocument();
    expect(screen.getByTestId("tco-bar-zetik")).toBeInTheDocument();
    expect(screen.getByTestId("tco-breakdown-card")).not.toHaveClass("zetik-hero-grid");

    const tcoCopyBtn = screen.getByTestId("tco-copy-link-button");
    expect(tcoCopyBtn).toHaveTextContent(/Copy share link/i);
    expect(tcoCopyBtn.className).toContain("min-h-[44px]");
    expect(tcoCopyBtn.className).not.toContain("sm:min-h-[34px]");
    expect(screen.getAllByTestId(/^tco-preset-/)).toHaveLength(3);
    expect(screen.getByTestId("tco-download-pdf-button").className).not.toContain("text-white");

    wasmClient.dispose();
  });

  it("syncs /tco edits via replaceState, preserves unrelated query/hash state, copies clean EN/FR share URLs, and surfaces clipboard failures", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: writeTextMock },
      configurable: true,
    });

    window.history.replaceState(null, "", "/tco?utm=eval-1#breakdown");
    const historyLengthBefore = window.history.length;
    const replaceSpy = vi.spyOn(window.history, "replaceState");
    const pushSpy = vi.spyOn(window.history, "pushState");

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco?utm=eval-1"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    // Move sliders and toggle options — URL replaces without creating history entries.
    fireEvent.change(screen.getByTestId("tco-sites-slider"), { target: { value: "4" } });
    fireEvent.change(screen.getByTestId("tco-printers-slider"), { target: { value: "65" } });
    await user.click(screen.getByTestId("tco-windows-sql-toggle"));
    await user.click(screen.getByTestId("tco-part11-toggle"));
    await user.selectOptions(screen.getByTestId("tco-tier-select"), "enterprise_490");
    await user.click(screen.getByTestId("tco-annual-discount-toggle"));

    expect(window.history.length).toBe(historyLengthBefore);
    expect(replaceSpy).toHaveBeenCalled();
    expect(pushSpy).not.toHaveBeenCalled();
    expect(window.location.hash).toBe("#breakdown");
    const barParams = new URLSearchParams(window.location.search);
    expect(barParams.get("utm")).toBe("eval-1");
    expect(barParams.get("sites")).toBe("4");
    expect(barParams.get("printers")).toBe("65");
    expect(barParams.get("winsql")).toBe("0");
    expect(barParams.get("part11")).toBe("1");
    expect(barParams.get("tier")).toBe("enterprise_490");
    expect(barParams.get("annual")).toBe("1");

    // Copy share link produces clean neutral EN URL (no unrelated utm/hash) with icon swap.
    const copyBtn = screen.getByTestId("tco-copy-link-button");
    await user.click(copyBtn);
    const expectedQuery =
      "?sites=4&printers=65&winsql=0&part11=1&tier=enterprise_490&annual=1&license=280&escalation=10&infra=4000&maint=1000&gov=1500";
    expect(writeTextMock).toHaveBeenCalledWith(`${window.location.origin}/tco${expectedQuery}`);
    expect(copyBtn.querySelector(".zetik-icon-swap")).toBeInTheDocument();
    expect(copyBtn).toHaveTextContent("Link copied!");
    expect(screen.getByTestId("tco-copy-link-status")).toHaveTextContent("Link copied!");

    // Changing an input resets the copied state so feedback never misleads about a stale URL.
    fireEvent.change(screen.getByTestId("tco-sites-slider"), { target: { value: "5" } });
    expect(copyBtn).toHaveTextContent("Copy share link");

    // Switching EN -> FR preserves all TCO query parameters on /fr/tco.
    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/tco");
    expect(new URLSearchParams(window.location.search).get("sites")).toBe("5");
    expect(new URLSearchParams(window.location.search).get("printers")).toBe("65");

    // French copy button copies /fr/tco?... and shows accented French feedback.
    expect(copyBtn).toHaveTextContent("Copier le lien de partage");
    await user.click(copyBtn);
    const expectedFrQuery =
      "?sites=5&printers=65&winsql=0&part11=1&tier=enterprise_490&annual=1&license=280&escalation=10&infra=4000&maint=1000&gov=1500";
    expect(writeTextMock).toHaveBeenLastCalledWith(
      `${window.location.origin}/fr/tco${expectedFrQuery}`,
    );
    expect(copyBtn).toHaveTextContent("Lien copié !");

    // Clipboard failure shows an honest alert instead of "Copied".
    writeTextMock.mockRejectedValueOnce(new Error("Clipboard denied"));
    await user.click(copyBtn);
    expect(await screen.findByTestId("tco-copy-link-error")).toHaveAttribute("role", "alert");
    expect(copyBtn).toHaveTextContent("Copier le lien de partage");

    wasmClient.dispose();
  });

  it("restores shared /tco and /fr/tco query parameters and safely clamps or falls back on invalid values without NaN", () => {
    const wasmClient = createFakeWasmClient();

    const sharedQuery =
      "?sites=3&printers=80&winsql=0&part11=1&tier=enterprise_890&annual=1&license=320&escalation=12&infra=5000&maint=1200&gov=2000&ignored=xyz";
    const { unmount } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath={`/fr/tco${sharedQuery}`}
        initialLocale="fr"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("tco-sites-value")).toHaveTextContent("3");
    expect(screen.getByTestId("tco-printers-value")).toHaveTextContent("80");
    expect(screen.getByTestId("tco-windows-sql-toggle")).not.toBeChecked();
    expect(screen.getByTestId("tco-part11-toggle")).toBeChecked();
    expect(screen.getByTestId("tco-tier-select")).toHaveValue("enterprise_890");
    expect(screen.getByTestId("tco-annual-discount-toggle")).toBeChecked();
    // Custom assumptions auto-open the drawer and restore every numeric input.
    expect(screen.getByTestId("tco-assumptions-drawer")).toBeInTheDocument();
    expect(screen.getByTestId("tco-assumption-per-printer")).toHaveValue(320);
    expect(screen.getByTestId("tco-assumption-escalation")).toHaveValue(12);
    expect(screen.getByTestId("tco-assumption-winsql")).toHaveValue(5000);
    expect(screen.getByTestId("tco-assumption-it-maint")).toHaveValue(1200);
    expect(screen.getByTestId("tco-assumption-part11")).toHaveValue(2000);
    unmount();

    // Clamping + negative/non-numeric fallback + zero NaN.
    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco?sites=999&printers=-10&license=notanumber&escalation=90&winsql=invalid&foo=bar"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );
    expect(screen.getByTestId("tco-sites-value")).toHaveTextContent("50");
    expect(screen.getByTestId("tco-printers-value")).toHaveTextContent("15");
    expect(screen.getByTestId("tco-windows-sql-toggle")).toBeChecked();
    expect(screen.getByTestId("tco-assumptions-drawer")).toBeInTheDocument();
    expect(screen.getByTestId("tco-assumption-per-printer")).toHaveValue(280);
    expect(screen.getByTestId("tco-assumption-escalation")).toHaveValue(50);
    expect(screen.getByTestId("tco-page").textContent).not.toContain("NaN");

    wasmClient.dispose();
  });

  it("offers three example fleets on /tco and /fr/tco with counts taken from the presets", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.getByTestId("tco-preset-scenario-a")).toHaveTextContent(
      "Single-Site SME (1 site, 15 printers)",
    );
    expect(screen.getByTestId("tco-preset-seasonal")).toHaveTextContent(
      "Seasonal Peak Logistics Fleet (2 sites, 40 printers + 20 for 3 months)",
    );
    expect(screen.getByTestId("tco-preset-scenario-b")).toHaveTextContent(
      "Multi-Site Regulated Mid-Size Company (3 sites, 80 printers, Part 11)",
    );

    // Same row order as the PDF: the seasonal share sits under the software line it belongs to.
    const rowTitles = within(screen.getByTestId("tco-breakdown-card"))
      .getAllByRole("row")
      .slice(1)
      .map((row) => within(row).getAllByRole("cell")[0]?.textContent ?? "");
    expect(rowTitles[0]).toContain("Software subscription");
    expect(rowTitles[1]).toBe("Of which seasonal printers, Year 1 (included above)");
    expect(
      within(screen.getByRole("group", { name: "Example fleets:" })).getAllByRole("button"),
    ).toHaveLength(3);

    await user.click(screen.getByTestId("tco-preset-seasonal"));
    expect(screen.getByTestId("tco-sites-value")).toHaveTextContent("2");
    expect(screen.getByTestId("tco-printers-value")).toHaveTextContent("40");
    expect(screen.getByTestId("tco-seasonal-printers-value")).toHaveTextContent("20");
    expect(screen.getByTestId("tco-seasonal-months-value")).toHaveTextContent("3 months");
    expect(screen.getByTestId("tco-legacy-total")).toHaveTextContent("€55,706");
    expect(screen.getByTestId("tco-zetik-total")).toHaveTextContent("€42,480");
    expect(screen.getByTestId("tco-net-savings")).toHaveTextContent("€13,226");
    expect(screen.getByTestId("tco-seasonal-legacy")).toHaveTextContent("€1,400");
    expect(window.location.search).toContain("seasonal=20");
    expect(window.location.search).toContain("months=3");

    // The surge belongs to its preset: the two other fleets clear it.
    await user.click(screen.getByTestId("tco-preset-scenario-b"));
    expect(screen.getByTestId("tco-seasonal-printers-value")).toHaveTextContent("0");
    expect(screen.queryByTestId("tco-seasonal-months-slider")).not.toBeInTheDocument();
    expect(window.location.search).not.toContain("seasonal=");
    expect(window.location.search).not.toContain("months=");

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByTestId("tco-preset-scenario-a")).toHaveTextContent(
      "PME mono-site (1 site, 15 imprimantes)",
    );
    expect(screen.getByTestId("tco-preset-seasonal")).toHaveTextContent(
      "Flotte logistique à pic saisonnier (2 sites, 40 imprimantes + 20 pendant 3 mois)",
    );
    expect(screen.getByTestId("tco-preset-scenario-b")).toHaveTextContent(
      "ETI multi-sites réglementée (3 sites, 80 imprimantes, Part 11)",
    );

    wasmClient.dispose();
  });

  it("edits the seasonal surge with labelled sliders and restores it from a shared URL", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    const { unmount } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    fireEvent.change(screen.getByRole("slider", { name: /Extra seasonal printers/ }), {
      target: { value: "12" },
    });
    const months = screen.getByRole("slider", { name: /Length of the yearly peak/ });
    expect(months).toHaveAttribute("aria-valuetext", "3 months");
    fireEvent.change(months, { target: { value: "1" } });
    expect(months).toHaveAttribute("aria-valuetext", "1 month");
    expect(screen.getByTestId("tco-seasonal-months-value")).toHaveTextContent("1 month");
    // 12 printers x 280 EUR x 1/12 = 280 EUR.
    expect(screen.getByTestId("tco-seasonal-legacy")).toHaveTextContent("€280");
    const sharedSearch = window.location.search;
    unmount();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath={`/fr/tco${sharedSearch}`}
        initialLocale="fr"
        referenceDate="2026-04-01"
      />,
    );
    expect(screen.getByTestId("tco-seasonal-printers-value")).toHaveTextContent("12");
    expect(screen.getByTestId("tco-seasonal-months-value")).toHaveTextContent("1 mois");

    await user.click(screen.getByTestId("tco-preset-scenario-a"));
    expect(screen.getByTestId("tco-seasonal-printers-value")).toHaveTextContent("0");

    wasmClient.dispose();
  });

  it.each([
    [
      "/tco",
      "en",
      "Based on editable assumptions, not quotes. See Methodology & Assumptions.",
      "Methodology & Assumptions",
    ],
    [
      "/fr/tco",
      "fr",
      "Calcul fondé sur des hypothèses modifiables, pas sur des devis. Voir Méthodologie et hypothèses.",
      "Méthodologie et hypothèses",
    ],
  ] as const)("puts the assumption note right under the savings figure on %s", (path, locale, note, section) => {
    const wasmClient = createFakeWasmClient();
    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath={path}
        initialLocale={locale}
        referenceDate="2026-04-01"
      />,
    );

    const noteElement = screen.getByText(note);
    expect(noteElement).toBeVisible();
    expect(noteElement.previousElementSibling).toContainElement(screen.getByTestId("tco-net-savings"));
    // The section named by the note exists on the page.
    expect(screen.getByRole("region", { name: section })).toBeInTheDocument();

    wasmClient.dispose();
  });

  it("discloses a dated methodology whose figures follow the current assumptions", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/tco"
        initialLocale="en"
        referenceDate="2031-01-01"
      />,
    );

    const methodology = screen.getByRole("region", { name: "Methodology & Assumptions" });
    expect(methodology).toHaveAttribute("data-testid", "tco-methodology");
    // A fixed date from the source: the visitor's 2031 reference date does not move it.
    expect(methodology.querySelector("time")).toHaveAttribute("datetime", "2026-12-22");
    for (const heading of ["Zetik list prices", "Editable assumptions", "Calculation rules"]) {
      expect(within(methodology).getByRole("heading", { level: 3, name: heading })).toBeVisible();
    }
    for (const figure of ["€190", "€490", "€590", "€890", "15%", "€280", "10%", "€4,000", "€1,000", "€1,500"]) {
      expect(methodology).toHaveTextContent(figure);
    }
    expect(methodology).not.toHaveTextContent("In use:");

    await user.click(screen.getByTestId("tco-assumptions-toggle"));
    fireEvent.change(screen.getByTestId("tco-assumption-per-printer"), {
      target: { value: "300" },
    });
    expect(screen.getByTestId("tco-method-legacyLicense")).toHaveTextContent("€280");
    expect(screen.getByTestId("tco-method-legacyLicense")).toHaveTextContent("In use: €300");

    await user.click(screen.getByRole("button", { name: "FR" }));
    const french = screen.getByRole("region", { name: "Méthodologie et hypothèses" });
    expect(french.querySelector("time")).toHaveAttribute("datetime", "2026-12-22");
    expect(french).toHaveTextContent("Hypothèses modifiables");
    expect(screen.getByTestId("tco-method-legacyLicense")).toHaveTextContent(
      /Valeur utilisée : 300\s€/,
    );

    wasmClient.dispose();
  });

  it("frames /pricing with a hero band, 15% annual discount note, carbon-dark ink on orange Pro CTAs, and plain matrix surface", () => {
    const wasmClient = createFakeWasmClient();

    const { rerender } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/pricing"
        initialLocale="en"
        portalUrl=""
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("pricing-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();
    expect(screen.getByTestId("pricing-matrix")).not.toHaveClass("zetik-hero-grid");
    expect(screen.getByTestId("pricing-card-enterprise")).toHaveTextContent(/€590/);
    expect(screen.getByTestId("pricing-annual-discount-note")).toHaveTextContent(/15%/);

    const unsetProCta = screen.getByTestId("pricing-cta-pro-tco");
    expect(unsetProCta.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(unsetProCta.className).not.toContain("text-white");

    rerender(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/pricing"
        initialLocale="en"
        portalUrl="https://portal.zetik.example/"
        referenceDate="2026-04-01"
      />,
    );

    const liveProCta = screen.getByTestId("pricing-cta-pro");
    expect(liveProCta.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(liveProCta.className).not.toContain("text-white");
    expect(
      screen.getByText(new RegExp(`signed v${RELEASE_MANIFEST.releaseVersion} appliances`)),
    ).toBeInTheDocument();

    wasmClient.dispose();
  });

  it("frames /downloads with sealed release appliance cards, zero .xva/.vhdx placeholders, working binary/repo tabs, and mechanical copy icon swap", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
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
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("downloads-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();
    expect(hero).toHaveTextContent(`v${RELEASE_MANIFEST.releaseVersion}`);
    expect(hero).not.toHaveTextContent(/v1\.4\.2/i);

    const page = screen.getByTestId("downloads-page");
    expect(page).not.toHaveTextContent(/\.xva\b/i);
    expect(screen.getByTestId("downloads-section-appliance")).toHaveTextContent(/\.vhdx\b/i);
    expect(screen.getByTestId("nis2-compliance-matrix")).not.toHaveClass("zetik-hero-grid");

    // Primary appliance card download link uses carbon-dark ink on orange.
    const primaryLink = screen.getByTestId("artifact-link-zetik-os-ova-x86_64");
    expect(primaryLink.className).not.toContain("text-white");

    // Binary architecture filter tab.
    await user.click(screen.getByTestId("downloads-edge-tab-ARM64"));
    expect(
      screen.queryByTestId("artifact-row-zetik-edge-linux-x86_64-musl"),
    ).not.toBeInTheDocument();
    expect(screen.getByTestId("artifact-row-zetik-edge-linux-aarch64-musl")).toBeInTheDocument();
    await user.click(screen.getByTestId("downloads-edge-tab-all"));
    expect(screen.getByTestId("artifact-row-zetik-edge-linux-x86_64-musl")).toBeInTheDocument();

    // Package manager filter tab.
    await user.click(screen.getByTestId("downloads-pkg-tab-dnf"));
    expect(screen.queryByTestId("pkg-repo-apt")).not.toBeInTheDocument();
    expect(screen.getByTestId("pkg-repo-dnf")).toBeInTheDocument();
    await user.click(screen.getByTestId("downloads-pkg-tab-all"));
    expect(screen.getByTestId("pkg-repo-apt")).toBeInTheDocument();

    // Mechanical icon confirmation flip on copy.
    const copyBtn = screen.getByTestId("copy-cold-root-fingerprint");
    await user.click(copyBtn);
    expect(copyBtn.querySelector(".zetik-icon-swap")).toBeInTheDocument();
    expect(copyBtn).toHaveTextContent(/Copied/i);

    wasmClient.dispose();
  });

  it("renders the documentation category in EN and FR when present in the manifest and omits an empty section", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: writeTextMock },
      configurable: true,
    });

    const manifestWithoutDocs: ReleaseManifest = {
      ...RELEASE_MANIFEST,
      artifacts: RELEASE_MANIFEST.artifacts.filter((a) => a.category !== "documentation"),
    };

    // Manifest without documentation artifacts -> no empty section, NIS2 stays #5.
    const { unmount } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/downloads"
        initialLocale="en"
        referenceDate="2026-04-01"
        pages={{ downloads: () => <DownloadsPage manifest={manifestWithoutDocs} /> }}
      />,
    );
    expect(screen.queryByTestId("downloads-section-documentation")).not.toBeInTheDocument();
    expect(screen.getByTestId("nis2-compliance-matrix")).toHaveTextContent(/^5\./);
    unmount();

    const liveDocs = RELEASE_MANIFEST.artifacts.find((a) => a.category === "documentation");
    expect(liveDocs).toBeDefined();
    if (!liveDocs) {
      wasmClient.dispose();
      return;
    }

    const enRender = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/downloads"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );
    expect(screen.getByTestId("downloads-section-documentation")).toHaveTextContent(
      /5\. Offline Documentation Archive/i,
    );
    expect(screen.getByTestId("nis2-compliance-matrix")).toHaveTextContent(/^6\./);
    const docsRow = screen.getByTestId("artifact-row-zetik-docs-offline");
    expect(docsRow).toHaveTextContent("Zetik Offline Documentation (EN / FR + Pagefind)");
    expect(screen.getByTestId("artifact-link-zetik-docs-offline")).toHaveAttribute(
      "href",
      liveDocs.downloadPath,
    );
    expect(screen.getByTestId("artifact-link-zetik-docs-offline")).toHaveAttribute(
      "download",
      liveDocs.fileName,
    );
    expect(screen.getByTestId("artifact-sha512-zetik-docs-offline")).toHaveTextContent(
      liveDocs.sha512,
    );
    const copyDocsBtn = screen.getByTestId("copy-sha512-zetik-docs-offline");
    await user.click(copyDocsBtn);
    expect(writeTextMock).toHaveBeenCalledWith(liveDocs.sha512);
    expect(copyDocsBtn.querySelector(".zetik-icon-swap")).toBeInTheDocument();
    enRender.unmount();

    // French localization against live sealed v1.2.0 manifest.
    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/fr/downloads"
        initialLocale="fr"
        referenceDate="2026-04-01"
      />,
    );
    expect(screen.getByTestId("downloads-section-documentation")).toHaveTextContent(
      /5\. Archive de documentation hors-ligne/i,
    );
    expect(screen.getByTestId("artifact-row-zetik-docs-offline")).toHaveTextContent(
      "Documentation hors-ligne Zetik (EN / FR + Pagefind)",
    );
    expect(screen.getByTestId("nis2-compliance-matrix")).toHaveTextContent(/^6\./);
    expect(fetchSpy).not.toHaveBeenCalled();

    wasmClient.dispose();
  });
});
