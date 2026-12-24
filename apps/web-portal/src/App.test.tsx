import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  IR_HANDOFF_PREFIX,
  SAMPLE_LABEL_DOCUMENT,
  decodeIrHandoffFragment,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";
import { RELEASE_MANIFEST } from "./downloads/release-manifest.js";

describe("@zetik/web-portal bilingual shell & Home Zetik Studio Live", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("navigates across the 6 main routes and synchronizes EN <-> FR with History API paths", async () => {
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

    // Navigate through the 6 main canonical English routes.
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
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Conforme$/);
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

  it("hides the Docs navbar link when docsUrl is unset and renders locale-aware EN/FR Docs links when configured", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    const { rerender } = render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        initialTheme="light"
        docsUrl=""
        referenceDate="2026-04-01"
      />,
    );

    expect(screen.queryByTestId("nav-docs")).not.toBeInTheDocument();

    rerender(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        initialTheme="light"
        docsUrl="https://docs.zetik.io/"
        referenceDate="2026-04-01"
      />,
    );

    const enDocsLink = screen.getByTestId("nav-docs");
    expect(enDocsLink).toHaveAttribute("href", "https://docs.zetik.io/");
    expect(enDocsLink).toHaveAttribute("target", "_blank");
    expect(enDocsLink).toHaveAttribute("rel", "noopener noreferrer");
    expect(enDocsLink).toHaveTextContent(/Docs/i);

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByTestId("nav-docs")).toHaveAttribute("href", "https://docs.zetik.io/fr/");

    await user.click(screen.getByRole("button", { name: "EN" }));
    expect(screen.getByTestId("nav-docs")).toHaveAttribute("href", "https://docs.zetik.io/");

    wasmClient.dispose();
  });

  it("opens the privacy policy and terms of service from the footer in English and French", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    await user.click(
      within(screen.getByTestId("portal-footer")).getByRole("link", { name: "Privacy policy" }),
    );
    expect(window.location.pathname).toBe("/privacy");
    expect(document.title).toMatch(/privacy policy/i);
    const privacy = screen.getByTestId("privacy-page");
    expect(within(privacy).getByRole("heading", { level: 1 })).toHaveTextContent("Privacy policy");
    expect(within(privacy).getAllByRole("link", { name: "privacy@zetik.io" })[0]).toHaveAttribute(
      "href",
      "mailto:privacy@zetik.io",
    );

    await user.click(
      within(screen.getByTestId("portal-footer")).getByRole("link", { name: "Terms of service" }),
    );
    expect(window.location.pathname).toBe("/terms");
    expect(screen.getByTestId("terms-page")).toHaveTextContent("GPL-3.0-or-later");

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(window.location.pathname).toBe("/fr/terms");
    expect(
      within(screen.getByTestId("terms-page")).getByRole("heading", { level: 1 }),
    ).toHaveTextContent("Conditions d'utilisation");

    await user.click(
      within(screen.getByTestId("portal-footer")).getByRole("link", { name: "Confidentialité" }),
    );
    expect(window.location.pathname).toBe("/fr/privacy");
    expect(screen.getByTestId("privacy-page")).toHaveTextContent("Politique de confidentialité");

    wasmClient.dispose();
  });

  it("renders unified header logo, compact zero-cloud pill, and 4-column footer with language selector across the 6 main routes", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        docsUrl="https://docs.zetik.io/"
        referenceDate="2026-04-01"
      />,
    );

    const brandLink = screen.getByTestId("portal-brand-link");
    expect(brandLink).toHaveTextContent("ZETIK");
    expect(brandLink.querySelector("svg")).toBeInTheDocument();

    const headerCta = screen.getByTestId("header-cta-playground");
    expect(headerCta).toHaveAttribute("href", "/playground");

    const routes = [
      "nav-home",
      "nav-checker",
      "nav-playground",
      "nav-tco",
      "nav-pricing",
      "nav-downloads",
    ] as const;

    for (const navId of routes) {
      await user.click(screen.getByTestId(navId));
      const pill = screen.getByTestId("zero-cloud-banner");
      expect(pill).toHaveTextContent("AIR-GAP SAFE");
      expect(pill).toHaveTextContent(/zero bytes leave/i);

      const footer = screen.getByTestId("portal-footer");
      expect(footer).toHaveTextContent("ZETIK");
      expect(footer).toHaveTextContent(/© 2026 Zetik/i);
      expect(within(footer).getByTestId("footer-col-products")).toBeInTheDocument();
      expect(within(footer).getByTestId("footer-col-compliance")).toBeInTheDocument();
      expect(within(footer).getByTestId("footer-col-resources")).toBeInTheDocument();
      expect(within(footer).getByTestId("footer-col-security")).toBeInTheDocument();
      expect(within(footer).getByRole("link", { name: /Documentation/i })).toHaveAttribute(
        "href",
        "https://docs.zetik.io/",
      );
      expect(within(footer).getByRole("link", { name: /GitHub/i })).toHaveAttribute(
        "href",
        "https://github.com/zetik-hq/zetik",
      );
      expect(within(footer).getByRole("link", { name: /Release Manifest/i })).toHaveAttribute(
        "href",
        "/downloads#release-manifest",
      );
      expect(within(footer).getByRole("link", { name: /Air-Gap Architecture/i })).toHaveAttribute(
        "href",
        "/downloads#appliances",
      );
      expect(within(footer).getByRole("link", { name: /Cold Root & SHA-512/i })).toHaveAttribute(
        "href",
        "/downloads#cold-root",
      );
      expect(within(footer).getByRole("link", { name: /NIS2 \/ ANSSI PQC/i })).toHaveAttribute(
        "href",
        "/downloads#nis2",
      );
    }

    // Footer language <select> switches EN -> FR cleanly without breaking header button selectors.
    const langSelect = screen.getByTestId("footer-language-select");
    await user.selectOptions(langSelect, "fr");
    expect(window.location.pathname).toBe("/fr/downloads");
    expect(document.getElementById("release-manifest")).toBeInTheDocument();
    expect(document.getElementById("appliances")).toBeInTheDocument();
    expect(document.getElementById("cold-root")).toBeInTheDocument();
    expect(document.getElementById("nis2")).toBeInTheDocument();
    expect(screen.getByTestId("zero-cloud-banner")).toHaveTextContent(/0 octet/i);
    expect(screen.getByTestId("nav-checker")).toHaveTextContent("Vérificateur GS1");
    expect(screen.getByTestId("nav-downloads")).toHaveTextContent("Téléchargements");
    expect(screen.getByTestId("portal-footer")).toHaveTextContent("Produits");
    expect(screen.getByTestId("portal-footer")).toHaveTextContent("Conformité");
    expect(screen.getByTestId("portal-footer")).toHaveTextContent("Ressources");
    expect(screen.getByTestId("portal-footer")).toHaveTextContent("Sécurité");

    // Header segmented button still resolves uniquely.
    await user.click(screen.getByRole("button", { name: "EN" }));
    expect(window.location.pathname).toBe("/downloads");
    expect(langSelect).toHaveValue("en");

    // Verify Playground badge localizes cleanly between EN and FR.
    await user.click(screen.getByTestId("nav-playground"));
    expect(screen.getByTestId("playground-airgap-badge")).toHaveTextContent("AIR-GAP LOCAL");
    await user.selectOptions(screen.getByTestId("footer-language-select"), "fr");
    expect(screen.getByTestId("playground-airgap-badge")).toHaveTextContent("LOCAL AIR-GAP");

    wasmClient.dispose();
  });

  it("renders editorial metrology hero, replayable scan line, 4-metric strip, 2x2 bento grid, and bottom CTA card on Home", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("home-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();

    // Active DPI button uses the thermal-orange-ink token rather than low-contrast white text.
    await waitFor(() => {
      expect(screen.getByTestId("studio-live-canvas")).toBeInTheDocument();
    });
    const activeDpi = screen.getByTestId("studio-live-dpi-300");
    expect(activeDpi).toHaveAttribute("aria-pressed", "true");
    expect(activeDpi.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(activeDpi.className).not.toContain("text-white");

    // Scan line cue renders once on mount, replays on click, and resets to idle on animationend so hover works again.
    const scanLineBefore = screen.getByTestId("studio-live-scan-line");
    expect(scanLineBefore).toHaveAttribute("data-scan-run", "0");
    expect(scanLineBefore).toHaveAttribute("aria-hidden", "true");
    await user.click(screen.getByTestId("studio-live-replay-scan"));
    const scanLineAfter = screen.getByTestId("studio-live-scan-line");
    expect(scanLineAfter).toHaveAttribute("data-scan-run", "1");
    expect(scanLineAfter).toHaveClass("zetik-scan-line--replay");
    fireEvent.animationEnd(scanLineAfter);
    expect(scanLineAfter).not.toHaveClass("zetik-scan-line--replay");
    expect(scanLineAfter).toHaveClass("zetik-scan-line--idle");

    // 4-metric strip.
    const metricsStrip = screen.getByTestId("home-metrics-strip");
    expect(metricsStrip).toHaveTextContent(/< 2 ms/);
    expect(metricsStrip).toHaveTextContent(/0 cloud calls/i);
    expect(metricsStrip).toHaveTextContent(/GS1 Grade A/i);
    expect(metricsStrip).toHaveTextContent(/Unlimited/i);

    // 2x2 capability bento grid.
    const bentoGrid = screen.getByTestId("home-bento-grid");
    expect(within(bentoGrid).getByTestId("bento-card-studio")).toHaveAttribute(
      "href",
      "/playground?scenario=1",
    );
    expect(within(bentoGrid).getByTestId("bento-card-hub-edge")).toHaveAttribute(
      "href",
      "/downloads",
    );
    expect(within(bentoGrid).getByTestId("bento-card-governance")).toHaveAttribute(
      "href",
      "/playground?scenario=4",
    );
    expect(within(bentoGrid).getByTestId("bento-card-station")).toHaveAttribute(
      "href",
      "/playground?scenario=3",
    );

    // Bottom CTA card referencing the sealed release manifest version.
    const bottomCta = screen.getByTestId("home-bottom-cta");
    expect(bottomCta).toHaveTextContent(`v${RELEASE_MANIFEST.releaseVersion}`);
    expect(within(bottomCta).getByTestId("home-bottom-cta-download")).toHaveAttribute(
      "href",
      "/downloads",
    );
    expect(within(bottomCta).getByTestId("home-bottom-cta-contact")).toHaveAttribute(
      "href",
      "mailto:sales@zetik.io",
    );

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
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Compliant$/);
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
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Conforme$/);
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
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Conforme$/);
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
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Compliant$/);
    expect(screen.getByTestId("regulatory-battery")).toHaveTextContent(/Ready|Pass|Compliant/i);

    wasmClient.dispose();
  });

  it.each([
    {
      locale: "en" as const,
      path: "/checker",
      compliant: "Compliant",
      nonCompliant: "Non-Compliant",
      reading: "This number is read as a GTIN",
    },
    {
      locale: "fr" as const,
      path: "/fr/checker",
      compliant: "Conforme",
      nonCompliant: "Non conforme",
      reading: "Ce nombre est lu comme un GTIN",
    },
  ])(
    "audits a typed EAN-13 as a GTIN and says so in $locale",
    async ({ locale, path, compliant, nonCompliant, reading }) => {
      const wasmClient = createFakeWasmClient();
      render(
        <WebPortalApp
          wasmClient={wasmClient}
          initialPath={path}
          initialLocale={locale}
          initialTheme="light"
          referenceDate="2026-04-01"
        />,
      );
      const audit = (text: string) => {
        fireEvent.change(screen.getByTestId("checker-input-textarea"), { target: { value: text } });
        fireEvent.click(screen.getByTestId("checker-run-button"));
      };

      audit("5901234123457");
      expect(await screen.findByTestId("typed-gtin-note")).toHaveTextContent(reading);
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(compliant);

      audit("4006381333932");
      await waitFor(() =>
        expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(nonCompliant),
      );
      expect(screen.getByTestId("typed-gtin-note")).toBeInTheDocument();

      audit("(17)271231");
      await waitFor(() => expect(screen.queryByTestId("typed-gtin-note")).not.toBeInTheDocument());

      wasmClient.dispose();
    },
  );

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
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Compliant$/);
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
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/^Compliant$/);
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

  it("frames /checker with a hero drafting band, exactly three real input tabs, and zero white-on-orange styling", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(
      <WebPortalApp
        wasmClient={wasmClient}
        initialPath="/checker"
        initialLocale="en"
        referenceDate="2026-04-01"
      />,
    );

    const hero = screen.getByTestId("checker-hero");
    expect(hero).toHaveClass("zetik-hero-grid");
    expect(hero.querySelector('[aria-hidden="true"].zetik-hero-rulers')).toBeInTheDocument();

    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((tab) => tab.id)).toEqual([
      "checker-mode-file",
      "checker-mode-gs1",
      "checker-mode-image",
    ]);

    const fileTab = screen.getByTestId("checker-mode-file");
    const gs1Tab = screen.getByTestId("checker-mode-gs1");
    expect(gs1Tab).toHaveAttribute("aria-selected", "true");
    await user.click(fileTab);
    expect(fileTab).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("checker-file-input")).toBeInTheDocument();

    await waitFor(() => {
      expect(screen.getByTestId("studio-handoff-button")).toBeInTheDocument();
    });
    const handoffBtn = screen.getByTestId("studio-handoff-button");
    expect(handoffBtn.className).not.toContain("text-white");
    expect(screen.getByTestId("checker-run-button").className).not.toContain("text-white");

    wasmClient.dispose();
  });
});
