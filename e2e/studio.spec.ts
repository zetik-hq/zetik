import fs from "node:fs";
import { expect, test } from "@playwright/test";
import { encodeIrHandoffFragment } from "../packages/wasm-client/src/ir-handoff.ts";
import {
  STUDIO_ORIGIN,
  installAirGapGuard,
  readThermalCanvasStats,
} from "./airgap-guard.js";
import { runA11yAudit, toggleThemeAndSettle } from "./a11y-helper.js";

test.describe("Zetik Studio E2E (real zetik-wasm Web Worker, 100% air-gap)", () => {
  test("opens a pre-certified template from the 25-template gallery, renders thermal RGBA pixels across 203/300/600 DPI, and shows Grade A + hatched Quiet Zones", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(STUDIO_ORIGIN);

    // Wait for real zetik-wasm Web Worker initial render.
    const canvas = page.getByTestId("studio-preview-canvas");
    await expect(canvas).toBeVisible();
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );

    const initialStats = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );
    expect(initialStats.width).toBeGreaterThan(0);
    expect(initialStats.height).toBeGreaterThan(0);
    expect(initialStats.darkPixels).toBeGreaterThan(0);
    expect(initialStats.lightPixels).toBeGreaterThan(0);

    // Open the 25-template gallery and verify full catalog count.
    await page.getByTestId("left-panel-tab-templates").click();
    await expect(page.locator('[data-testid^="template-card-"]')).toHaveCount(25);

    // Filter to Agri-Food and open the pre-certified 60x80 mm weight-price INCO template.
    await page.getByTestId("template-family-agrifood").click();
    await page.getByTestId("template-open-agrifood-fresh-weight-price-60x80").click();

    // Verify 300 DPI certified Grade A badge and hatched Quiet Zones overlay.
    const frameMeta = page.getByTestId("studio-frame-meta");
    await expect(frameMeta).toContainText("@ 300 DPI");
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );
    await expect(page.getByTestId("studio-grade-badge")).toContainText("Grade A");

    const quietZones = page.getByTestId("quiet-zone-overlay");
    await expect(quietZones.first()).toBeVisible();
    expect(await quietZones.count()).toBeGreaterThan(0);

    const stats300 = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );
    expect(stats300.width).toBeGreaterThan(600);
    expect(stats300.height).toBeGreaterThan(800);
    expect(stats300.darkPixels).toBeGreaterThan(500);
    expect(stats300.lightPixels).toBeGreaterThan(500);

    // Switch to 203 DPI and verify real bitmap re-quantization.
    await page.getByRole("button", { name: "203 DPI" }).click();
    await expect(frameMeta).toContainText("@ 203 DPI");
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.width;
      })
      .toBeLessThan(stats300.width);
    const stats203 = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );
    expect(stats203.darkPixels).toBeGreaterThan(0);
    expect(stats203.lightPixels).toBeGreaterThan(0);

    // Switch to 600 DPI and verify higher thermal dot density.
    await page.getByRole("button", { name: "600 DPI" }).click();
    await expect(frameMeta).toContainText("@ 600 DPI");
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.width;
      })
      .toBeGreaterThan(stats300.width);
    const stats600 = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );
    expect(stats600.darkPixels).toBeGreaterThan(0);
    expect(stats600.lightPixels).toBeGreaterThan(0);

    // Return to certified 300 DPI and verify Grade A is intact.
    await page.getByRole("button", { name: "300 DPI" }).click();
    await expect(frameMeta).toContainText("@ 300 DPI");
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );

    airGap.assertZeroExternalRequests();
  });

  test("triggers and clears a 1.2 mm EU INCO legal-floor alert and steps through a multi-SKU CSV dataset", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(STUDIO_ORIGIN);
    await expect(page.getByTestId("studio-preview-canvas")).toBeVisible();

    // Load the Agri-Food template with an EU INCO 1169/2011 allergen rich_text layer.
    await page.getByTestId("left-panel-tab-templates").click();
    await page.getByTestId("template-family-agrifood").click();
    await page.getByTestId("template-open-agrifood-fresh-weight-price-60x80").click();
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );

    // Select the INCO ingredients layer and violate the 1.2 mm legal font floor.
    await page.getByTestId("layer-overlay-inco_ingredients").click();
    const fontSizeInput = page.getByTestId("inspector-input-font-size-mm");
    await expect(fontSizeInput).toBeVisible();

    await fontSizeInput.fill("0.8");
    await fontSizeInput.press("Enter");

    const incoAlert = page.getByTestId("inco-legal-floor-alert");
    await expect(incoAlert).toBeVisible();
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "error",
    );

    // Restore compliant 1.5 mm font size and confirm alert clears + Grade A returns.
    await fontSizeInput.fill("1.5");
    await fontSizeInput.press("Enter");

    await expect(incoAlert).toBeHidden();
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );

    // Expand the Data / SKUs collapsible section inside Inspector and import a 3-SKU CSV.
    await page.getByTestId("inspector-toggle-data").click();
    const multiSkuCsv = [
      "sku,product_title,ingredients,gtin,net_weight_grams_gs1,net_weight_display,price_display,lot,dlc_gs1,health_mark",
      'SKU-A,BRIE DE MEAUX AOP,"Lait cru de vache, sel, presure.",03456789012340,000250,250 g,4.90 EUR,LOT2026A,270630,FR 77.284.001 CE',
      'SKU-B,COMTE AFFINE 18M,"Lait cru, ferments lactiques, sel marin.",03456789012357,000300,300 g,6.40 EUR,LOT2026B,270715,FR 39.198.002 CE',
      'SKU-C,ROQUEFORT BIO,"Lait cru de brebis, sel, penicillium.",03456789012364,000180,180 g,5.20 EUR,LOT2026C,270801,FR 12.203.003 CE',
    ].join("\n");

    const catalogTextarea = page.getByTestId("studio-right-panel").locator("textarea");
    await catalogTextarea.fill(multiSkuCsv);
    await page
      .getByTestId("studio-right-panel")
      .getByRole("button", { name: /Import/i })
      .click();

    const positionBadge = page.getByTestId("sku-position-readout");
    await expect(positionBadge).toHaveText("1 / 3");
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );
    const sku1Stats = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );

    // Step to SKU 2 and verify live thermal canvas re-renders with updated pixels.
    await page.getByRole("button", { name: /Next SKU/i }).click();
    await expect(positionBadge).toHaveText("2 / 3");
    await expect
      .poll(async () => {
        const stats = await readThermalCanvasStats(
          page,
          '[data-testid="studio-preview-canvas"]',
        );
        return stats.sampleSignature;
      })
      .not.toBe(sku1Stats.sampleSignature);

    // Step to SKU 3.
    await page.getByRole("button", { name: /Next SKU/i }).click();
    await expect(positionBadge).toHaveText("3 / 3");

    airGap.assertZeroExternalRequests();
  });

  test("compiles and downloads real ZPL II and PDF/A-2b outputs via zetik-wasm", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(STUDIO_ORIGIN);
    await expect(page.getByTestId("studio-preview-canvas")).toBeVisible();
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute(
      "data-severity",
      "ok",
    );

    // Open Export dialog.
    await page.getByTestId("studio-export-button").click();
    await expect(page.getByTestId("studio-export-dialog")).toBeVisible();

    // 1. Download ZPL II (.zpl)
    await page.getByTestId("export-target-select").selectOption("zpl2");
    const [zplDownload] = await Promise.all([
      page.waitForEvent("download"),
      page.getByTestId("export-submit-button").click(),
    ]);
    expect(zplDownload.suggestedFilename()).toMatch(/\.zpl$/i);
    const zplPath = await zplDownload.path();
    expect(zplPath).toBeTruthy();
    const zplText = fs.readFileSync(zplPath as string, "utf8");
    expect(zplText).toContain("^XA");
    expect(zplText).toContain("^XZ");
    expect(zplText.length).toBeGreaterThan(40);

    // 2. Download PDF/A-2b (.pdf)
    await page.getByTestId("export-target-select").selectOption("pdf_a2b");
    const [pdfDownload] = await Promise.all([
      page.waitForEvent("download"),
      page.getByTestId("export-submit-button").click(),
    ]);
    expect(pdfDownload.suggestedFilename()).toMatch(/\.pdf$/i);
    const pdfPath = await pdfDownload.path();
    expect(pdfPath).toBeTruthy();
    const pdfBytes = fs.readFileSync(pdfPath as string);
    expect(pdfBytes.byteLength).toBeGreaterThan(500);
    expect(pdfBytes.subarray(0, 5).toString("ascii")).toBe("%PDF-");

    airGap.assertZeroExternalRequests();
  });

  test("previews a live SGTIN-96 EPC from the RFID panel and blocks export on a leading-zero serial", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(STUDIO_ORIGIN);
    await expect(page.getByTestId("studio-preview-canvas")).toBeVisible();

    // Insert the RFID zone from the centered secondary toolbar; it enables an SGTIN-96 block bound to the document GTIN.
    await page.getByTestId("domain-component-rfid_zone").click();

    // The real zetik-wasm worker encodes the EPC live.
    await expect(page.getByTestId("rfid-epc-hex")).toHaveText(/^30[0-9A-F]{22}$/);
    await expect(page.getByTestId("rfid-epc-pure-uri")).toHaveText(
      /^urn:epc:id:sgtin:\d{7}\.\d{6}\.1001$/,
    );
    await expect(page.getByTestId("studio-export-button")).toBeEnabled();

    // A serial with a leading zero is rejected inline and blocks export.
    const serialInput = page.getByTestId("rfid-serial-expr-input");
    await serialInput.fill('"06789"');
    await serialInput.press("Enter");

    const epcError = page.getByTestId("rfid-epc-error");
    await expect(epcError).toBeVisible();
    await expect(epcError).toHaveAttribute("data-code", "serial_leading_zero");
    await expect(page.getByTestId("rfid-epc-hex")).toBeHidden();
    await expect(page.getByTestId("studio-export-button")).toBeDisabled();

    // Restoring a valid serial clears the error and re-enables export.
    await serialInput.fill('"6789"');
    await serialInput.press("Enter");
    await expect(epcError).toBeHidden();
    await expect(page.getByTestId("rfid-epc-pure-uri")).toHaveText(
      /^urn:epc:id:sgtin:\d{7}\.\d{6}\.6789$/,
    );
    await expect(page.getByTestId("studio-export-button")).toBeEnabled();

    airGap.assertZeroExternalRequests();
  });

  test("Screen 2 outlines a one-grid-step shift at 203 dpi in the Four-Eyes comparator and gates the clean pass on the Wasm batch pre-check", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await page.goto(STUDIO_ORIGIN);
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "ok");
    await page.getByTestId("left-panel-tab-templates").click();
    await page.getByTestId("template-family-agrifood").click();
    await page.getByTestId("template-open-agrifood-fresh-weight-price-60x80").click();
    await expect(page.getByTestId("studio-frame-meta")).toContainText("@ 300 DPI");
    await page.getByRole("button", { name: "203 DPI" }).click();
    await expect(page.getByTestId("studio-frame-meta")).toContainText("@ 203 DPI");

    // Capture the approved baseline on Screen 2.
    await page.getByRole("button", { name: "Four-Eyes Validation" }).click();
    await expect(page.getByRole("heading", { level: 2 })).toHaveText(
      "Quality Governance & Four-Eyes Diff",
    );
    await page.getByRole("button", { name: "Capture current label as baseline" }).click();
    await expect(page.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready");
    await expect(page.getByTestId("comparator-identical")).toBeVisible();

    // Back on Screen 1, nudge the DLC line by one grid step.
    await page.getByRole("button", { name: "Back to Design" }).click();
    const dlcLayer = page.getByTestId("layer-overlay-val_dlc");
    await dlcLayer.click();
    await expect(dlcLayer).toHaveAttribute("data-selected", "true");
    await page.keyboard.press("ArrowRight");
    await expect(dlcLayer).not.toHaveAttribute("data-x-um", "4000");

    // Screen 2 now outlines the shift in red and lists it in the delta panel.
    await page.getByRole("button", { name: "Four-Eyes Validation" }).click();
    await expect(page.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready");
    const rows = page.getByTestId("delta-row");
    await expect(rows.first()).toHaveAttribute("data-category", "geometry");
    await expect(
      page.locator('[data-testid="diff-highlight"][data-source="structural"]').first(),
    ).toBeVisible();
    await expect(page.getByTestId("comparator-pixel-count")).not.toHaveText(/^0 /);
    // 480 x 640 dots is the 60 x 80 mm label at 203 dpi.
    const stats = await readThermalCanvasStats(
      page,
      '[data-testid="comparator-pane-after"] [data-testid="comparator-canvas"]',
    );
    expect(stats.width).toBe(480);
    expect(stats.darkPixels).toBeGreaterThan(0);

    for (const mode of ["Overlay", "Curtain", "Side by side"]) {
      await page.getByRole("button", { name: mode, exact: true }).click();
      await expect(page.getByRole("button", { name: mode, exact: true })).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    }

    // The batch pre-check runs in the real Wasm worker and unlocks the clean pass.
    const approve = page.getByRole("button", { name: "Approve clean pass" });
    await expect(approve).toBeDisabled();
    await page.getByRole("button", { name: "Run batch pre-check" }).click();
    await expect(page.getByTestId("precheck-summary")).toHaveAttribute("data-state", "clean");
    await expect(approve).toBeEnabled();
    await approve.click();
    await expect(page.getByTestId("governance-clean-pass-recorded")).toBeVisible();

    airGap.assertZeroExternalRequests();
  });

  test("renders industrial chrome, micrometer status bar, zero canvas motion, and passes WCAG 2.2 AA in dark and light modes", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(STUDIO_ORIGIN);

    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "ok");
    await expect(page.getByTestId("studio-app-badge")).toHaveText("STUDIO");
    await expect(page.getByTestId("studio-engine-status")).toHaveAttribute("data-state", "ready");

    // Moving the pointer across the white thermal paper updates live micrometer coordinates.
    const surface = page.getByTestId("studio-label-surface");
    const box = await surface.boundingBox();
    expect(box).not.toBeNull();
    if (box) {
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await expect(page.getByTestId("studio-cursor-coords")).toContainText("µm");
      await expect(page.getByTestId("studio-cursor-coords")).not.toContainText("—");
    }

    // Confirm zero motion/transition and true white paper / black ink on the editing surface.
    const surfaceStyles = await surface.evaluate((el) => {
      const style = getComputedStyle(el);
      const overlay = el.querySelector('[data-testid^="layer-overlay-"]');
      const overlayStyle = overlay ? getComputedStyle(overlay) : null;
      return {
        bg: style.backgroundColor,
        color: style.color,
        surfaceTransition: style.transitionDuration,
        overlayTransition: overlayStyle?.transitionDuration ?? "0s",
        overlayAnimation: overlayStyle?.animationName ?? "none",
      };
    });
    expect(surfaceStyles.bg).toBe("rgb(255, 255, 255)");
    expect(surfaceStyles.color).toBe("rgb(0, 0, 0)");
    expect(surfaceStyles.surfaceTransition).toBe("0s");
    expect(surfaceStyles.overlayTransition).toBe("0s");
    expect(surfaceStyles.overlayAnimation).toBe("none");

    // Run WCAG 2.2 AA audit in default dark mode (desktop IDE viewport).
    const desktopOnly = [{ name: "desktop", width: 1280, height: 800 }];
    await runA11yAudit(page, { viewports: desktopOnly });

    // Switch to light mode and confirm paper remains white + WCAG 2.2 AA passes.
    await toggleThemeAndSettle(page, "Switch to light theme", "light");
    const lightPaperBg = await surface.evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(lightPaperBg).toBe("rgb(255, 255, 255)");
    await runA11yAudit(page, { viewports: desktopOnly });

    airGap.assertZeroExternalRequests();
  });

  test("exposes non-truncated IDE tabs, live-updates thermal pixels from pinned Live Variables, audits GS1 inline, and compiles real ZPL II locally", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(STUDIO_ORIGIN);

    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "ok");

    // Verify all 4 left panel tabs and 3 right panel tabs render without label truncation at 1280 px.
    const leftTabs = page.getByTestId("studio-left-panel").getByRole("tab");
    await expect(leftTabs).toHaveText(["Layers", "Fragments", "Variables", "Templates (25)"]);
    const rightTabs = page.getByTestId("studio-right-panel").getByRole("tab");
    await expect(rightTabs).toHaveText(["Inspector", "GS1 Audit", "ZPL Code"]);

    for (const locator of [leftTabs, rightTabs]) {
      const overflows = await locator.evaluateAll((els) =>
        els
          .filter((el) => el.scrollWidth > el.clientWidth + 1)
          .map((el) => el.textContent?.trim() ?? ""),
      );
      expect(overflows).toEqual([]);
    }

    // Editing a pinned Live Variable immediately updates rendered thermal canvas pixels.
    const beforeStats = await readThermalCanvasStats(
      page,
      '[data-testid="studio-preview-canvas"]',
    );
    const lotInput = page.getByTestId("live-variable-input-lot");
    await lotInput.fill("LOT2027Z");
    await expect
      .poll(async () => {
        const nextStats = await readThermalCanvasStats(
          page,
          '[data-testid="studio-preview-canvas"]',
        );
        return nextStats.sampleSignature;
      })
      .not.toBe(beforeStats.sampleSignature);

    // Collapsible DLC Formula Wizard and SKU Data Stepping work via keyboard inside Inspector.
    const formulaToggle = page.getByTestId("inspector-toggle-formula");
    await formulaToggle.focus();
    await page.keyboard.press("Enter");
    await expect(formulaToggle).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByTestId("dlc-wizard-expression")).toBeVisible();
    await page.keyboard.press(" ");
    await expect(formulaToggle).toHaveAttribute("aria-expanded", "false");

    // Clicking the grade badge switches directly to the inline GS1 Audit tab (no floating drawer).
    await page.getByTestId("studio-grade-badge").click();
    await expect(page.getByTestId("studio-diagnostics-drawer")).toHaveCount(0);
    await expect(page.getByTestId("studio-gs1-audit-panel")).toBeVisible();
    await expect(page.getByTestId("gs1-audit-status-badge")).toContainText("PASS");

    const desktopOnly = [{ name: "desktop", width: 1280, height: 800 }];
    await runA11yAudit(page, { viewports: desktopOnly });

    // Open ZPL Code tab and verify real local zetik-wasm ZPL II compilation + byte count + timing.
    await page.getByTestId("right-panel-tab-zpl").click();
    const zplOutput = page.getByTestId("zpl-code-output");
    await expect(zplOutput).toContainText("^XA");
    await expect(zplOutput).toContainText("^XZ");
    await expect(page.getByTestId("zpl-code-meta")).toContainText("bytes");
    await expect(page.getByTestId("zpl-code-meta")).toContainText("ms");

    // Verify reduced-motion + WCAG 2.2 AA in light mode on the ZPL Code view as well.
    await toggleThemeAndSettle(page, "Switch to light theme", "light");
    await runA11yAudit(page, { viewports: desktopOnly });

    // Verify Copy button confirmation flip under prefers-reduced-motion: reduce.
    await context.grantPermissions(["clipboard-read", "clipboard-write"], {
      origin: STUDIO_ORIGIN,
    });
    await page.emulateMedia({ reducedMotion: "reduce" });
    const copyBtn = page.getByTestId("zpl-copy-button");
    await copyBtn.click();
    await expect(copyBtn).toContainText("Copied");
    await expect(copyBtn.locator(".zetik-icon-swap")).toHaveCount(1);
    await page.emulateMedia({ reducedMotion: null });

    airGap.assertZeroExternalRequests();
  });

  test("resolves ?template=<id> deep links client-side, prioritizes #ir=, and shows a WCAG-compliant EN/FR fallback notice for unknown/malformed IDs", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);
    await page.setViewportSize({ width: 1280, height: 800 });

    // 1. Valid ?template=<id> loads the bundled 60x80 mm Agri-Food template directly at 300 DPI.
    await page.goto(`${STUDIO_ORIGIN}/?template=agrifood-fresh-weight-price-60x80`);
    await expect(page.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "60");
    await expect(page.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "80");
    await expect(page.getByTestId("studio-frame-meta")).toContainText("@ 300 DPI");
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "ok");
    await expect(page.getByTestId("studio-template-warning")).toHaveCount(0);
    expect(page.url()).toContain("?template=agrifood-fresh-weight-price-60x80");
    const stats = await readThermalCanvasStats(page, '[data-testid="studio-preview-canvas"]');
    expect(stats.darkPixels).toBeGreaterThan(500);
    expect(stats.lightPixels).toBeGreaterThan(500);

    // 2. #ir= takes strict precedence when both #ir= and ?template= are present.
    const retailDoc = JSON.parse(
      fs.readFileSync("templates-catalog/logistics/retail-ean13-shelf.zetik.json", "utf8"),
    ) as Record<string, unknown>;
    const envelope = {
      document: retailDoc,
      sampleData: {
        item_name: "ESPRESSO BEANS 500G",
        price_eur: "12.90",
        ean13_code: "3760123450607",
        gtin14_code: "03760123450607",
      },
      name: "IR Precedence Retail Label",
    };
    const encoded = await encodeIrHandoffFragment(JSON.stringify(envelope));

    await page.goto(
      `${STUDIO_ORIGIN}/?template=agrifood-fresh-weight-price-60x80${encoded.fragment}`,
    );
    await expect(page.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "80");
    await expect(page.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "50");
    await expect(page.getByTestId("studio-document-name")).toHaveText(
      "IR Precedence Retail Label",
    );
    await expect(page.getByTestId("studio-template-warning")).toHaveCount(0);
    await expect.poll(() => new URL(page.url()).hash).toBe("");
    await expect.poll(() => new URL(page.url()).search).toBe("");

    // 3. Unknown/stale ?template= loads the default 100x60 mm template with an accessible EN/FR notice.
    await page.goto(`${STUDIO_ORIGIN}/?template=stale-unknown-id`);
    await expect(page.getByTestId("studio-grade-badge")).toHaveAttribute("data-severity", "ok");
    await expect(page.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");
    await expect(page.getByTestId("studio-ruler-y")).toHaveAttribute("data-length-mm", "60");
    const warning = page.getByTestId("studio-template-warning");
    await expect(warning).toBeVisible();
    await expect(warning).toHaveAttribute("role", "status");
    await expect(warning).toHaveAttribute("aria-live", "polite");
    await expect(warning).toContainText("Unknown template requested in URL.");
    await expect(warning).not.toContainText("stale-unknown-id");

    const desktopOnly = [{ name: "desktop", width: 1280, height: 800 }];
    await runA11yAudit(page, { viewports: desktopOnly });

    await toggleThemeAndSettle(page, "Switch to light theme", "light");
    await runA11yAudit(page, { viewports: desktopOnly });

    // Switch locale to French and verify proper accented copy + keyboard dismissal.
    await page.getByRole("button", { name: "FR" }).click();
    await expect(warning).toContainText(
      "Modèle inconnu demandé dans l'URL. Le modèle d'étiquette par défaut a été chargé.",
    );
    const dismissBtn = page.getByTestId("studio-template-warning-dismiss");
    await dismissBtn.focus();
    await page.keyboard.press("Enter");
    await expect(warning).toHaveCount(0);

    // 4. Malformed markup payload never injects HTML or triggers any external request.
    await page.goto(
      `${STUDIO_ORIGIN}/?template=${encodeURIComponent("<img src=https://evil.example/x.png>")}`,
    );
    const malformedWarning = page.getByTestId("studio-template-warning");
    await expect(malformedWarning).toBeVisible();
    await expect(malformedWarning).toHaveAttribute("data-reason", "malformed");
    await expect(malformedWarning.locator("img")).toHaveCount(0);
    await expect(page.getByTestId("studio-ruler-x")).toHaveAttribute("data-length-mm", "100");

    airGap.assertZeroExternalRequests();
  });
});
