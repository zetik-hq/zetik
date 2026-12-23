import fs from "node:fs";
import { expect, test, type BrowserContext, type Page } from "@playwright/test";
import { checkTapTargets, runA11yAudit } from "./a11y-helper.js";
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

  test("audits a typed EAN-13 on /checker and reports a wrong check digit", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await page.goto(`${WEB_PORTAL_ORIGIN}/checker`);
    await expect(page.getByTestId("portal-gs1-status")).toBeVisible();

    const textarea = page.getByTestId("checker-input-textarea");
    await textarea.fill("5901234123457");
    await page.getByTestId("checker-run-button").click();
    await expect(page.getByTestId("detected-format-badge")).toContainText("GTIN");
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");
    await expect(page.getByTestId("typed-gtin-note")).toContainText("audited as AI (01)");

    await textarea.fill("4006381333932");
    await page.getByTestId("checker-run-button").click();
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Non-Compliant");

    airGap.assertZeroExternalRequests();
  });

  test("audits a raw GS1 string and a dropped .zpl file on /checker, then downloads a real pdf-lib PDF audit report", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(`${WEB_PORTAL_ORIGIN}/checker`);

    // Initial audit completes and shows a GS1 status.
    await expect(page.getByTestId("portal-gs1-status")).toBeVisible();
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");

    // 1. Audit a raw GS1 string containing an explicit <GS> FNC1 separator.
    const textarea = page.getByTestId("checker-input-textarea");
    await textarea.fill("010345678901234010LOT2026A<GS>17271231");
    await page.getByTestId("checker-run-button").click();

    await expect(page.getByTestId("detected-format-badge")).toContainText("RAW_GS1");
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");
    await expect(page.getByTestId("sunrise-status")).toHaveText("Not ready for 2D");
    await expect(page.getByTestId("sunrise-violations")).toContainText(
      "Sunrise 2027 requires an uncompressed HTTPS GS1 Digital Link URI",
    );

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
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");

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

  test("simulates 36-month TCO/ROI on /tco, edits legacy suite assumptions, and downloads a valid %PDF- Budget Executive Summary", async ({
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

    // Apply the regulated multi-site preset and edit legacy suite assumptions in the drawer.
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

  test("copies and restores neutral shareable /tco URLs across EN and FR with history replacement, clamping, fallback, and air-gap safety", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await context.grantPermissions(["clipboard-read", "clipboard-write"], {
      origin: WEB_PORTAL_ORIGIN,
    });

    await page.goto(`${WEB_PORTAL_ORIGIN}/tco?utm=e2e-check#breakdown`);
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
    const historyLengthBefore = await page.evaluate(() => window.history.length);

    // Edit deployment inputs and custom assumptions.
    await page.getByTestId("tco-sites-slider").fill("4");
    await page.getByTestId("tco-printers-slider").fill("65");
    await page.getByTestId("tco-windows-sql-toggle").click();
    await page.getByTestId("tco-part11-toggle").click();
    await page.getByTestId("tco-tier-select").selectOption("enterprise_490");
    await page.getByTestId("tco-annual-discount-toggle").click();
    await page.getByTestId("tco-assumptions-toggle").click();
    await page.getByTestId("tco-assumption-per-printer").fill("320");
    await page.getByTestId("tco-assumption-escalation").fill("12");

    // URL replaced in place (zero extra history entries) while keeping unrelated query/hash state.
    expect(await page.evaluate(() => window.history.length)).toBe(historyLengthBefore);
    const currentUrl = new URL(page.url());
    expect(currentUrl.hash).toBe("#breakdown");
    expect(currentUrl.searchParams.get("utm")).toBe("e2e-check");
    expect(currentUrl.searchParams.get("sites")).toBe("4");
    expect(currentUrl.searchParams.get("printers")).toBe("65");
    expect(currentUrl.searchParams.get("winsql")).toBe("0");
    expect(currentUrl.searchParams.get("part11")).toBe("1");
    expect(currentUrl.searchParams.get("tier")).toBe("enterprise_490");
    expect(currentUrl.searchParams.get("annual")).toBe("1");
    expect(currentUrl.searchParams.get("license")).toBe("320");
    expect(currentUrl.searchParams.get("escalation")).toBe("12");

    const expectedZetikTotal = await page.getByTestId("tco-zetik-total").textContent();
    const expectedLegacyTotal = await page.getByTestId("tco-legacy-total").textContent();

    // Activate Copy share link via keyboard (Enter) under reduced motion.
    await page.emulateMedia({ reducedMotion: "reduce" });
    const copyBtn = page.getByTestId("tco-copy-link-button");
    await copyBtn.focus();
    await page.keyboard.press("Enter");
    await expect(copyBtn).toContainText("Link copied!");
    const swappedIcon = page.locator('[data-testid="tco-copy-link-button"] .zetik-icon-swap');
    await expect(swappedIcon).toBeVisible();
    const swapDuration = await swappedIcon.evaluate(
      (el) => window.getComputedStyle(el).animationDuration,
    );
    expect(Number.parseFloat(swapDuration)).toBeLessThanOrEqual(0.05);
    await page.emulateMedia({ reducedMotion: null });

    const copiedUrl = await page.evaluate(() => navigator.clipboard.readText());
    expect([...new URL(copiedUrl).searchParams.keys()].sort()).toEqual([
      "annual",
      "escalation",
      "gov",
      "infra",
      "license",
      "maint",
      "part11",
      "printers",
      "sites",
      "tier",
      "winsql",
    ]);
    expect(copiedUrl).not.toContain("utm=");
    expect(copiedUrl).not.toContain("#breakdown");
    expect(copiedUrl.startsWith(`${WEB_PORTAL_ORIGIN}/tco?`)).toBe(true);

    // Reload the copied URL in EN and confirm exact restoration.
    await page.goto(copiedUrl);
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
    await expect(page.getByTestId("tco-sites-value")).toHaveText("4");
    await expect(page.getByTestId("tco-printers-value")).toHaveText("65");
    await expect(page.getByTestId("tco-windows-sql-toggle")).not.toBeChecked();
    await expect(page.getByTestId("tco-part11-toggle")).toBeChecked();
    await expect(page.getByTestId("tco-tier-select")).toHaveValue("enterprise_490");
    await expect(page.getByTestId("tco-annual-discount-toggle")).toBeChecked();
    await expect(page.getByTestId("tco-assumptions-drawer")).toBeVisible();
    await expect(page.getByTestId("tco-assumption-per-printer")).toHaveValue("320");
    await expect(page.getByTestId("tco-assumption-escalation")).toHaveValue("12");
    await expect(page.getByTestId("tco-zetik-total")).toHaveText(expectedZetikTotal ?? "");
    await expect(page.getByTestId("tco-legacy-total")).toHaveText(expectedLegacyTotal ?? "");

    // Switch EN -> FR and verify query parameters survive on /fr/tco.
    await page.getByRole("button", { name: "FR", exact: true }).click();
    await expect(page).toHaveURL(/\/fr\/tco\?/);
    await expect(page.getByTestId("tco-copy-link-button")).toContainText(
      "Copier le lien de partage",
    );
    await expect(page.getByTestId("tco-sites-value")).toHaveText("4");
    await expect(page.getByTestId("tco-printers-value")).toHaveText("65");

    // Load FR mirror directly.
    const frUrl = copiedUrl.replace("/tco?", "/fr/tco?");
    await page.goto(frUrl);
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
    await expect(page.getByTestId("tco-sites-value")).toHaveText("4");
    await expect(page.getByTestId("tco-printers-value")).toHaveText("65");
    await expect(page.getByTestId("tco-assumption-per-printer")).toHaveValue("320");

    // Out-of-range clamps, unknown keys are ignored, and negative/non-numeric fall back with zero NaN.
    await page.goto(
      `${WEB_PORTAL_ORIGIN}/tco?sites=999&printers=-10&license=abc&escalation=85&unknown=1`,
    );
    await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
    await expect(page.getByTestId("tco-sites-value")).toHaveText("50");
    await expect(page.getByTestId("tco-printers-value")).toHaveText("15");
    await expect(page.getByTestId("tco-assumption-per-printer")).toHaveValue("280");
    await expect(page.getByTestId("tco-assumption-escalation")).toHaveValue("50");
    expect(await page.getByTestId("tco-page").innerText()).not.toContain("NaN");

    airGap.assertZeroExternalRequests();
  });

  test("shares the seasonal fleet preset by URL and discloses the dated methodology in EN and FR without network access", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    for (const { path, months, date, download } of [
      { path: "/tco", months: "3 months", date: "2026-12-22", download: /-en\.pdf$/ },
      { path: "/fr/tco/", months: "3 mois", date: "2026-12-22", download: /-fr\.pdf$/ },
    ]) {
      await page.goto(`${WEB_PORTAL_ORIGIN}${path}`);
      await page.getByTestId("tco-preset-seasonal").click();
      await expect(page.getByTestId("tco-sites-value")).toHaveText("2");
      await expect(page.getByTestId("tco-printers-value")).toHaveText("40");
      await expect(page.getByTestId("tco-seasonal-printers-value")).toHaveText("20");
      await expect(page.getByTestId("tco-seasonal-months-value")).toHaveText(months);
      await expect(page.getByTestId("tco-legacy-total")).toHaveText(/55\D?706/);
      await expect(page.getByTestId("tco-zetik-total")).toHaveText(/42\D?480/);

      // The address bar carries the whole scenario: a reload restores the same figures.
      const shared = new URL(page.url());
      expect(shared.searchParams.get("seasonal")).toBe("20");
      expect(shared.searchParams.get("months")).toBe("3");
      await page.goto(shared.href);
      await expect(page.getByTestId("tco-seasonal-months-value")).toHaveText(months);
      await expect(page.getByTestId("tco-legacy-total")).toHaveText(/55\D?706/);

      const methodology = page.getByTestId("tco-methodology");
      await expect(methodology.locator("time")).toHaveAttribute("datetime", date);
      await expect(methodology.locator('[data-testid^="tco-method-"]')).toHaveCount(11);

      const [pdfDownload] = await Promise.all([
        page.waitForEvent("download"),
        page.getByTestId("tco-download-pdf-button").click(),
      ]);
      expect(pdfDownload.suggestedFilename()).toMatch(download);
    }

    // A surge outside the bounds is clamped, not rejected.
    await page.goto(`${WEB_PORTAL_ORIGIN}/tco?sites=2&printers=40&seasonal=9999&months=99`);
    await expect(page.getByTestId("tco-seasonal-printers-value")).toHaveText("500");
    await expect(page.getByTestId("tco-seasonal-months-value")).toHaveText("12 months");
    expect(await page.getByTestId("tco-page").innerText()).not.toContain("NaN");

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
    const manifestJson = JSON.parse(
      fs.readFileSync("apps/web-portal/src/downloads/release-manifest.json", "utf8"),
    ) as {
      releaseVersion: string;
      artifacts: Array<{ id: string; category: string; fileName: string; downloadPath: string }>;
    };
    const docsArtifact = manifestJson.artifacts.find((a) => a.category === "documentation");
    if (docsArtifact) {
      await expect(page.getByTestId("downloads-section-documentation")).toBeVisible();
      await expect(page.getByTestId(`artifact-link-${docsArtifact.id}`)).toHaveAttribute(
        "href",
        docsArtifact.downloadPath,
      );
      await expect(page.getByTestId(`copy-sha512-${docsArtifact.id}`)).toBeVisible();
    } else {
      await expect(page.getByTestId("downloads-section-documentation")).toHaveCount(0);
    }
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
      await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
      await expect(page.getByTestId("portal-brand-link")).toContainText("ZETIK");
      await expect(page.getByTestId("portal-footer")).toBeVisible();
      await expect(page.getByTestId("footer-col-products")).toBeVisible();
      await expect(page.getByTestId("footer-col-compliance")).toBeVisible();
      await expect(page.getByTestId("footer-col-resources")).toBeVisible();
      await expect(page.getByTestId("footer-col-security")).toBeVisible();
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
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Conforme");
    await expect(page.getByTestId("sunrise-status")).toHaveText("Non prêt pour le 2D");
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, "canvas >> nth=0");
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    await page.getByRole("button", { name: "EN", exact: true }).click();
    await expect(page).toHaveURL(`${WEB_PORTAL_ORIGIN}/checker`);
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");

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

  test("defaults to dark theme with CSP-safe anti-flash init and restores saved light preference before first paint", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    const consoleErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });

    // Verify prerendered static HTML ships dark defaults and an external classic theme-init script.
    for (const [routePath, lang] of [
      ["/", "en"],
      ["/fr/", "fr"],
    ] as const) {
      const response = await page.request.get(`${WEB_PORTAL_ORIGIN}${routePath}`);
      expect(response.status()).toBe(200);
      const html = await response.text();
      expect(html).toContain(`<html lang="${lang}" class="dark" data-theme="dark">`);
      expect(html).toContain('<script src="/theme-init.js"></script>');
      expect(html).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/i);
    }

    // First visit with empty storage starts in matte graphite dark mode.
    await page.goto(`${WEB_PORTAL_ORIGIN}/`);
    await expect
      .poll(() =>
        page.evaluate(() => ({
          theme: document.documentElement.dataset.theme,
          hasDark: document.documentElement.classList.contains("dark"),
        })),
      )
      .toEqual({ theme: "dark", hasDark: true });

    // Switch to light mode via toggle and reload: theme-init.js restores light at DOMContentLoaded.
    await page.getByRole("button", { name: "Switch to light theme" }).click();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
      .toBe("light");

    await page.goto(`${WEB_PORTAL_ORIGIN}/`, { waitUntil: "domcontentloaded" });
    const themeAtDomReady = await page.evaluate(() => ({
      theme: document.documentElement.dataset.theme,
      hasDark: document.documentElement.classList.contains("dark"),
    }));
    expect(themeAtDomReady).toEqual({ theme: "light", hasDark: false });

    // Shared header/footer chrome renders consistently on all 6 EN routes.
    for (const navId of [
      "nav-home",
      "nav-checker",
      "nav-playground",
      "nav-tco",
      "nav-pricing",
      "nav-downloads",
    ] as const) {
      await page.getByTestId(navId).click();
      await expect(page.getByTestId("portal-brand-link")).toContainText("ZETIK");
      await expect(page.getByTestId("zero-cloud-banner")).toContainText("AIR-GAP SAFE");
      await expect(page.getByTestId("portal-footer")).toBeVisible();
    }

    // Footer language selector syncs EN -> FR cleanly.
    await page.getByTestId("footer-language-select").selectOption("fr");
    await expect(page).toHaveURL(`${WEB_PORTAL_ORIGIN}/fr/downloads`);
    await expect(page.getByTestId("nav-checker")).toContainText("Vérificateur GS1");
    await expect(page.getByTestId("nav-downloads")).toContainText("Téléchargements");

    expect(consoleErrors, `Console errors: ${consoleErrors.join("; ")}`).toEqual([]);
    airGap.assertZeroExternalRequests();
  });

  test("passes scan-line motion, white-paper invariant, and WCAG 2.2 AA audits on / and /fr/ in dark and light themes", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    const primaryCtaSelector = [
      '[data-testid="header-cta-playground"]',
      '[data-testid="home-cta-downloads"]',
      '[data-testid="home-cta-migrate"]',
      '[data-testid="studio-live-handoff-button"]',
      '[data-testid="home-bottom-cta-download"]',
      '[data-testid="home-bottom-cta-contact"]',
    ].join(", ");

    // Verify EN / in dark (default) and light modes.
    await page.goto(`${WEB_PORTAL_ORIGIN}/`);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);

    // Thermal paper canvas always stays true white (#ffffff).
    expect(
      await page.evaluate(() => {
        const el = document.querySelector('[data-testid="studio-live-canvas"]');
        return el ? window.getComputedStyle(el).backgroundColor : "";
      }),
    ).toBe("rgb(255, 255, 255)");

    // Scan line plays once on mount, replays on explicit trigger, and stops under reduced motion.
    const scanMeta = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="studio-live-scan-line"]');
      if (!el) return null;
      const after = window.getComputedStyle(el, "::after");
      return {
        iterationCount: after.animationIterationCount,
        animationName: after.animationName,
      };
    });
    expect(scanMeta?.iterationCount).toBe("1");
    expect(scanMeta?.animationName).toBe("zetik-scan-sweep");

    await page.getByTestId("studio-live-replay-scan").click();
    await expect(page.getByTestId("studio-live-scan-line")).toHaveAttribute("data-scan-run", "1");

    await page.emulateMedia({ reducedMotion: "reduce" });
    const reducedScan = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="studio-live-scan-line"]');
      if (!el) return null;
      const after = window.getComputedStyle(el, "::after");
      return { animationName: after.animationName, opacity: after.opacity };
    });
    expect(reducedScan).toEqual({ animationName: "none", opacity: "0" });
    await page.emulateMedia({ reducedMotion: null });

    const auditPageA11y = async () => {
      await runA11yAudit(page);
    };

    await auditPageA11y();

    await page.setViewportSize({ width: 390, height: 844 });
    const mobileCtaIssues = await checkTapTargets(page, {
      selector: primaryCtaSelector,
      minWidth: 44,
      minHeight: 44,
    });
    expect(mobileCtaIssues, JSON.stringify(mobileCtaIssues, null, 2)).toEqual([]);
    await page.setViewportSize({ width: 1440, height: 900 });

    // Switch to light mode and confirm paper canvas stays true white and WCAG AA still passes.
    await page.getByRole("button", { name: "Switch to light theme" }).click();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
      .toBe("light");
    expect(
      await page.evaluate(() => {
        const el = document.querySelector('[data-testid="studio-live-canvas"]');
        return el ? window.getComputedStyle(el).backgroundColor : "";
      }),
    ).toBe("rgb(255, 255, 255)");
    await auditPageA11y();

    // Verify FR /fr/ in light and dark modes.
    await page.goto(`${WEB_PORTAL_ORIGIN}/fr/`);
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(page, '[data-testid="studio-live-canvas"]');
        return stats.darkPixels;
      })
      .toBeGreaterThan(0);
    await expect(page.getByTestId("nav-checker")).toContainText("Vérificateur GS1");
    await expect(page.getByTestId("nav-downloads")).toContainText("Téléchargements");
    await auditPageA11y();

    await page.getByRole("button", { name: "Switch to dark theme" }).click();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
      .toBe("dark");
    await auditPageA11y();

    expect(consoleErrors, `Console errors: ${consoleErrors.join("; ")}`).toEqual([]);
    expect(pageErrors, `Page errors: ${pageErrors.join("; ")}`).toEqual([]);
    airGap.assertZeroExternalRequests();
  });

  test("passes WCAG 2.2 AA, zero dead controls, copy-flip reduced motion, and 1280px/390px audits across all 5 secondary routes in EN & FR (dark & light)", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    const auditRoute = async (ctaSelector: string) => {
      await runA11yAudit(page);

      await page.setViewportSize({ width: 390, height: 844 });
      const mobileCtaIssues = await checkTapTargets(page, {
        selector: ctaSelector,
        minWidth: 44,
        minHeight: 44,
      });
      expect(mobileCtaIssues, JSON.stringify(mobileCtaIssues, null, 2)).toEqual([]);
      await page.setViewportSize({ width: 1280, height: 800 });
    };

    const routes: ReadonlyArray<{
      enPath: string;
      frPath: string;
      readyTestId: string;
      ctaSelector: string;
      prepare?: () => Promise<void>;
    }> = [
      {
        enPath: "/checker",
        frPath: "/fr/checker/",
        readyTestId: "portal-gs1-status",
        ctaSelector: '[data-testid="checker-run-button"], [data-testid="studio-handoff-button"]',
        prepare: async () => {
          await expect
            .poll(async () => {
              const stats = await readThermalCanvasStats(
                page,
                '[data-testid="portal-preview-canvas"]',
              );
              return stats.darkPixels;
            })
            .toBeGreaterThan(0);
          await expect(page.getByRole("tab")).toHaveCount(3);
        },
      },
      {
        enPath: "/playground",
        frPath: "/fr/playground/",
        readyTestId: "scenario-1-panel",
        ctaSelector: '[data-testid="inco-handoff-button"], [data-testid="playground-cta-downloads"]',
        prepare: async () => {
          await expect
            .poll(async () => {
              const stats = await readThermalCanvasStats(page, '[data-testid="inco-canvas-203"]');
              return stats.darkPixels;
            })
            .toBeGreaterThan(0);
        },
      },
      {
        enPath: "/tco",
        frPath: "/fr/tco/",
        readyTestId: "tco-page",
        ctaSelector:
          '[data-testid="tco-download-pdf-button"], [data-testid="tco-copy-link-button"], [data-testid="tco-link-pricing"], [data-testid^="tco-preset-"]',
        prepare: async () => {
          await expect(page.getByTestId("tco-bar-legacy")).toBeVisible();
          await expect(page.getByTestId("tco-bar-zetik")).toBeVisible();
          await expect(page.getByTestId("tco-copy-link-button")).toBeVisible();
          await expect(page.getByTestId(/^tco-preset-/)).toHaveCount(3);
          // The seasonal preset renders every control, so the audit covers all of them.
          await page.getByTestId("tco-preset-seasonal").click();
          await expect(page.getByTestId("tco-seasonal-months-slider")).toBeVisible();
          await expect(page.getByTestId("tco-methodology")).toBeVisible();
        },
      },
      {
        enPath: "/pricing",
        frPath: "/fr/pricing/",
        readyTestId: "pricing-matrix",
        ctaSelector:
          '[data-testid="pricing-cta-community"], [data-testid="pricing-cta-pro-tco"], [data-testid="pricing-cta-enterprise-tco"]',
        prepare: async () => {
          await expect(page.getByTestId("pricing-card-enterprise")).toContainText("590");
          await expect(page.getByTestId("pricing-annual-discount-note")).toContainText("15");
        },
      },
      {
        enPath: "/downloads",
        frPath: "/fr/downloads/",
        readyTestId: "cold-root-card",
        ctaSelector:
          '[data-testid="artifact-link-zetik-os-ova-x86_64"], [data-testid="copy-cold-root-fingerprint"]',
        prepare: async () => {
          const manifestJson = JSON.parse(
            fs.readFileSync("apps/web-portal/src/downloads/release-manifest.json", "utf8"),
          ) as {
            releaseVersion: string;
            artifacts: Array<{ format: string }>;
          };
          const text = await page.getByTestId("downloads-page").innerText();
          expect(text).not.toMatch(/\.xva\b/i);
          if (manifestJson.artifacts.some((a) => a.format === ".vhdx")) {
            expect(text).toMatch(/\.vhdx\b/i);
          } else {
            expect(text).not.toMatch(/\.vhdx\b/i);
          }
          expect(text).toContain(`v${manifestJson.releaseVersion}`);
        },
      },
    ];

    for (const route of routes) {
      // EN dark (default) & light
      await page.goto(`${WEB_PORTAL_ORIGIN}${route.enPath}`);
      await expect(page.getByTestId(route.readyTestId)).toBeVisible();
      if (route.prepare) {
        await route.prepare();
      }
      await auditRoute(route.ctaSelector);

      await page.getByRole("button", { name: "Switch to light theme" }).click();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
        .toBe("light");
      await auditRoute(route.ctaSelector);

      // FR light & dark
      await page.goto(`${WEB_PORTAL_ORIGIN}${route.frPath}`);
      await expect(page.getByTestId(route.readyTestId)).toBeVisible();
      if (route.prepare) {
        await route.prepare();
      }
      await auditRoute(route.ctaSelector);

      await page.getByRole("button", { name: "Switch to dark theme" }).click();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
        .toBe("dark");
      await auditRoute(route.ctaSelector);
    }

    // Verify Playground Scenarios 2, 3, and 4 also pass contrast/overflow checks in dark mode.
    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=2`);
    await expect(page.getByTestId("migrate-verdict-badge")).toBeVisible();
    await auditRoute('[data-testid="migrate-run-button"], [data-testid="migrate-handoff-button"]');

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=3`);
    await expect(page.getByTestId("scenario-3-panel")).toBeVisible();
    await auditRoute('[data-testid="station-scan-valid-button"]');

    await page.goto(`${WEB_PORTAL_ORIGIN}/playground?scenario=4`);
    await expect(page.getByTestId("four-eyes-diff-summary")).toBeVisible();
    await auditRoute('[data-testid="pqc-sign-button"]');

    // Verify Downloads copy button icon swap honors prefers-reduced-motion: reduce.
    await page.goto(`${WEB_PORTAL_ORIGIN}/downloads`);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.getByTestId("copy-cold-root-fingerprint").click();
    const swappedIcon = page.locator('[data-testid="copy-cold-root-fingerprint"] .zetik-icon-swap');
    await expect(swappedIcon).toBeVisible();
    const swapDuration = await swappedIcon.evaluate(
      (el) => window.getComputedStyle(el).animationDuration,
    );
    expect(Number.parseFloat(swapDuration)).toBeLessThanOrEqual(0.05);
    await page.emulateMedia({ reducedMotion: null });

    expect(consoleErrors, `Console errors: ${consoleErrors.join("; ")}`).toEqual([]);
    expect(pageErrors, `Page errors: ${pageErrors.join("; ")}`).toEqual([]);
    airGap.assertZeroExternalRequests();
  });
});

