import fs from "node:fs";
import { expect, test } from "@playwright/test";
import {
  STUDIO_ORIGIN,
  WEB_PORTAL_ORIGIN,
  installAirGapGuard,
  readThermalCanvasStats,
} from "./airgap-guard.js";

const SAMPLE_ZPL_PAYLOAD = [
  "^XA",
  "^PW812",
  "^LL480",
  "^FO40,40^A0N,30,30^FDBarTender Legacy Export^FS",
  "^FO40,120^BY3^BCN,120,Y,N,N^FH\\^FD>;>8010345678901234010LOT2026A\\1d21SN20270001^FS",
  "^XZ",
].join("\n");

test.describe("Web Portal 6-Route Bilingual Shell, Home Studio Live & /checker E2E (100% air-gap)", () => {
  test("renders Home Zetik Studio Live on /, regenerates pixels on edit & DPI toggle, routes CTAs, and hands off #ir= to Studio", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/`);

    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
    await expect(page.getByTestId("studio-live-widget")).toBeVisible();
    await expect(page.getByTestId("studio-live-iso-grade")).toContainText(/ISO Grade A/i);

    // Verify real thermal pixels render on initial load at 300 DPI.
    await expect(page.getByTestId("studio-live-canvas")).toBeVisible();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    const initialStats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
    expect(initialStats.width).toBeGreaterThan(0);
    expect(initialStats.height).toBeGreaterThan(0);
    expect(initialStats.lightPixels).toBeGreaterThan(0);

    // Edit Lot and Best-Before fields and switch 203 -> 600 DPI.
    await page.getByTestId("studio-live-lot-input").fill("LOT2027LIVE");
    await page.getByTestId("studio-live-best-before-input").fill("280630");

    await page.getByTestId("studio-live-dpi-203").click();
    await expect(page.getByTestId("studio-live-metrics")).toContainText("203 DPI");
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.width;
      })
      .toBeLessThan(initialStats.width);

    await page.getByTestId("studio-live-dpi-600").click();
    await expect(page.getByTestId("studio-live-metrics")).toContainText("600 DPI");
    await expect(page.getByTestId("studio-live-iso-grade")).toContainText(/ISO Grade A/i);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.width;
      })
      .toBeGreaterThan(initialStats.width);

    // Verify one-click #ir= handoff from Home Zetik Studio Live to Zetik Studio.
    const [studioPage] = await Promise.all([
      context.waitForEvent("page"),
      page.getByTestId("studio-live-handoff-button").click(),
    ]);

    await studioPage.waitForLoadState("domcontentloaded");
    expect(new URL(studioPage.url()).origin).toBe(STUDIO_ORIGIN);
    await expect(studioPage.getByTestId("studio-persistence-notice")).toContainText(
      "#ir= handoff",
    );
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          studioPage,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);
    await studioPage.close();

    // Verify dual primary CTAs route to /downloads and /playground?scenario=2.
    await page.getByTestId("home-cta-downloads").click();
    await expect(page).toHaveURL(`${WEB_PORTAL_ORIGIN}/downloads`);
    await expect(page.getByTestId("downloads-page")).toBeVisible();

    await page.getByTestId("nav-home").click();
    await page.getByTestId("home-cta-migrate").click();
    await expect(page).toHaveURL(`${WEB_PORTAL_ORIGIN}/playground?scenario=2`);
    await expect(page.getByTestId("scenario-2-panel")).toBeVisible();

    airGap.assertZeroExternalRequests();
  });

  test("audits a raw GS1 string and a dropped .zpl file on /checker, then downloads a real pdf-lib PDF audit report", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/checker`);

    // Initial audit completes with compliant GS1 status and non-empty thermal canvas.
    await expect(page.getByTestId("portal-gs1-status")).toBeVisible();
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");

    // 1. Audit a raw GS1 string containing an explicit <GS> FNC1 separator.
    const textarea = page.getByTestId("checker-input-textarea");
    await textarea.fill("010345678901234010LOT2026A<GS>17271231");
    await page.getByTestId("checker-run-button").click();

    await expect(page.getByTestId("detected-format-badge")).toContainText("RAW_GS1");
    await expect(page.getByTestId("portal-gs1-status")).toContainText(/Compliant/i);

    // Verify real thermal RGBA pixels are rendered in the Checker preview canvas.
    const portalCanvas = page.locator("canvas").first();
    await expect(portalCanvas).toBeVisible();
    const portalStats = await readThermalCanvasStats(page, "canvas >> nth=0");
    expect(portalStats.width).toBeGreaterThan(0);
    expect(portalStats.height).toBeGreaterThan(0);
    expect(portalStats.darkPixels).toBeGreaterThan(0);
    expect(portalStats.lightPixels).toBeGreaterThan(0);

    // 2. Upload a legacy .zpl file and verify extraction + GS1 audit.
    await page.getByTestId("checker-file-input").setInputFiles({
      name: "legacy-pallet.zpl",
      mimeType: "text/plain",
      buffer: Buffer.from(SAMPLE_ZPL_PAYLOAD, "utf8"),
    });

    await expect(page.getByTestId("detected-format-badge")).toContainText("ZPL");
    await expect(page.getByTestId("partial-extraction-notice")).toBeVisible();
    await expect(page.getByTestId("portal-gs1-status")).toContainText(/Compliant/i);

    // 3. Download real client-side PDF audit report via lazy-loaded pdf-lib.
    const [pdfDownload] = await Promise.all([
      page.waitForEvent("download"),
      page.getByTestId("download-pdf-button").click(),
    ]);
    expect(pdfDownload.suggestedFilename()).toBe("zetik-gs1-readiness-audit.pdf");
    const pdfPath = await pdfDownload.path();
    expect(pdfPath).toBeTruthy();
    const pdfBytes = fs.readFileSync(pdfPath as string);
    expect(pdfBytes.byteLength).toBeGreaterThan(1_000);
    expect(pdfBytes.subarray(0, 5).toString("ascii")).toBe("%PDF-");

    airGap.assertZeroExternalRequests();
  });

  test("hands off an audited label from /checker to Zetik Studio via #ir= URL fragment with zero server calls", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/checker`);
    await expect(page.getByTestId("studio-handoff-button")).toBeVisible();

    // Trigger one-click "Open and fix in Zetik Studio" and capture the opened Studio tab.
    const [studioPage] = await Promise.all([
      context.waitForEvent("page"),
      page.getByTestId("studio-handoff-button").click(),
    ]);

    await studioPage.waitForLoadState("domcontentloaded");
    expect(new URL(studioPage.url()).origin).toBe(STUDIO_ORIGIN);

    // Studio decodes #ir=, saves locally to IndexedDB, and displays confirmation notice.
    await expect(studioPage.getByTestId("studio-persistence-notice")).toContainText(
      "#ir= handoff",
    );

    // Real zetik-wasm Worker inside Studio renders the handed-off label to <canvas>.
    await expect(studioPage.getByTestId("studio-preview-canvas")).toBeVisible();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          studioPage,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    const studioStats = await readThermalCanvasStats(
      studioPage,
      '[data-testid="studio-preview-canvas"]',
    );
    expect(studioStats.width).toBeGreaterThan(0);
    expect(studioStats.height).toBeGreaterThan(0);
    expect(studioStats.lightPixels).toBeGreaterThan(0);

    airGap.assertZeroExternalRequests();
  });

  test("runs Playground Scenario 1 (EU INCO 1169/2011 multi-DPI) with live allergen highlighting and #ir= handoff", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground`);

    await expect(page.getByTestId("playground-page")).toBeVisible();
    await expect(page.getByTestId("playground-tab-1")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("scenario-1-panel")).toBeVisible();
    await expect(page.getByTestId("inco-floor-badge")).toBeVisible();

    // Switch to French and verify Annex II allergen highlighting.
    await page.getByTestId("inco-lang-fr").click();
    await expect(page.getByTestId("inco-allergen-mark").first()).toBeVisible();
    expect(await page.getByTestId("inco-allergen-mark").count()).toBeGreaterThan(0);

    // Switch to German compound-word highlighting and test cocoa butter false-positive exclusion.
    await page.getByTestId("inco-lang-de").click();
    await page
      .getByTestId("inco-ingredients-input")
      .fill("Wasser, Weizenmehl, Vollmilchpulver, Kakaobutter, Sojalecithin");
    const markedTexts = await page.getByTestId("inco-allergen-mark").allTextContents();
    expect(markedTexts.length).toBeGreaterThanOrEqual(3);
    expect(markedTexts.join(" ").toLowerCase()).not.toContain("kakaobutter");

    // Verify both 203 DPI and 600 DPI thermal canvases render real pixels with 600 DPI wider than 203 DPI.
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="inco-canvas-203"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="inco-canvas-600"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    const stats203 = await readThermalCanvasStats(page, '[data-testid="inco-canvas-203"]');
    const stats600 = await readThermalCanvasStats(page, '[data-testid="inco-canvas-600"]');
    expect(stats600.width).toBeGreaterThan(stats203.width);
    await expect(page.getByTestId("inco-dpi-card-203")).toContainText(/ISO Grade [AB]/i);
    await expect(page.getByTestId("inco-dpi-card-600")).toContainText(/ISO Grade [AB]/i);

    // Verify #ir= handoff to Zetik Studio.
    const [studioPage] = await Promise.all([
      context.waitForEvent("page"),
      page.getByTestId("inco-handoff-button").click(),
    ]);
    await studioPage.waitForLoadState("domcontentloaded");
    expect(new URL(studioPage.url()).origin).toBe(STUDIO_ORIGIN);
    await expect(studioPage.getByTestId("studio-persistence-notice")).toContainText(
      "#ir= handoff",
    );
    await studioPage.close();

    airGap.assertZeroExternalRequests();
  });

  test("runs Playground Scenario 2 (Zetik Migrate Live) with .zpl upload, reconstructed layers, optical overlay, and #ir= handoff", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=2`);

    await expect(page.getByTestId("playground-tab-2")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("scenario-2-panel")).toBeVisible();

    // Wait for initial preset migration, then upload a real .zpl file.
    await expect(page.getByTestId("migrate-verdict-badge")).toBeVisible();
    await page.getByTestId("migrate-file-input").setInputFiles({
      name: "bartender-export.zpl",
      mimeType: "text/plain",
      buffer: Buffer.from(SAMPLE_ZPL_PAYLOAD, "utf8"),
    });

    await expect(page.getByTestId("migrate-verdict-badge")).toBeVisible();
    await expect(page.getByTestId("migrate-pixel-match")).toBeVisible();
    await expect(page.getByTestId("migrate-layers-list")).toBeVisible();

    // Verify optical comparison canvas renders real pixels across overlay, reference, and reconstructed modes.
    await expect(page.getByTestId("migrate-overlay-legend")).toBeVisible();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="migrate-comparison-canvas"]',
        );
        return stats.opaquePixels;
      })
      .toBeGreaterThan(0);

    await page.getByTestId("migrate-view-reference").click();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="migrate-comparison-canvas"]',
        );
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    await page.getByTestId("migrate-view-reconstructed").click();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="migrate-comparison-canvas"]',
        );
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    await page.getByTestId("migrate-view-overlay").click();
    await expect(page.getByTestId("migrate-overlay-legend")).toBeVisible();

    // Verify #ir= handoff of the migrated .zpl label from Scenario 2 to Zetik Studio.
    const [studioPage] = await Promise.all([
      context.waitForEvent("page"),
      page.getByTestId("migrate-handoff-button").click(),
    ]);
    await studioPage.waitForLoadState("domcontentloaded");
    expect(new URL(studioPage.url()).origin).toBe(STUDIO_ORIGIN);
    await expect(studioPage.getByTestId("studio-persistence-notice")).toContainText(
      "#ir= handoff",
    );
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          studioPage,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);
    await studioPage.close();

    // Also test NiceLabel preset to verify extracted variables and diagnostics.
    await page.getByTestId("migrate-preset-nicelabel-zpl-variables").click();
    await expect(page.getByTestId("migrate-variables-list")).toBeVisible();
    await expect(page.getByTestId("migrate-diagnostics-list")).toBeVisible();

    airGap.assertZeroExternalRequests();
  });

  test("runs Playground Scenario 3 (Virtual SICS Scale & Zetik Station) Auto-Print and Match & Verify", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=3`);

    await expect(page.getByTestId("playground-tab-3")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("scenario-3-panel")).toHaveAttribute("data-theme", "dark");
    await expect(page.getByTestId("station-phase-badge")).toHaveAttribute("data-phase", "IDLE");

    // Place a 4.850 kg parcel on the virtual Mettler-Toledo SICS scale and wait for Auto-Print.
    await page.getByTestId("station-preset-4850").click();
    await expect(page.getByTestId("station-weight-readout")).toContainText("4.850");
    await expect(page.getByTestId("station-sics-frame")).toContainText("4.850");

    await expect(page.getByTestId("station-phase-badge")).toHaveAttribute(
      "data-phase",
      "AUTO_PRINTED",
    );
    await expect(page.getByTestId("station-print-counter")).toContainText("1");
    await expect(page.getByTestId("station-print-ledger")).toBeVisible();

    // Verify real 203 DPI thermal parcel bitmap rendered via zetik-wasm.
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="station-thermal-canvas"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    // Match & Verify: valid scan -> MATCH, wrong barcode -> MISMATCH.
    await page.getByTestId("station-scan-valid-button").click();
    await expect(page.getByTestId("station-verify-result")).toHaveAttribute(
      "data-status",
      "MATCH",
    );

    await page.getByTestId("station-scan-mismatch-button").click();
    await expect(page.getByTestId("station-verify-result")).toHaveAttribute(
      "data-status",
      "MISMATCH",
    );

    airGap.assertZeroExternalRequests();
  });

  test("runs Playground Scenario 4 (Four-Eyes 21 CFR Part 11) with FourEyesComparator, Ed25519+ML-DSA-65 seal, and live 1-bit tamper rejection", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=4`);

    await expect(page.getByTestId("playground-tab-4")).toHaveAttribute("aria-selected", "true");
    await expect(page.getByTestId("scenario-4-panel")).toBeVisible();
    await expect(page.getByTestId("four-eyes-comparator-wrapper")).toBeVisible();
    await expect(page.getByTestId("pqc-ephemeral-notice")).toBeVisible();

    // Wait for shared FourEyesComparator to resolve the 300 DPI revision diff and paint pixels.
    await expect(page.getByTestId("four-eyes-diff-summary")).toBeVisible();
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="comparator-canvas"] >> nth=0',
        );
        return stats.opaquePixels;
      })
      .toBeGreaterThan(0);

    // Sign the 21 CFR Part 11 approval with real Ed25519 + ML-DSA-65 composite PQC seal in Wasm.
    await page.getByTestId("pqc-reviewer-input").fill("qa.director@pharma-eu.example");
    await page.getByTestId("pqc-meaning-select").selectOption("APPROVED_FOR_PRODUCTION");
    await page
      .getByTestId("pqc-reason-input")
      .fill("Cold-chain storage warning and GS1 DataMatrix 375um upgrade verified.");
    await page.getByTestId("pqc-sign-button").click();

    await expect(page.getByTestId("pqc-seal-card")).toBeVisible();
    await expect(page.getByTestId("pqc-ephemeral-badge")).toBeVisible();
    await expect(page.getByTestId("pqc-suite-id")).toContainText("Ed25519+ML-DSA-65");
    await expect(page.getByTestId("pqc-domain")).toContainText("zetik.v1.sig.template-approval");
    await expect(page.getByTestId("pqc-sig-bytes")).toContainText("3374");
    await expect(page.getByTestId("pqc-revision-sha512")).toBeVisible();

    // Live cryptographic verification: intact passes, 1-bit tamper on Ed25519 / ML-DSA-65 / payload fails.
    await page.getByTestId("pqc-verify-intact-button").click();
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "true");
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-target", "intact");

    await page.getByTestId("pqc-tamper-ed25519-button").click();
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "false");
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-target", "ed25519");

    await page.getByTestId("pqc-tamper-mldsa-button").click();
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "false");
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute(
      "data-target",
      "ml_dsa_65",
    );

    await page.getByTestId("pqc-tamper-payload-button").click();
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-valid", "false");
    await expect(page.getByTestId("pqc-verify-result")).toHaveAttribute("data-target", "payload");

    airGap.assertZeroExternalRequests();
  });

  test("simulates 36-month TCO/ROI on /tco, edits competitor assumptions, and downloads a valid %PDF- Budget Executive Summary", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/tco`);

    await expect(page.getByTestId("tco-page")).toBeVisible();
    const initialSavings = await page.getByTestId("tco-net-savings").textContent();
    expect(initialSavings).toBeTruthy();

    // Adjust sliders directly and verify KPI updates.
    await page.getByTestId("tco-sites-slider").fill("3");
    await page.getByTestId("tco-printers-slider").fill("60");
    await expect(page.getByTestId("tco-sites-value")).toContainText("3");
    await expect(page.getByTestId("tco-printers-value")).toContainText("60");
    await expect(page.getByTestId("tco-net-savings")).not.toHaveText(initialSavings ?? "");

    // Apply Scenario B preset and edit competitor assumptions in the drawer.
    await page.getByTestId("tco-preset-scenario-b").click();
    await expect(page.getByTestId("tco-sites-value")).toContainText("3");
    await expect(page.getByTestId("tco-printers-value")).toContainText("80");

    const legacyBeforeEdit = await page.getByTestId("tco-legacy-total").textContent();
    await page.getByTestId("tco-assumptions-toggle").click();
    await expect(page.getByTestId("tco-assumptions-drawer")).toBeVisible();
    await page.getByTestId("tco-assumption-per-printer").fill("340");
    await expect(page.getByTestId("tco-legacy-total")).not.toHaveText(legacyBeforeEdit ?? "");
    await page.getByTestId("tco-assumptions-reset").click();
    await expect(page.getByTestId("tco-legacy-total")).toHaveText(legacyBeforeEdit ?? "");

    // Download client-side Budget Executive Summary PDF via lazy-loaded pdf-lib.
    const [pdfDownload] = await Promise.all([
      page.waitForEvent("download"),
      page.getByTestId("tco-download-pdf-button").click(),
    ]);
    expect(pdfDownload.suggestedFilename()).toMatch(/^zetik-tco-budget-summary-.*-en\.pdf$/);
    const pdfPath = await pdfDownload.path();
    expect(pdfPath).toBeTruthy();
    const pdfBytes = fs.readFileSync(pdfPath as string);
    expect(pdfBytes.byteLength).toBeGreaterThan(1_000);
    expect(pdfBytes.subarray(0, 5).toString("ascii")).toBe("%PDF-");

    airGap.assertZeroExternalRequests();
  });

  test("renders transparent /pricing and air-gap /downloads with Cold Root fingerprint and NIS2 matrix", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/pricing`);
    await expect(page.getByTestId("pricing-page")).toBeVisible();
    await expect(page.getByTestId("pricing-card-community")).toBeVisible();
    await expect(page.getByTestId("pricing-card-pro")).toBeVisible();
    await expect(page.getByTestId("pricing-card-enterprise")).toBeVisible();
    await expect(page.getByTestId("pricing-matrix")).toBeVisible();
    await expect(page.getByTestId("pricing-row-printers-users")).toBeVisible();
    await expect(page.getByTestId("pricing-phase0-notice")).toBeVisible();

    await page.goto(`${WEB_PORTAL_ORIGIN}/downloads`);
    await expect(page.getByTestId("downloads-page")).toBeVisible();
    await expect(page.getByTestId("downloads-release-meta")).toBeVisible();
    await expect(page.getByTestId("cold-root-card")).toBeVisible();
    await expect(page.getByTestId("cold-root-fingerprint")).toContainText(/[0-9a-f]{64,}/i);
    await expect(page.getByTestId("downloads-section-appliance")).toBeVisible();
    await expect(page.getByTestId("downloads-section-edge")).toBeVisible();
    await expect(page.getByTestId("downloads-section-erp")).toBeVisible();
    await expect(page.getByTestId("downloads-section-pkg-repo")).toBeVisible();
    await expect(page.getByTestId("pkg-repo-apt-commands")).toContainText(
      "https://packages.zetik.io/community/gpg.asc",
    );
    await expect(page.getByTestId("pkg-repo-apt-commands")).toContainText(
      "https://packages.zetik.io/community/apt stable main",
    );
    await expect(page.getByTestId("pkg-repo-apt-commands")).toContainText("zetik-edge");
    await expect(page.getByTestId("pkg-repo-dnf-commands")).toContainText(
      "https://packages.zetik.io/community/rpm/$basearch",
    );
    await expect(page.getByTestId("pkg-repo-dnf-commands")).toContainText(
      "https://packages.zetik.io/community/gpg.asc",
    );
    await expect(page.getByTestId("pkg-repo-dnf-commands")).toContainText("zetik-edge");
    await expect(page.getByTestId("nis2-compliance-matrix")).toBeVisible();

    airGap.assertZeroExternalRequests();
  });

  test("loads all six nested prerendered /fr/* routes directly with root-absolute assets, zero console/network errors, and EN/FR sync", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    const failedResponses: string[] = [];

    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });
    page.on("response", (res) => {
      if (res.status() >= 400) {
        failedResponses.push(`${res.status()} ${res.url()}`);
      }
    });

    const frRoutes: ReadonlyArray<{ path: string; testId: string }> = [
      { path: "/fr/", testId: "studio-live-widget" },
      { path: "/fr/checker/", testId: "portal-gs1-status" },
      { path: "/fr/playground/", testId: "playground-page" },
      { path: "/fr/tco/", testId: "tco-page" },
      { path: "/fr/pricing/", testId: "pricing-page" },
      { path: "/fr/downloads/", testId: "downloads-page" },
    ];

    for (const route of frRoutes) {
      await page.goto(`${WEB_PORTAL_ORIGIN}${route.path}`);
      await expect(page.getByTestId("zero-cloud-banner")).toContainText(/0 octet/i);
      await expect(page.getByTestId(route.testId)).toBeVisible();
    }

    // Last route visited in the loop above is /fr/downloads/: verify French apt/dnf repo setup.
    await expect(page.getByTestId("downloads-section-pkg-repo")).toBeVisible();
    await expect(page.getByTestId("downloads-section-pkg-repo")).toContainText(
      /Paquets Linux natifs/i,
    );
    await expect(page.getByTestId("pkg-repo-apt-commands")).toContainText(
      "https://packages.zetik.io/community/gpg.asc",
    );
    await expect(page.getByTestId("pkg-repo-dnf-commands")).toContainText(
      "https://packages.zetik.io/community/rpm/$basearch",
    );

    // Verify thermal Wasm rendering on nested /fr/ and /fr/checker/ plus FR -> EN sync.
    await page.goto(`${WEB_PORTAL_ORIGIN}/fr/`);
    await expect(page.getByTestId("studio-live-iso-grade")).toContainText(/Grade ISO A/i);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    await page.goto(`${WEB_PORTAL_ORIGIN}/fr/checker/`);
    await expect(page.getByTestId("portal-gs1-status")).toContainText(/Conforme/i);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, "canvas >> nth=0");
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    await page.getByRole("button", { name: "EN", exact: true }).click();
    await expect(page).toHaveURL(`${WEB_PORTAL_ORIGIN}/checker`);
    await expect(page.getByTestId("portal-gs1-status")).toContainText(/Compliant/i);

    expect(consoleErrors, `Console errors on /fr/* routes: ${consoleErrors.join("; ")}`).toEqual(
      [],
    );
    expect(pageErrors, `Uncaught page errors on /fr/* routes: ${pageErrors.join("; ")}`).toEqual(
      [],
    );
    expect(
      failedResponses,
      `Failed asset/HTTP responses on /fr/* routes: ${failedResponses.join("; ")}`,
    ).toEqual([]);

    airGap.assertZeroExternalRequests();
  });
});
