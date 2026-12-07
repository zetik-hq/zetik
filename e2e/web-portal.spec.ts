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

test.describe("Web Portal GS1 Readiness Checker E2E (real zetik-wasm Worker, 100% air-gap)", () => {
  test("audits a raw GS1 string and a dropped .zpl file, then downloads a real pdf-lib PDF audit report", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(WEB_PORTAL_ORIGIN);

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

  test("hands off an audited label to Zetik Studio via #ir= URL fragment with zero server calls", async ({
    context,
    page,
  }) => {
    const airGap = await installAirGapGuard(context);

    await page.goto(WEB_PORTAL_ORIGIN);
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
});