type ImageMimeType = "image/png" | "image/jpeg" | "image/webp";

interface ImageOptions {
  type?: ImageMimeType;
  rotation?: 0 | 90 | 180 | 270;
  /** Gray levels that replace black and white, to imitate a pale photo. */
  grayRange?: [dark: number, light: number];
}

const SHIPPING_LABEL = {
  document: {
    ir_version: "1.0",
    id: "018f3a5c-0000-7000-8000-000000000329",
    canvas: { width_um: 120_000, height_um: 90_000, media_type: "direct_thermal" },
    variables: {
      gtin: { type: "gs1_gtin14" },
      lot: { type: "string" },
      serial: { type: "string" },
      retail: { type: "string" },
      website: { type: "string" },
    },
    computed: {},
    fragments: [],
    translations: {},
    layers: [
      {
        type: "barcode_2d",
        layer_id: "website",
        x_um: 45_000,
        y_um: 4_000,
        width_um: 24_000,
        height_um: 24_000,
        symbology: "qr_raw",
        target_module_um: 500,
        quiet_zone_modules: 4,
        data_expr: "website",
      },
      {
        type: "barcode_1d",
        layer_id: "retail",
        x_um: 30_000,
        y_um: 32_000,
        width_um: 60_000,
        height_um: 18_000,
        symbology: "ean13",
        target_module_um: 330,
        quiet_zone_modules: 12,
        data_expr: "retail",
      },
      {
        type: "barcode_1d",
        layer_id: "logistics",
        x_um: 5_000,
        y_um: 58_000,
        width_um: 110_000,
        height_um: 22_000,
        symbology: "gs1_128",
        target_module_um: 330,
        quiet_zone_modules: 10,
        gs1_elements: [
          { ai: "01", expr: "gtin" },
          { ai: "10", expr: "lot" },
          { ai: "21", expr: "serial" },
        ],
      },
    ],
  },
  data: {
    gtin: "09506000134352",
    lot: "LOT42",
    serial: "SER7",
    retail: "5901234123457",
    website: "https://example.com/",
  },
};

