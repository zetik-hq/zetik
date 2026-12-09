import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { installAirGapGuard } from "./airgap-guard.js";

const REPO_ROOT = process.cwd();
const TARGET_DEBUG_DIR = path.join(REPO_ROOT, "target", "debug");
const EDGE_BIN = path.join(TARGET_DEBUG_DIR, "zetik-edge");
const PRINTER_SIM_BIN = path.join(TARGET_DEBUG_DIR, "zetik-printer-sim");

// Valid 1x1 PNG reference photo (68 bytes) stored locally in SQLite for air-gap kiosk rendering.
const SAMPLE_PRODUCT_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

async function allocateFreeTcpPort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const address = srv.address();
      if (!address || typeof address === "string") {
        srv.close();
        reject(new Error("Failed to allocate loopback TCP port"));
        return;
      }
      const { port } = address;
      srv.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

async function waitForHttpReady(url: string, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let lastError = "not ready";
  while (Date.now() < deadline) {
    try {
      const resp = await fetch(url);
      if (resp.ok) {
        return;
      }
      lastError = `HTTP ${resp.status}`;
    } catch (err) {
      lastError = err instanceof Error ? err.message : String(err);
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for ${url} (${lastError})`);
}

function stopProcess(child: ChildProcess | null): Promise<void> {
  if (!child || child.killed || child.exitCode !== null) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve();
    }, 3_000);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });
    child.kill("SIGTERM");
  });
}

/**
 * Deterministic loopback TCP Mettler Toledo SICS industrial scale emulator.
 * Responds to `SI\r\n` polls with the currently configured SICS weight frame,
 * and acknowledges `T\r\n` (Tare) and `Z\r\n` (Zero) commands.
 */
class LoopbackSicsScale {
  private readonly server: net.Server;
  private readonly sockets = new Set<net.Socket>();
  private currentFrame = "S S        0.0 g\r\n";
  public port = 0;

  constructor() {
    this.server = net.createServer((socket) => {
      this.sockets.add(socket);
      let buffer = "";
      socket.on("data", (chunk) => {
        buffer += chunk.toString("ascii");
        let newlineIdx = buffer.indexOf("\n");
        while (newlineIdx !== -1) {
          const cmd = buffer.slice(0, newlineIdx).trim();
          buffer = buffer.slice(newlineIdx + 1);
          if (cmd === "SI" || cmd === "S") {
            socket.write(this.currentFrame);
          } else if (cmd === "T") {
            this.currentFrame = "S S        0.0 g\r\n";
            socket.write("T S        0.0 g\r\n");
          } else if (cmd === "Z") {
            this.currentFrame = "S S        0.0 g\r\n";
            socket.write("Z A\r\n");
          }
          newlineIdx = buffer.indexOf("\n");
        }
      });
      socket.on("close", () => {
        this.sockets.delete(socket);
      });
      socket.on("error", () => {
        this.sockets.delete(socket);
      });
    });
  }

  setFrame(frame: string): void {
    this.currentFrame = frame.endsWith("\r\n") ? frame : `${frame}\r\n`;
  }

  async start(): Promise<number> {
    return new Promise((resolve, reject) => {
      this.server.once("error", reject);
      this.server.listen(0, "127.0.0.1", () => {
        const addr = this.server.address();
        if (!addr || typeof addr === "string") {
          reject(new Error("Failed to bind loopback SICS scale"));
          return;
        }
        this.port = addr.port;
        resolve(addr.port);
      });
    });
  }

  async close(): Promise<void> {
    for (const socket of this.sockets) {
      socket.destroy();
    }
    this.sockets.clear();
    return new Promise((resolve) => {
      this.server.close(() => resolve());
    });
  }
}

interface StationE2EHarness {
  tmpDir: string;
  dbPath: string;
  edgeOrigin: string;
  printerTcpPort: number;
  printerHttpPort: number;
  scale: LoopbackSicsScale;
  processes: ChildProcess[];
}

async function startStationHarness(): Promise<StationE2EHarness> {
  if (!fs.existsSync(EDGE_BIN) || !fs.existsSync(PRINTER_SIM_BIN)) {
    throw new Error(
      `Missing compiled binaries (${EDGE_BIN}, ${PRINTER_SIM_BIN}). Run pnpm build:edge-bins first.`,
    );
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-station-e2e-"));
  const dbPath = path.join(tmpDir, "edge.db");

  const scale = new LoopbackSicsScale();
  await scale.start();

  const [edgePort, printerTcpPort, printerSnmpPort, printerHttpPort] = await Promise.all([
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
  ]);

  const processes: ChildProcess[] = [];

  const sim = spawn(
    PRINTER_SIM_BIN,
    [
      "--name",
      "Line 1 Thermal Printer",
      "--tcp-addr",
      `127.0.0.1:${printerTcpPort}`,
      "--snmp-addr",
      `127.0.0.1:${printerSnmpPort}`,
      "--http-addr",
      `127.0.0.1:${printerHttpPort}`,
    ],
    { stdio: "pipe" },
  );
  processes.push(sim);

  const edgeProc = spawn(
    EDGE_BIN,
    ["serve", "--bind", `127.0.0.1:${edgePort}`, "--db", dbPath],
    { stdio: "pipe" },
  );
  processes.push(edgeProc);

  const edgeOrigin = `http://127.0.0.1:${edgePort}`;

  try {
    await Promise.all([
      waitForHttpReady(`http://127.0.0.1:${printerHttpPort}/status`),
      waitForHttpReady(`${edgeOrigin}/healthz`),
    ]);
  } catch (err) {
    await Promise.all(processes.map((p) => stopProcess(p)));
    await scale.close();
    fs.rmSync(tmpDir, { recursive: true, force: true });
    throw err;
  }

  return {
    tmpDir,
    dbPath,
    edgeOrigin,
    printerTcpPort,
    printerHttpPort,
    scale,
    processes,
  };
}

async function teardownHarness(harness: StationE2EHarness): Promise<void> {
  await Promise.all(harness.processes.map((p) => stopProcess(p)));
  await harness.scale.close();
  fs.rmSync(harness.tmpDir, { recursive: true, force: true });
}

async function fetchPrinterLabelCount(printerHttpPort: number): Promise<number> {
  const resp = await fetch(`http://127.0.0.1:${printerHttpPort}/labels`);
  expect(resp.ok).toBe(true);
  const body = (await resp.json()) as { count: number };
  return body.count;
}

test.describe("Zetik Station Full-Stack Kiosk E2E DoD (live zetik-edge, SICS scale, 1024x768 touch, 100% air-gap)", () => {
  test.use({
    viewport: { width: 1024, height: 768 },
    hasTouch: true,
  });

  test("proves gloved badge login, OF/photo selection, Match & Verify lock/supervisor unlock, Auto-Print hysteresis, Controlled Reprint, and intact SHA-512 ledger", async ({
    context,
    page,
    request,
  }) => {
    const harness = await startStationHarness();
    try {
      // 1. Provision zetik-edge via isolated admin API request context so the kiosk page
      //    starts completely unauthenticated at /station/.
      const bootstrapResp = await request.post(`${harness.edgeOrigin}/api/v1/auth/bootstrap`, {
        data: {
          username: "admin",
          password: "factory-secret-99",
        },
      });
      expect(bootstrapResp.status()).toBe(201);

      const loginResp = await request.post(`${harness.edgeOrigin}/api/v1/auth/login`, {
        data: {
          username: "admin",
          password: "factory-secret-99",
        },
      });
      expect(loginResp.status()).toBe(200);
      const setCookieHeader = loginResp.headers()["set-cookie"] ?? "";
      const adminCookie = setCookieHeader.split(";")[0] ?? "";
      expect(adminCookie.startsWith("zetik_session=")).toBe(true);
      const adminHeaders = { Cookie: adminCookie };

      const poolResp = await request.post(`${harness.edgeOrigin}/api/v1/pools`, {
        headers: adminHeaders,
        data: {
          id: "pool-line-1",
          site_id: "site-eu",
          name: "Catch-Weight Line 1",
          failover_policy: "ACTIVE_STANDBY",
          max_in_flight: 1,
        },
      });
      expect(poolResp.status()).toBe(201);

      const printerResp = await request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-line-1/printers`,
        {
          headers: adminHeaders,
          data: {
            id: "prt-line-1",
            name: "Line 1 Printer",
            host: "127.0.0.1",
            port: harness.printerTcpPort,
            protocol: "ZPL",
            role: "PRIMARY",
            dpi: 203,
            head_max_um: 50_000_000,
          },
        },
      );
      expect(printerResp.status()).toBe(201);

      const tplResp = await request.post(`${harness.edgeOrigin}/api/v1/templates`, {
        headers: adminHeaders,
        data: {
          id: "tpl-catch-weight",
          slug: "catch-weight-tray",
          name: "Catch-Weight Tray Label",
          description: "EPIC 2.1 E2E catch-weight tray template",
        },
      });
      expect(tplResp.status()).toBe(201);

      const commitResp = await request.post(
        `${harness.edgeOrigin}/api/v1/templates/tpl-catch-weight/commits`,
        {
          headers: adminHeaders,
          data: {
            ir_payload: {
              ir_version: "1.0",
              id: "0195f2c0-7a1b-7000-8000-000000000740",
              canvas: {
                width_um: 80_000,
                height_um: 60_000,
                corner_radius_um: 2_000,
                gap_um: 3_000,
                media_type: "direct_thermal",
                orientation: 0,
              },
              variables: {
                product_name: { type: "string", max_length: 64 },
                locked_lot: { type: "string", max_length: 32 },
                gs1_310n: { type: "string", max_length: 16 },
              },
              computed: {},
              fragments: [],
              translations: {},
              layers: [
                {
                  type: "shape_box",
                  layer_id: "frame",
                  x_um: 2_000,
                  y_um: 2_000,
                  width_um: 76_000,
                  height_um: 56_000,
                  stroke_um: 300,
                  corner_radius_um: 0,
                  filled: false,
                },
                {
                  type: "rich_text",
                  layer_id: "product_title",
                  x_um: 5_000,
                  y_um: 6_000,
                  width_um: 70_000,
                  height_um: 10_000,
                  font_family: "Inter",
                  font_size_um: 3_000,
                  text_expr: "product_name",
                  align: "left",
                  rotation: 0,
                },
                {
                  type: "rich_text",
                  layer_id: "lot_line",
                  x_um: 5_000,
                  y_um: 20_000,
                  width_um: 70_000,
                  height_um: 8_000,
                  font_family: "JetBrainsMono",
                  font_size_um: 2_400,
                  text_expr: "locked_lot",
                  align: "left",
                  rotation: 0,
                },
              ],
            },
            commit_message: "Initial catch-weight E2E commit",
            activate: true,
          },
        },
      );
      expect(commitResp.status()).toBe(201);

      const scaleResp = await request.post(`${harness.edgeOrigin}/api/v1/scales`, {
        headers: adminHeaders,
        data: {
          id: "scale-line-1",
          name: "Mettler Toledo Line 1",
          protocol: "METTLER_TOLEDO_SICS",
          transport_type: "TCP",
          host: "127.0.0.1",
          port: harness.scale.port,
          poll_interval_ms: 50,
          allow_remote_tare_zero: true,
          enabled: true,
        },
      });
      expect(scaleResp.status()).toBe(201);

      const opAliceResp = await request.post(`${harness.edgeOrigin}/api/v1/station-operators`, {
        headers: adminHeaders,
        data: {
          id: "op-alice",
          display_name: "Alice Martin",
          badge: "BADGE-ALICE-01",
          pin: "1234",
          role: "OPERATOR_REPRINT",
        },
      });
      expect(opAliceResp.status()).toBe(201);

      const supBobResp = await request.post(`${harness.edgeOrigin}/api/v1/station-operators`, {
        headers: adminHeaders,
        data: {
          id: "sup-bob",
          display_name: "Bob Dupont",
          badge: "BADGE-SUP-99",
          pin: "9999",
          role: "SUPERVISOR",
        },
      });
      expect(supBobResp.status()).toBe(201);

      const productResp = await request.post(`${harness.edgeOrigin}/api/v1/station-products`, {
        headers: adminHeaders,
        data: {
          id: "prod-salmon",
          sku: "SALMON-FILET-1KG",
          gtin: "03760123456789",
          name: "Atlantic Salmon Fillet",
          min_target_mg: 1_000_000,
          max_target_mg: 1_500_000,
          photo_mime: "image/png",
          photo_base64: SAMPLE_PRODUCT_PNG_BASE64,
        },
      });
      expect(productResp.status()).toBe(201);

      const woResp = await request.post(`${harness.edgeOrigin}/api/v1/station-work-orders`, {
        headers: adminHeaders,
        data: {
          id: "wo-1001",
          of_number: "OF-2026-1001",
          product_id: "prod-salmon",
          locked_lot: "LOT-26-441A",
          target_quantity: 50,
          status: "ACTIVE",
        },
      });
      expect(woResp.status()).toBe(201);

      const stationResp = await request.post(`${harness.edgeOrigin}/api/v1/stations`, {
        headers: adminHeaders,
        data: {
          id: "station-line-1",
          name: "Line 1 — Catch-Weight",
          template_id: "tpl-catch-weight",
          pool_id: "pool-line-1",
          scale_id: "scale-line-1",
          auto_print_config: {
            enabled: true,
            debounce_ms: 200,
            min_weight_mg: 50_000,
            zero_return_mg: 10_000,
            gs1_310n_decimals: 3,
          },
          match_verify_config: {
            pre_print_enabled: true,
            post_print_enabled: false,
            require_lot_match: true,
          },
          allow_remote_tare_zero: true,
          reprint_reasons: [
            "DAMAGED_LABEL",
            "ROLL_CHANGE",
            "PRINT_DEFECT",
            "PEEL_ERROR",
            "OTHER",
          ],
          max_reprints_per_job: 2,
        },
      });
      expect(stationResp.status()).toBe(201);

      // 2. Enforce strict Air-Gap guard and load the compiled embedded apps/station bundle at /station/.
      const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);

      const stationPageResp = await page.goto(`${harness.edgeOrigin}/station/`, {
        waitUntil: "domcontentloaded",
      });
      expect(stationPageResp).not.toBeNull();
      expect(stationPageResp?.status()).toBe(200);
      expect(stationPageResp?.headers()["x-zetik-ui-fallback"]).toBeUndefined();

      // 3. Gloved badge login as Alice Martin (OPERATOR_REPRINT).
      await expect(page.getByText("Line 1 — Catch-Weight")).toBeVisible();
      await expect(page.getByText("Badge Scan (1-Second Login)")).toBeVisible();
      await page.getByLabel("Badge scan").fill("BADGE-ALICE-01");
      await page.getByRole("button", { name: "Unlock with Badge" }).click();

      await expect(page.getByText("Alice Martin")).toBeVisible();

      // 4. Select active Work Order (OF-2026-1001) and verify visible local reference photo + 1-bit preview.
      await page.getByRole("button", { name: "Change OF / Product" }).click();
      const woModal = page.getByRole("dialog", { name: "Select Work Order or Product" });
      await expect(woModal).toBeVisible();
      await woModal.getByRole("button", { name: /OF-2026-1001/i }).click();
      await expect(woModal).toHaveCount(0);

      await expect(page.getByText("OF-2026-1001")).toBeVisible();
      await expect(page.getByText("Atlantic Salmon Fillet")).toBeVisible();
      await expect(page.getByText("LOT-26-441A")).toBeVisible();

      const productPhoto = page.getByRole("img", { name: "Atlantic Salmon Fillet" });
      await expect(productPhoto).toBeVisible();
      await expect(productPhoto).toHaveAttribute("src", /\/api\/v1\/stations\/assets\/prod-salmon/);
      await expect
        .poll(async () =>
          productPhoto.evaluate((el) => {
            const img = el as HTMLImageElement;
            return img.complete && img.naturalWidth > 0;
          }),
        )
        .toBe(true);

      const thermalPreview = page.getByRole("img", { name: "Thermal label preview" });
      await expect(thermalPreview).toBeVisible();
      await expect
        .poll(async () =>
          thermalPreview.evaluate((el) => {
            const img = el as HTMLImageElement;
            return img.complete && img.naturalWidth > 0;
          }),
        )
        .toBe(true);

      // Pre-Print Match & Verify must block printing until tote barcode is verified.
      await expect(page.getByTestId("match-verify-status")).toContainText(
        "Pre-Print Scan Required",
      );
      await expect(page.getByRole("button", { name: "IMPRIMER" })).toBeDisabled();

      // 5. Simulate focus-free USB HID keyboard-wedge mismatch scan -> Safety Red full-screen lock.
      await page.evaluate(() => {
        if (document.activeElement instanceof HTMLElement) {
          document.activeElement.blur();
        }
      });
      await page.keyboard.type("(01)03760999999999(10)WRONG-LOT", { delay: 5 });
      await page.keyboard.press("Enter");

      const lockOverlay = page.getByTestId("match-verify-lock-overlay");
      await expect(lockOverlay).toBeVisible();
      await expect(lockOverlay).toContainText("MATCH & VERIFY MISMATCH — STATION LOCKED");
      await expect(page.getByTestId("lock-expected-payload")).toContainText("03760123456789");
      await expect(page.getByTestId("lock-scanned-payload")).toHaveText(
        "(01)03760999999999(10)WRONG-LOT",
      );

      // 5a. Non-supervisor unlock attempt (Alice Martin) MUST be rejected and keep lock active.
      await lockOverlay.getByLabel("Supervisor badge scan").fill("BADGE-ALICE-01");
      await lockOverlay.getByRole("button", { name: "Unlock Station" }).click();
      await expect(lockOverlay.getByRole("alert")).toBeVisible();
      await expect(lockOverlay).toBeVisible();

      // 5b. SUPERVISOR unlock (Bob Dupont) clears the Safety Red lock.
      await lockOverlay
        .getByLabel(/Corrective Action Note/i)
        .fill("Quarantined wrong tote and verified LOT-26-441A");
      await lockOverlay.getByLabel("Supervisor badge scan").fill("BADGE-SUP-99");
      await lockOverlay.getByRole("button", { name: "Unlock Station" }).click();
      await expect(lockOverlay).toHaveCount(0);

      // 6. Scan matching raw-material tote barcode -> Pre-Print Match & Verify arms station.
      await page.evaluate(() => {
        if (document.activeElement instanceof HTMLElement) {
          document.activeElement.blur();
        }
      });
      await page.keyboard.type("(01)03760123456789(10)LOT-26-441A", { delay: 5 });
      await page.keyboard.press("Enter");

      await expect(page.getByTestId("match-verify-status")).toContainText(
        "Match & Verify Armed",
      );
      await expect(page.getByRole("button", { name: "IMPRIMER" })).toBeEnabled();
      expect(await fetchPrinterLabelCount(harness.printerHttpPort)).toBe(0);

      // 7. Auto-Print on Stable Weight: motion -> stable tray 1 -> 1 label -> hysteresis hold -> zero-return -> tray 2.
      harness.scale.setFrame("S D      450.0 g");
      await expect(page.getByTestId("live-net-weight")).toHaveText("0.450 kg");
      expect(await fetchPrinterLabelCount(harness.printerHttpPort)).toBe(0);

      // Place stable Tray 1 (1250.0 g = 1.250 kg, inside 1.000-1.500 kg tolerance).
      harness.scale.setFrame("S S     1250.0 g");
      await expect(page.getByTestId("live-net-weight")).toHaveText("1.250 kg");
      await expect(page.getByTestId("weighing-status-banner")).toContainText(
        "IMPRIMÉ — Retirez le plateau pour réarmer",
      );
      await expect(page.getByText("(3103)001250")).toBeVisible();
      await expect.poll(() => fetchPrinterLabelCount(harness.printerHttpPort)).toBe(1);

      // Anti-duplicate hysteresis: keeping Tray 1 on the platter past debounce must NOT print a duplicate.
      await page.waitForTimeout(500);
      expect(await fetchPrinterLabelCount(harness.printerHttpPort)).toBe(1);

      // Zero-return re-arm: remove Tray 1 (0.0 g) clears the amber WAIT_ZERO_RETURN banner.
      harness.scale.setFrame("S S        0.0 g");
      await expect(page.getByTestId("live-net-weight")).toHaveText("0.000 kg");
      await expect(page.getByTestId("weighing-status-banner")).toContainText(
        "POIDS STABLE — Impression Auto",
      );
      await expect(page.getByTestId("weighing-status-banner")).toHaveAttribute(
        "data-tone",
        "green",
      );

      // Place stable Tray 2 (1380.0 g = 1.380 kg) -> prints exactly 1 additional label (total = 2).
      harness.scale.setFrame("S S     1380.0 g");
      await expect(page.getByTestId("live-net-weight")).toHaveText("1.380 kg");
      await expect(page.getByText("(3103)001380")).toBeVisible();
      await expect.poll(() => fetchPrinterLabelCount(harness.printerHttpPort)).toBe(2);

      // Return scale to empty platter before Controlled Reprint.
      harness.scale.setFrame("S S        0.0 g");

      // 8. Controlled Reprint with canonical reason (DAMAGED_LABEL).
      await page.getByRole("button", { name: "Controlled Reprint" }).click();
      const reprintDialog = page.getByRole("dialog", { name: "Controlled Reprint" });
      await expect(reprintDialog).toBeVisible();
      await reprintDialog.getByRole("button", { name: /DAMAGED_LABEL/i }).click();
      await reprintDialog.getByRole("button", { name: "Confirm Reprint" }).click();

      await expect(reprintDialog.getByRole("status")).toContainText("DAMAGED_LABEL");
      await reprintDialog.getByRole("button", { name: "Done" }).click();
      await expect(reprintDialog).toHaveCount(0);

      await expect.poll(() => fetchPrinterLabelCount(harness.printerHttpPort)).toBe(3);

      // 9. Verify intact SHA-512 print_ledger chain via REST API and CLI verify-ledger.
      const verifyResp = await request.get(`${harness.edgeOrigin}/api/v1/ledger/verify`, {
        headers: adminHeaders,
      });
      expect(verifyResp.ok()).toBe(true);
      const verifyBody = (await verifyResp.json()) as {
        valid: boolean;
        total_entries: number;
      };
      expect(verifyBody.valid).toBe(true);
      expect(verifyBody.total_entries).toBeGreaterThanOrEqual(5);

      const entriesResp = await request.get(
        `${harness.edgeOrigin}/api/v1/ledger/entries?from_seq=1&limit=100`,
        { headers: adminHeaders },
      );
      expect(entriesResp.ok()).toBe(true);
      const entries = (await entriesResp.json()) as Array<{
        event_type: string;
        reprint_reason?: string | null;
      }>;

      const printedEntries = entries.filter((e) => e.event_type === "PRINT_COMPLETED");
      const failedVerifyEntries = entries.filter((e) => e.event_type === "MATCH_VERIFY_FAILED");
      const unlockedVerifyEntries = entries.filter(
        (e) => e.event_type === "MATCH_VERIFY_UNLOCKED",
      );
      const reprintedEntries = entries.filter((e) => e.event_type === "LABEL_REPRINTED");

      expect(printedEntries.length).toBeGreaterThanOrEqual(2);
      expect(failedVerifyEntries.length).toBeGreaterThanOrEqual(1);
      expect(unlockedVerifyEntries.length).toBeGreaterThanOrEqual(1);
      expect(reprintedEntries.length).toBeGreaterThanOrEqual(1);
      expect(reprintedEntries.some((e) => e.reprint_reason === "DAMAGED_LABEL")).toBe(true);

      const cliOut = execFileSync(EDGE_BIN, ["verify-ledger", "--db", harness.dbPath], {
        encoding: "utf8",
      });
      const cliReport = JSON.parse(cliOut) as { valid: boolean; total_entries: number };
      expect(cliReport.valid).toBe(true);
      expect(cliReport.total_entries).toBe(verifyBody.total_entries);

      // 10. Assert strict air-gap invariant: zero external browser requests.
      airGap.assertZeroExternalRequests();
    } finally {
      await teardownHarness(harness);
    }
  });

  test("voids a dead RFID chip, re-issues its serial, and shows the per-job VOID counter in a Safety Red banner (Issue #80)", async ({
    context,
    page,
    request,
  }) => {
    const harness = await startStationHarness();
    try {
      const bootstrapResp = await request.post(`${harness.edgeOrigin}/api/v1/auth/bootstrap`, {
        data: { username: "admin", password: "factory-secret-99" },
      });
      expect(bootstrapResp.status()).toBe(201);
      const loginResp = await request.post(`${harness.edgeOrigin}/api/v1/auth/login`, {
        data: { username: "admin", password: "factory-secret-99" },
      });
      expect(loginResp.status()).toBe(200);
      const adminCookie = (loginResp.headers()["set-cookie"] ?? "").split(";")[0] ?? "";
      const adminHeaders = { Cookie: adminCookie };

      const poolResp = await request.post(`${harness.edgeOrigin}/api/v1/pools`, {
        headers: adminHeaders,
        data: {
          id: "pool-rfid",
          site_id: "site-eu",
          name: "RFID Pallet Line",
          failover_policy: "ACTIVE_STANDBY",
          max_in_flight: 1,
        },
      });
      expect(poolResp.status()).toBe(201);

      const printerResp = await request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-rfid/printers`,
        {
          headers: adminHeaders,
          data: {
            id: "prt-rfid",
            name: "Zebra ZT411 RFID",
            host: "127.0.0.1",
            port: harness.printerTcpPort,
            protocol: "ZPL",
            role: "PRIMARY",
            dpi: 203,
            head_max_um: 50_000_000,
          },
        },
      );
      expect(printerResp.status()).toBe(201);

      const tplResp = await request.post(`${harness.edgeOrigin}/api/v1/templates`, {
        headers: adminHeaders,
        data: {
          id: "tpl-pallet",
          slug: "pallet-sscc96",
          name: "Pallet SSCC-96",
          description: "Pallet label with an SSCC-96 RFID inlay",
        },
      });
      expect(tplResp.status()).toBe(201);

      const commitResp = await request.post(
        `${harness.edgeOrigin}/api/v1/templates/tpl-pallet/commits`,
        {
          headers: adminHeaders,
          data: {
            ir_payload: {
              ir_version: "1.1",
              id: "0194f1a2-7b3c-7def-8012-3456789abc80",
              canvas: {
                width_um: 100_000,
                height_um: 50_000,
                corner_radius_um: 0,
                gap_um: 3_000,
                media_type: "thermal_transfer",
                orientation: 0,
              },
              variables: { sscc: { type: "string", max_length: 18 } },
              layers: [
                {
                  type: "rich_text",
                  layer_id: "sscc-text",
                  x_um: 4_000,
                  y_um: 4_000,
                  width_um: 92_000,
                  height_um: 12_000,
                  rotation: 0,
                  text_expr: "sscc",
                  font_family: "sans",
                  font_size_um: 3_000,
                  align: "left",
                },
              ],
              rfid: {
                scheme: "sscc_96",
                gs1_company_prefix: "0614141",
                serial_expr: "sscc",
                verify_after_write: true,
                void_pattern_on_fail: true,
                filter_value: 2,
              },
            },
            commit_message: "SSCC-96 RFID pallet",
            activate: true,
          },
        },
      );
      expect(commitResp.status()).toBe(201);

      const opResp = await request.post(`${harness.edgeOrigin}/api/v1/station-operators`, {
        headers: adminHeaders,
        data: {
          id: "op-rfid",
          display_name: "Chloe Bernard",
          badge: "BADGE-RFID-07",
          pin: "4321",
          role: "OPERATOR",
        },
      });
      expect(opResp.status()).toBe(201);

      const stationResp = await request.post(`${harness.edgeOrigin}/api/v1/stations`, {
        headers: adminHeaders,
        data: {
          id: "station-rfid",
          name: "RFID Pallet Station",
          template_id: "tpl-pallet",
          pool_id: "pool-rfid",
        },
      });
      expect(stationResp.status()).toBe(201);

      // The first physical tag (zero-based label 0) carries a dead chip.
      const faultResp = await fetch(`http://127.0.0.1:${harness.printerHttpPort}/fault`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ kind: "dead_chip", at_label: 0 }),
      });
      expect(faultResp.ok).toBe(true);

      const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);
      const stationPageResp = await page.goto(`${harness.edgeOrigin}/station/`, {
        waitUntil: "domcontentloaded",
      });
      expect(stationPageResp?.status()).toBe(200);

      await expect(page.getByText("RFID Pallet Station")).toBeVisible();
      await page.getByLabel("Badge scan").fill("BADGE-RFID-07");
      await page.getByRole("button", { name: "Unlock with Badge" }).click();
      await expect(page.getByText("Chloe Bernard")).toBeVisible();

      const banner = page.getByTestId("rfid-void-banner");
      await expect(banner).toHaveCount(0);

      await page.getByRole("button", { name: "IMPRIMER" }).click();

      // The dead chip is voided and its serial re-issued on the next physical tag.
      await expect(banner).toBeVisible();
      await expect(banner).toHaveAttribute("role", "alert");
      await expect(banner).toHaveCSS("background-color", "rgb(239, 68, 68)");
      await expect(page.getByTestId("rfid-void-counter")).toHaveText("VOID 1");
      await expect(banner).toContainText("Dead chip");
      await expect.poll(() => fetchPrinterLabelCount(harness.printerHttpPort)).toBe(2);

      const entriesResp = await request.get(
        `${harness.edgeOrigin}/api/v1/ledger/entries?from_seq=1&limit=100`,
        { headers: adminHeaders },
      );
      expect(entriesResp.ok()).toBe(true);
      const entries = (await entriesResp.json()) as Array<{ event_type: string }>;
      expect(entries.filter((e) => e.event_type === "VOID_RFID")).toHaveLength(1);

      const verifyResp = await request.get(`${harness.edgeOrigin}/api/v1/ledger/verify`, {
        headers: adminHeaders,
      });
      expect(verifyResp.ok()).toBe(true);
      expect(((await verifyResp.json()) as { valid: boolean }).valid).toBe(true);

      airGap.assertZeroExternalRequests();
    } finally {
      await teardownHarness(harness);
    }
  });
});