/** Renders a label with the real `zetik-wasm` engine and encodes it as an image file. */
async function renderLabelImage(page: Page, options: ImageOptions = {}): Promise<Buffer> {
  await page.goto(`${WEB_PORTAL_ORIGIN}/checker`);
  await page.getByTestId("checker-mode-gs1").click();
  await page.getByTestId("checker-input-textarea").fill(JSON.stringify(SHIPPING_LABEL));
  await page.getByTestId("checker-run-button").click();
  await expect(page.getByTestId("detected-format-badge")).toContainText("ZETIK_IR");
  const canvas = page.getByTestId("portal-preview-canvas");
  // 120 mm at 300 DPI, wider than the 100 mm sample label that the page shows first.
  await expect.poll(() => canvas.evaluate((node: HTMLCanvasElement) => node.width)).toBe(1417);

  const base64 = await canvas.evaluate(
    (source: HTMLCanvasElement, { type = "image/png", rotation = 0, grayRange }: ImageOptions) => {
      const sideways = rotation % 180 !== 0;
      const target = document.createElement("canvas");
      target.width = sideways ? source.height : source.width;
      target.height = sideways ? source.width : source.height;
      const context = target.getContext("2d");
      if (!context) {
        throw new Error("2D canvas context is not available");
      }
      context.translate(target.width / 2, target.height / 2);
      context.rotate((rotation * Math.PI) / 180);
      context.drawImage(source, -source.width / 2, -source.height / 2);
      if (grayRange) {
        const [dark, light] = grayRange;
        const pixels = context.getImageData(0, 0, target.width, target.height);
        pixels.data.forEach((value, index) => {
          if (index % 4 !== 3) {
            pixels.data[index] = dark + ((light - dark) * value) / 255;
          }
        });
        context.putImageData(pixels, 0, 0);
      }
      return target.toDataURL(type, 0.9).split(",")[1] ?? "";
    },
    options,
  );
  return Buffer.from(base64, "base64");
}

/** Adds an EXIF block with only the orientation tag right after the JPEG start marker. */
function withExifOrientation(jpeg: Buffer, orientation: number): Buffer {
  const exif = Buffer.from(
    "ffe100224578696600004d4d002a00000008000101120003000000010000000000000000",
    "hex",
  );
  exif.writeUInt16BE(orientation, 28);
  return Buffer.concat([jpeg.subarray(0, 2), exif, jpeg.subarray(2)]);
}

/** Dispatches a drop or a paste that carries one image file. */
async function deliverImage(
  page: Page,
  event: "drop" | "paste",
  image: { name: string; mimeType: ImageMimeType; buffer: Buffer },
): Promise<void> {
  await page.getByTestId("checker-mode-gs1").evaluate(
    (_tab, { eventName, name, mimeType, base64 }) => {
      const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
      const transfer = new DataTransfer();
      transfer.items.add(new File([bytes], name, { type: mimeType }));
      if (eventName === "drop") {
        document
          .getElementById("checker-input-panel")
          ?.dispatchEvent(new DragEvent("drop", { bubbles: true, dataTransfer: transfer }));
      } else {
        document.body.dispatchEvent(
          new ClipboardEvent("paste", { bubbles: true, clipboardData: transfer }),
        );
      }
    },
    {
      eventName: event,
      name: image.name,
      mimeType: image.mimeType,
      base64: image.buffer.toString("base64"),
    },
  );
}

/** Headers that the hosted portal sends and that limit what the Image tab may do. */
const PRODUCTION_HEADERS = {
  "Content-Security-Policy":
    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'; img-src 'self' data: blob:; style-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
  "Cross-Origin-Opener-Policy": "same-origin",
  "X-Content-Type-Options": "nosniff",
  "Permissions-Policy":
    "accelerometer=(), autoplay=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()",
};

/** Not part of the Community source tree, which has no hosted deployment. */
const HOSTED_HEADERS_FILE = "deploy/cloudflare/web-portal/_headers";

/** Serves the portal with the production headers, which `vite preview` does not send. */
async function applyProductionHeaders(context: BrowserContext): Promise<void> {
  if (fs.existsSync(HOSTED_HEADERS_FILE)) {
    const rules = fs.readFileSync(HOSTED_HEADERS_FILE, "utf8").split("\n");
    for (const [name, value] of Object.entries(PRODUCTION_HEADERS)) {
      expect(rules).toContain(`  ${name}: ${value}`);
    }
  }
  await context.route(`${WEB_PORTAL_ORIGIN}/**`, async (route) => {
    const response = await route.fetch();
    const headers = Object.fromEntries(
      Object.entries(PRODUCTION_HEADERS).map(([name, value]) => [name.toLowerCase(), value]),
    );
    await route.fulfill({ response, headers: { ...response.headers(), ...headers } });
  });
}

test.describe("/checker Image tab with the real decoder", () => {
  test("fetches the decoder only when an image is read", async ({ context, page }) => {
    const decoderRequests: string[] = [];
    context.on("request", (request) => {
      if (/decode/i.test(new URL(request.url()).pathname)) {
        decoderRequests.push(new URL(request.url()).pathname);
      }
    });

    const image = await renderLabelImage(page);
    await page.getByTestId("checker-file-input").setInputFiles({
      name: "legacy-pallet.zpl",
      mimeType: "text/plain",
      buffer: Buffer.from(SAMPLE_ZPL_PAYLOAD, "utf8"),
    });
    await expect(page.getByTestId("detected-format-badge")).toContainText("ZPL");
    for (const path of ["/", "/fr/", "/playground", "/tco", "/pricing", "/downloads", "/checker"]) {
      await page.goto(`${WEB_PORTAL_ORIGIN}${path}`, { waitUntil: "networkidle" });
    }
    expect(decoderRequests).toEqual([]);

    await page.getByRole("tab", { name: "Image" }).click();
    await page
      .getByTestId("checker-image-input")
      .setInputFiles({ name: "label.png", mimeType: "image/png", buffer: image });
    await expect(page.getByTestId("checker-symbol-picker")).toBeVisible();
    expect(decoderRequests).toEqual([
      expect.stringMatching(/^\/assets\/decode-worker-[\w-]+\.js$/),
      expect.stringMatching(/^\/assets\/zetik_decode_wasm_bg-[\w-]+\.wasm$/),
    ]);
  });

  test("audits uploaded, dropped, and pasted images under the production headers without any upload", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await applyProductionHeaders(context);
    const problems: string[] = [];
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => {
      if (message.type() === "error") {
        problems.push(message.text());
      }
    });
    const png = await renderLabelImage(page);
    const jpeg = await renderLabelImage(page, { type: "image/jpeg" });
    const webp = await renderLabelImage(page, { type: "image/webp" });
    expect(jpeg.subarray(0, 3).toString("hex")).toBe("ffd8ff");
    expect(webp.subarray(8, 12).toString("ascii")).toBe("WEBP");

    const uploads: string[] = [];
    context.on("request", (request) => {
      if (request.method() !== "GET" || request.postDataBuffer() !== null) {
        uploads.push(`${request.method()} ${request.url()}`);
      }
    });

    // Upload: the GS1 symbol comes last in reading order, but it is audited first.
    await page.getByRole("tab", { name: "Image" }).click();
    await page
      .getByTestId("checker-image-input")
      .setInputFiles({ name: "upload.png", mimeType: "image/png", buffer: png });
    const picker = page.getByRole("group", { name: "Barcode to audit" });
    await expect(picker.getByRole("radio")).toHaveCount(3);
    const logistics = picker.getByRole("radio", { name: /GS1-128/ });
    await expect(logistics).toBeChecked();
    await expect(picker).toContainText("010950600013435210LOT42<GS>21SER7");
    await expect(picker).toContainText("https://example.com/");
    await expect(page.getByTestId("detected-format-badge")).toContainText("IMAGE");
    await expect(page.getByRole("cell", { name: "LOT42", exact: true })).toBeVisible();
    await expect(page.getByRole("cell", { name: "SER7", exact: true })).toBeVisible();
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");
    await expect(page.getByTestId("sunrise-status")).toHaveText("Not ready for 2D");

    // The keyboard moves to the EAN-13 above it, and the audit follows.
    await logistics.focus();
    await page.keyboard.press("ArrowUp");
    await expect(picker.getByRole("radio", { name: /EAN-13/ })).toBeChecked();
    await expect(page.getByRole("cell", { name: "05901234123457", exact: true })).toBeVisible();
    await expect(page.getByTestId("portal-gs1-status")).toHaveText("Compliant");
    await expect(page.getByTestId("sunrise-status")).toHaveText("Not ready for 2D");
    await expect(
      page.getByText("All Application Identifiers & Modulo-10 check digits verified"),
    ).toBeVisible();

    const [pdf] = await Promise.all([
      page.waitForEvent("download"),
      page.getByTestId("download-pdf-button").click(),
    ]);
    const pdfBytes = fs.readFileSync(await pdf.path());
    expect(pdfBytes.subarray(0, 5).toString("ascii")).toBe("%PDF-");

    // A symbol without GS1 data still renders and reaches Studio with its own content.
    await picker.getByRole("radio", { name: /EAN-13/ }).focus();
    await page.keyboard.press("ArrowUp");
    await expect(picker.getByRole("radio", { name: /QR Code/ })).toBeChecked();
    await expect(page.getByText(/does not contain GS1 data/)).toBeVisible();
    await expect
      .poll(async () => {
        const selector = '[data-testid="portal-preview-canvas"]';
        return (await readThermalCanvasStats(page, selector)).darkPixels;
      })
      .toBeGreaterThan(0);
    const [studioPage] = await Promise.all([
      context.waitForEvent("page"),
      page.getByTestId("studio-handoff-button").click(),
    ]);
    await expect(studioPage.getByTestId("studio-persistence-notice")).toContainText("#ir= handoff");
    await studioPage.close();

    const status = page.getByTestId("checker-image-status");
    await page.getByRole("tab", { name: /GS1/ }).click();
    await deliverImage(page, "drop", {
      name: "dropped.jpg",
      mimeType: "image/jpeg",
      buffer: jpeg,
    });
    await expect(status).toHaveText("3 barcode(s) read in dropped.jpg");
    await expect(page.getByRole("tab", { name: "Image" })).toHaveAttribute("aria-selected", "true");

    await deliverImage(page, "paste", {
      name: "pasted.webp",
      mimeType: "image/webp",
      buffer: webp,
    });
    await expect(status).toHaveText("3 barcode(s) read in pasted.webp");

    expect(uploads).toEqual([]);
    expect(problems).toEqual([]);
    airGap.assertZeroExternalRequests();
  });

  test("reads turned, pale, and EXIF-oriented images", async ({ page }) => {
    const variants: ImageOptions[] = [
      { rotation: 90 },
      { rotation: 180 },
      { rotation: 270 },
      { grayRange: [110, 170] },
    ];
    const images: Buffer[] = [];
    for (const variant of variants) {
      images.push(await renderLabelImage(page, variant));
    }
    const upsideDown = await renderLabelImage(page, { type: "image/jpeg", rotation: 180 });

    await page.getByRole("tab", { name: "Image" }).click();
    const picker = page.getByTestId("checker-symbol-picker");
    const status = page.getByTestId("checker-image-status");
    const read = async (name: string, mimeType: ImageMimeType, buffer: Buffer): Promise<void> => {
      await page.getByTestId("checker-image-input").setInputFiles({ name, mimeType, buffer });
      await expect(status).toContainText(`read in ${name}`);
      await expect(picker).toContainText("010950600013435210LOT42<GS>21SER7");
    };
    for (const [index, buffer] of images.entries()) {
      await read(`variant-${index}.png`, "image/png", buffer);
    }

    // Reading order shows the orientation: the QR Code is the top symbol of the label.
    await read("stored.jpg", "image/jpeg", upsideDown);
    await expect(picker.locator("label").first()).toContainText("GS1-128");
    await read("oriented.jpg", "image/jpeg", withExifOrientation(upsideDown, 3));
    await expect(picker.locator("label").first()).toContainText("QR Code");
  });

  test("says that the decoder did not load, then reads the image once it does", async ({
    context,
    page,
  }) => {
    const image = await renderLabelImage(page);
    await page.getByRole("tab", { name: "Image" }).click();
    const input = page.getByTestId("checker-image-input");
    const status = page.getByTestId("checker-image-status");

    // The worker script and the WebAssembly module fail in two different places.
    for (const [index, blocked] of [
      /\/assets\/decode-worker-[\w-]+\.js$/,
      /\/assets\/zetik_decode_wasm_bg-[\w-]+\.wasm$/,
    ].entries()) {
      await context.route(blocked, (route) => route.abort());
      await input.setInputFiles({
        name: `offline-${index}.png`,
        mimeType: "image/png",
        buffer: image,
      });
      await expect(status).toContainText("The barcode reader could not be loaded.");
      await expect(status).not.toContainText("sharp, straight photo");
      await context.unroute(blocked);

      const name = `online-${index}.png`;
      await input.setInputFiles({ name, mimeType: "image/png", buffer: image });
      await expect(status).toContainText(`read in ${name}`);
    }
  });

  test("explains refused and empty images and passes the WCAG 2.2 AA audit in EN and FR", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const label = await renderLabelImage(page);
    const blank = Buffer.from(
      await page.evaluate(() => {
        const canvas = document.createElement("canvas");
        canvas.width = 400;
        canvas.height = 300;
        return canvas.toDataURL("image/png").split(",")[1] ?? "";
      }),
      "base64",
    );
    const audit = async (): Promise<void> => {
      // Enough Tab stops to reach the file input and the symbol radios, which the default
      // sample and the default tap target selector leave out.
      await runA11yAudit(page, {
        focusRings: { sampleLimit: 40 },
        tapTargets: {
          selector:
            'button, label:has([data-testid="checker-image-input"]), [data-testid="checker-symbol-picker"] label',
        },
      });
    };
    const locales = [
      {
        path: "/checker",
        otherTheme: "Switch to light theme",
        nothingFound: "No barcode could be read in this image.",
        tooLarge: "This file is larger than 10 MiB.",
        wrongType: "This file is not a PNG, JPEG, or WebP image.",
      },
      {
        path: "/fr/checker/",
        otherTheme: "Switch to dark theme",
        nothingFound: "Aucun code-barres n'a pu être lu dans cette image.",
        tooLarge: "Ce fichier dépasse 10 Mio.",
        wrongType: "Ce fichier n'est pas une image PNG, JPEG ou WebP.",
      },
    ];

    for (const locale of locales) {
      await page.goto(`${WEB_PORTAL_ORIGIN}${locale.path}`);
      const imageTab = page.getByRole("tab", { name: "Image" });
      await imageTab.focus();
      await page.keyboard.press("Enter");
      await expect(imageTab).toHaveAttribute("aria-selected", "true");
      const input = page.getByTestId("checker-image-input");
      // The input itself is visually hidden, so its label must show the focus.
      await page.keyboard.press("Tab");
      await expect(input).toBeFocused();
      await expect(page.locator("label", { has: input })).toHaveCSS("outline-style", "solid");
      const status = page.getByRole("status").and(page.getByTestId("checker-image-status"));

      await input.setInputFiles({ name: "label.png", mimeType: "image/png", buffer: label });
      await expect(page.getByTestId("checker-symbol-picker")).toBeVisible();
      await expect(page.getByTestId("portal-gs1-status")).toBeVisible();
      await audit();
      await page.getByRole("button", { name: locale.otherTheme }).click();
      await audit();

      await input.setInputFiles({
        name: "huge.png",
        mimeType: "image/png",
        buffer: Buffer.alloc(10 * 1024 * 1024 + 1),
      });
      await expect(status).toContainText(locale.tooLarge);
      await input.setInputFiles({
        name: "note.png",
        mimeType: "image/png",
        buffer: Buffer.from("plain text"),
      });
      await expect(status).toContainText(locale.wrongType);
      await input.setInputFiles({ name: "blank.png", mimeType: "image/png", buffer: blank });
      await expect(status).toContainText(locale.nothingFound);
      await audit();
    }
  });
});
