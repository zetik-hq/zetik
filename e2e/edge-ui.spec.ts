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

interface LiveEdgeHarness {
  tmpDir: string;
  dbPath: string;
  watchedDir: string;
  edgeOrigin: string;
  printer1TcpPort: number;
  printer1HttpPort: number;
  printer2TcpPort: number;
  printer2HttpPort: number;
  processes: ChildProcess[];
}

async function startLiveEdgeHarness(): Promise<LiveEdgeHarness> {
  if (!fs.existsSync(EDGE_BIN) || !fs.existsSync(PRINTER_SIM_BIN)) {
    throw new Error(
      `Missing compiled binaries (${EDGE_BIN}, ${PRINTER_SIM_BIN}). Run pnpm build:edge-bins first.`,
    );
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-edge-e2e-"));
  const dbPath = path.join(tmpDir, "edge.db");
  const watchedDir = path.join(tmpDir, "erp-drop");
  fs.mkdirSync(watchedDir, { recursive: true });

  const [
    edgePort,
    printer1TcpPort,
    printer1SnmpPort,
    printer1HttpPort,
    printer2TcpPort,
    printer2SnmpPort,
    printer2HttpPort,
  ] = await Promise.all([
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
  ]);

  const processes: ChildProcess[] = [];

  const sim1 = spawn(
    PRINTER_SIM_BIN,
    [
      "--name",
      "Printer 01",
      "--tcp-addr",
      `127.0.0.1:${printer1TcpPort}`,
      "--snmp-addr",
      `127.0.0.1:${printer1SnmpPort}`,
      "--http-addr",
      `127.0.0.1:${printer1HttpPort}`,
    ],
    { stdio: "pipe" },
  );
  processes.push(sim1);

  const sim2 = spawn(
    PRINTER_SIM_BIN,
    [
      "--name",
      "Printer 02",
      "--tcp-addr",
      `127.0.0.1:${printer2TcpPort}`,
      "--snmp-addr",
      `127.0.0.1:${printer2SnmpPort}`,
      "--http-addr",
      `127.0.0.1:${printer2HttpPort}`,
    ],
    { stdio: "pipe" },
  );
  processes.push(sim2);

  const edgeProc = spawn(
    EDGE_BIN,
    [
      "serve",
      "--bind",
      `127.0.0.1:${edgePort}`,
      "--db",
      dbPath,
      "--watched-folder-scan-ms",
      "100",
      "--watched-folder-stability-ms",
      "50",
      "--loopback-relay",
    ],
    { stdio: "pipe" },
  );
  processes.push(edgeProc);

  const edgeOrigin = `http://127.0.0.1:${edgePort}`;

  try {
    await Promise.all([
      waitForHttpReady(`http://127.0.0.1:${printer1HttpPort}/status`),
      waitForHttpReady(`http://127.0.0.1:${printer2HttpPort}/status`),
      waitForHttpReady(`${edgeOrigin}/healthz`),
    ]);
  } catch (err) {
    await Promise.all(processes.map((p) => stopProcess(p)));
    fs.rmSync(tmpDir, { recursive: true, force: true });
    throw err;
  }

  return {
    tmpDir,
    dbPath,
    watchedDir,
    edgeOrigin,
    printer1TcpPort,
    printer1HttpPort,
    printer2TcpPort,
    printer2HttpPort,
    processes,
  };
}

async function teardownHarness(harness: LiveEdgeHarness): Promise<void> {
  await Promise.all(harness.processes.map((p) => stopProcess(p)));
  fs.rmSync(harness.tmpDir, { recursive: true, force: true });
}

test.describe("Zetik Edge Screen 4 Fleet Supervision Cockpit E2E (live zetik-edge, 100% air-gap)", () => {
  test("verifies admin login, scoped API key, live SSE failover, Amber/Red wear bars, Watched Folder archival, and zetik-assist Kill Switch + ledger integrity", async ({
    context,
    page,
  }) => {
    const harness = await startLiveEdgeHarness();
    try {
      const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);

      // Verify embedded edge-ui SPA is served directly by zetik-edge (not dev fallback).
      const rootResponse = await page.goto(harness.edgeOrigin, {
        waitUntil: "domcontentloaded",
      });
      expect(rootResponse).not.toBeNull();
      expect(rootResponse?.status()).toBe(200);
      expect(rootResponse?.headers()["x-zetik-ui-fallback"]).toBeUndefined();

      // 1. Admin bootstrap + sign-in flow.
      await expect(
        page.getByText("Initialize Edge Administrator"),
      ).toBeVisible();
      await page.getByLabel("Password", { exact: true }).fill("factory-secret-99");
      await page.getByLabel("Confirm Password", { exact: true }).fill("factory-secret-99");
      await page.getByRole("button", { name: "Create Admin & Sign In" }).click();

      await expect(
        page.getByText("Zetik Edge · Fleet Supervision Cockpit"),
      ).toBeVisible();
      await expect(page.getByTestId("sse-status-badge")).toContainText("SSE Live");

      // Sign out and verify standard Admin Login works with persisted credentials.
      await page.getByRole("button", { name: "Sign Out" }).click();
      await expect(page.getByText("Local Administrator Sign In")).toBeVisible();
      await page.getByLabel("Username", { exact: true }).fill("admin");
      await page.getByLabel("Password", { exact: true }).fill("factory-secret-99");
      await page.getByRole("button", { name: "Sign In" }).click();
      await expect(
        page.getByText("Zetik Edge · Fleet Supervision Cockpit"),
      ).toBeVisible();
      await expect(page.getByTestId("sse-status-badge")).toContainText("SSE Live");

      // 2. Create a scoped `print` API key from Screen 4 and capture the one-time secret.
      await page.getByTestId("tab-api-keys").click();
      await page.getByLabel("Key Name").fill("erp-dock-1");
      await page.getByRole("button", { name: "Create API Key" }).click();

      const keyBanner = page.getByTestId("issued-api-key-banner");
      await expect(keyBanner).toBeVisible();
      const bannerText = (await keyBanner.textContent()) ?? "";
      const apiKeyMatch = /ztk_[a-zA-Z0-9_-]+/.exec(bannerText);
      expect(apiKeyMatch).not.toBeNull();
      const printApiKey = apiKeyMatch?.[0] ?? "";
      expect(printApiKey.startsWith("ztk_")).toBe(true);

      // 3. Provision Dock 1 pool, Printer 01 (PRIMARY) & Printer 02 (STANDBY_FAILOVER)
      //    wired to live virtual TCP 9100 simulators, plus an active template commit.
      const poolResp = await page.request.post(`${harness.edgeOrigin}/api/v1/pools`, {
        data: {
          id: "pool-dock-1",
          site_id: "site-eu",
          name: "Dock 1",
          failover_policy: "ACTIVE_STANDBY",
          max_in_flight: 1,
        },
      });
      expect(poolResp.status()).toBe(201);

      // 500 mm thermal head limit (500_000 um) so 4 labels (412 mm) => 82.4% AMBER,
      // and 5 labels (515 mm) => 100% RED critical wear.
      const prt1Resp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-dock-1/printers`,
        {
          data: {
            id: "prt-01",
            name: "Printer 01",
            host: "127.0.0.1",
            port: harness.printer1TcpPort,
            protocol: "ZPL",
            role: "PRIMARY",
            dpi: 203,
            head_max_um: 500_000,
          },
        },
      );
      expect(prt1Resp.status()).toBe(201);

      const prt2Resp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-dock-1/printers`,
        {
          data: {
            id: "prt-02",
            name: "Printer 02",
            host: "127.0.0.1",
            port: harness.printer2TcpPort,
            protocol: "ZPL",
            role: "STANDBY_FAILOVER",
            dpi: 203,
            head_max_um: 500_000,
          },
        },
      );
      expect(prt2Resp.status()).toBe(201);

      const tplResp = await page.request.post(`${harness.edgeOrigin}/api/v1/templates`, {
        data: {
          id: "tpl-gs1-pallet",
          slug: "gs1-pallet",
          name: "GS1 Pallet Label",
          description: "Air-gap E2E pallet label template",
        },
      });
      expect(tplResp.status()).toBe(201);

      const commitResp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/templates/tpl-gs1-pallet/commits`,
        {
          data: {
            ir_payload: {
              schema_version: 1,
              width_um: 100_000,
              height_um: 100_000,
              elements: [],
            },
            commit_message: "Initial E2E commit",
            activate: true,
          },
        },
      );
      expect(commitResp.status()).toBe(201);

      // Reload cockpit so Pool Map hydrates Dock 1 and subscribes to live SSE.
      await page.reload({ waitUntil: "domcontentloaded" });
      await expect(page.getByTestId("sse-status-badge")).toContainText("SSE Live");
      await expect(page.getByTestId("pool-card-pool-dock-1")).toBeVisible();
      await expect(page.getByTestId("printer-card-prt-01")).toBeVisible();
      await expect(page.getByTestId("printer-card-prt-02")).toBeVisible();

      const prt1WearBar = page
        .getByTestId("printer-card-prt-01")
        .getByTestId("wear-bar");
      const prt2WearBar = page
        .getByTestId("printer-card-prt-02")
        .getByTestId("wear-bar");
      await expect(prt1WearBar).toHaveAttribute("data-wear-level", "NORMAL");
      await expect(prt2WearBar).toHaveAttribute("data-wear-level", "NORMAL");

      // 4a. Print 4 labels (412 mm / 500 mm = 82.4%) to push Printer 01 into AMBER wear via live SSE.
      const amberPrintResp = await fetch(`${harness.edgeOrigin}/api/v1/print`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${printApiKey}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          pool_id: "pool-dock-1",
          idempotency_key: "e2e-amber-wear-burst",
          raw_payload: "^XA^FO20,20^FDAMBER-BURST^FS^XZ",
          quantity: 4,
          height_um: 100_000,
          gap_um: 3_000,
        }),
      });
      expect(amberPrintResp.status).toBe(201);

      await expect(prt1WearBar).toHaveAttribute("data-wear-level", "AMBER");
      await expect(
        page.getByTestId("printer-card-prt-01").getByTestId("wear-badge"),
      ).toContainText("Amber Preventive");

      // 4b. Inject "Ribbon Out" on Printer 01 simulator and send a 5-label burst.
      //     Expect automatic failover to Printer 02 + live SSE banner + RED wear bar on Printer 02.
      const faultResp = await fetch(
        `http://127.0.0.1:${harness.printer1HttpPort}/fault`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ kind: "ribbon_out" }),
        },
      );
      expect(faultResp.ok).toBe(true);

      const failoverPrintResp = await fetch(`${harness.edgeOrigin}/api/v1/print`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${printApiKey}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          pool_id: "pool-dock-1",
          idempotency_key: "e2e-failover-red-burst",
          raw_payload: "^XA^FO20,20^FDFAILOVER-BURST^FS^XZ",
          quantity: 5,
          height_um: 100_000,
          gap_um: 3_000,
        }),
      });
      expect(failoverPrintResp.status).toBe(201);

      const failoverBanner = page.getByTestId("failover-transition-banner");
      await expect(failoverBanner).toBeVisible();
      await expect(failoverBanner).toContainText("Printer 01");
      await expect(failoverBanner).toContainText(/ribbon[_ ]out/i);
      await expect(failoverBanner).toContainText(
        "redirected to Printer 02 (Standby Active)",
      );

      await expect(page.getByTestId("printer-status-prt-01")).toContainText(
        /FAULT:\s*ribbon[_ ]out/i,
      );
      await expect(page.getByTestId("printer-status-prt-02")).toContainText(
        "STANDBY ACTIVE",
      );

      await expect(prt2WearBar).toHaveAttribute("data-wear-level", "RED");
      await expect(
        page.getByTestId("printer-card-prt-02").getByTestId("wear-badge"),
      ).toContainText("Red Critical");

      // Confirm virtual Printer 02 actually received all 5 labels over TCP 9100.
      const sim2Labels = (await (
        await fetch(`http://127.0.0.1:${harness.printer2HttpPort}/labels`)
      ).json()) as { count: number };
      expect(sim2Labels.count).toBeGreaterThanOrEqual(5);

      // 5. Watched Folder visual mapper: upload sample CSV, save rule, drop real CSV, verify archive.
      await page.getByTestId("tab-watched-folders").click();
      await page.getByTestId("sample-file-input").setInputFiles({
        name: "sap-export.csv",
        mimeType: "text/csv",
        buffer: Buffer.from(
          "gtin,lot,expiry,qty\n03760123456789,LOT-26A,270630,1\n",
          "utf8",
        ),
      });

      await expect(page.getByText(/Detected Fields \(4\)/)).toBeVisible();
      await page.getByLabel("Rule Name").fill("SAP Shipping Drops");
      await page.getByLabel("Watched Directory Path").fill(harness.watchedDir);
      await page
        .getByRole("button", { name: /Save & Activate Watched Folder Rule/i })
        .click();

      await expect(
        page.getByText(/Saved and activated Watched Folder rule "SAP Shipping Drops"/),
      ).toBeVisible();

      // Drop a real CSV file into incoming/ and wait for transactional archival into archive/.
      const incomingDir = path.join(harness.watchedDir, "incoming");
      const archiveFile = path.join(harness.watchedDir, "archive", "order-001.csv");
      const errorDir = path.join(harness.watchedDir, "error");
      fs.mkdirSync(incomingDir, { recursive: true });
      fs.writeFileSync(
        path.join(incomingDir, "order-001.csv"),
        "gtin,lot,expiry,qty\n03760123456789,LOT-26B,270930,1\n",
        "utf8",
      );

      await expect
        .poll(() => fs.existsSync(archiveFile), { timeout: 10_000 })
        .toBe(true);
      if (fs.existsSync(errorDir)) {
        expect(fs.readdirSync(errorDir)).toEqual([]);
      }

      // 6. zetik-assist lifecycle: open Level 2 session -> Industrial Amber banner -> Safety Red Kill Switch.
      await expect(page.getByTestId("assist-active-banner")).toHaveCount(0);
      await page.getByTestId("open-assist-modal-btn").click();
      await page.getByLabel(/Level 2 — Sandbox/i).click();
      await page
        .getByRole("button", { name: "Generate ZTK Code & Open Session" })
        .click();

      const assistBanner = page.getByTestId("assist-active-banner");
      await expect(assistBanner).toBeVisible();
      await expect(page.getByTestId("assist-banner-code")).toHaveText(
        /^ZTK-[A-Z0-9]{3}-[A-Z0-9]{3}$/,
      );
      await expect(page.getByTestId("assist-banner-level")).toContainText(
        "Level 2 Sandbox + Printer IP",
      );
      await expect(page.getByTestId("assist-banner-level")).toContainText("Printer 01");

      // Click Safety Red Kill Switch and confirm immediate banner clearance.
      await page.getByTestId("assist-kill-switch").click();
      await expect(page.getByTestId("assist-active-banner")).toHaveCount(0);

      // 7. Verify ledger chain integrity via REST API and CLI `verify-ledger`, including SUPPORT_ASSIST_ACTION.
      const verifyResp = await page.request.get(
        `${harness.edgeOrigin}/api/v1/ledger/verify`,
      );
      expect(verifyResp.ok()).toBe(true);
      const verifyBody = (await verifyResp.json()) as {
        valid: boolean;
        total_entries: number;
      };
      expect(verifyBody.valid).toBe(true);
      expect(verifyBody.total_entries).toBeGreaterThanOrEqual(4);

      const entriesResp = await page.request.get(
        `${harness.edgeOrigin}/api/v1/ledger/entries`,
      );
      expect(entriesResp.ok()).toBe(true);
      const entries = (await entriesResp.json()) as Array<{ event_type: string }>;
      expect(
        entries.some((entry) => entry.event_type === "SUPPORT_ASSIST_ACTION"),
      ).toBe(true);

      const cliOut = execFileSync(EDGE_BIN, ["verify-ledger", "--db", harness.dbPath], {
        encoding: "utf8",
      });
      const cliReport = JSON.parse(cliOut) as { valid: boolean; total_entries: number };
      expect(cliReport.valid).toBe(true);
      expect(cliReport.total_entries).toBe(verifyBody.total_entries);

      // 8. Enforce strict air-gap invariant: zero external browser network requests.
      airGap.assertZeroExternalRequests();
    } finally {
      await teardownHarness(harness);
    }
  });

  test("edits a printer RFID calibration and reads its VOID log after a dead chip", async ({
    context,
    page,
  }) => {
    const harness = await startLiveEdgeHarness();
    try {
      const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);
      await page.goto(harness.edgeOrigin, { waitUntil: "domcontentloaded" });
      await page.getByLabel("Password", { exact: true }).fill("factory-secret-99");
      await page.getByLabel("Confirm Password", { exact: true }).fill("factory-secret-99");
      await page.getByRole("button", { name: "Create Admin & Sign In" }).click();
      await expect(
        page.getByText("Zetik Edge · Fleet Supervision Cockpit"),
      ).toBeVisible();

      const poolResp = await page.request.post(`${harness.edgeOrigin}/api/v1/pools`, {
        data: {
          id: "pool-rfid",
          site_id: "site-eu",
          name: "RFID Dock",
          failover_policy: "ACTIVE_STANDBY",
          max_in_flight: 1,
        },
      });
      expect(poolResp.status()).toBe(201);
      const printerResp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-rfid/printers`,
        {
          data: {
            id: "prt-rfid",
            name: "ZT411 RFID",
            host: "127.0.0.1",
            port: harness.printer1TcpPort,
            protocol: "ZPL",
            role: "PRIMARY",
            dpi: 203,
            head_max_um: 50_000_000_000,
          },
        },
      );
      expect(printerResp.status()).toBe(201);
      const tplResp = await page.request.post(`${harness.edgeOrigin}/api/v1/templates`, {
        data: {
          id: "tpl-rfid-pallet",
          slug: "rfid-pallet",
          name: "RFID Pallet",
          description: "SSCC-96 RFID pallet label",
        },
      });
      expect(tplResp.status()).toBe(201);
      const commitResp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/templates/tpl-rfid-pallet/commits`,
        {
          data: {
            ir_payload: {
              ir_version: "1.1",
              id: "0194f1a2-7b3c-7def-8012-3456789abc81",
              canvas: {
                width_um: 100_000,
                height_um: 50_000,
                corner_radius_um: 0,
                gap_um: 3_000,
                media_type: "thermal_transfer",
                orientation: 0,
              },
              variables: { sscc: { type: "string", max_length: 18 } },
              layers: [],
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
      const commit = (await commitResp.json()) as { id: string };

      await page.reload({ waitUntil: "domcontentloaded" });
      const card = page.getByTestId("printer-card-prt-rfid");
      await expect(card).toBeVisible();
      await expect(page.getByTestId("rfid-capable-prt-rfid")).toHaveText("No RFID");

      // Edit the calibration: invalid input is refused client-side, valid input persists.
      await page.getByTestId("rfid-toggle-prt-rfid").click();
      await expect(page.getByTestId("rfid-voids-empty-prt-rfid")).toBeVisible();
      await card.getByLabel("RFID-capable (eligible as RFID backup)").check();
      await card.getByLabel("Max Attempts").fill("0");
      await page.getByTestId("rfid-save-prt-rfid").click();
      await expect(page.getByTestId("rfid-error-prt-rfid")).toContainText(
        "Max attempts must be between 1 and 10.",
      );
      await card.getByLabel("Max Attempts").fill("4");
      await card.getByLabel("VOID Length (dots)").fill("120");
      await card.getByLabel("Write Power").fill("25");
      await card.getByLabel("Encode Position").fill("B30");
      await card.getByLabel("Consecutive VOID Threshold").fill("2");
      await page.getByTestId("rfid-save-prt-rfid").click();
      await expect(page.getByTestId("rfid-saved-prt-rfid")).toHaveText(
        "RFID calibration saved.",
      );
      await expect(page.getByTestId("rfid-capable-prt-rfid")).toHaveText("RFID-capable");

      // The capability flag and calibration are exposed in the pools API for backup selection.
      const poolsResp = await page.request.get(`${harness.edgeOrigin}/api/v1/pools`);
      expect(poolsResp.ok()).toBe(true);
      const pools = (await poolsResp.json()) as Array<{
        endpoints: Array<{ id: string; rfid: Record<string, unknown> }>;
      }>;
      const stored = pools
        .flatMap((p) => p.endpoints)
        .find((ep) => ep.id === "prt-rfid");
      expect(stored?.rfid).toEqual({
        rfid_capable: true,
        max_attempts: 4,
        void_length_dots: 120,
        write_power: 25,
        encode_position: "B30",
        max_consecutive_voids: 2,
      });

      // Kill the first chip on the simulator, print one RFID label, and read the VOID log.
      const faultResp = await fetch(
        `http://127.0.0.1:${harness.printer1HttpPort}/fault`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ kind: "dead_chip", at_label: 0 }),
        },
      );
      expect(faultResp.ok).toBe(true);
      const printResp = await page.request.post(`${harness.edgeOrigin}/api/v1/print`, {
        data: {
          pool_id: "pool-rfid",
          idempotency_key: "e2e-rfid-dead-chip",
          template_commit_id: commit.id,
          variables: {},
          quantity: 1,
        },
      });
      expect(printResp.status()).toBe(201);
      const job = (await printResp.json()) as { job_id: string };

      await page.getByTestId("rfid-voids-refresh-prt-rfid").click();
      const voidLog = page.getByTestId("rfid-voids-prt-rfid");
      await expect(voidLog).toBeVisible();
      const rows = voidLog.locator("tbody tr");
      await expect(rows).toHaveCount(1);
      await expect(rows.first()).toContainText(job.job_id);
      await expect(rows.first()).toContainText(/^\d{4}-\d{2}-\d{2}T/);
      await expect(rows.first()).toContainText("no_read_back");
      await expect(rows.first().locator("td").nth(2)).toHaveText(/^\d{18}$/);
      await expect(rows.first().locator("td").nth(3)).toHaveText("1");

      airGap.assertZeroExternalRequests();
    } finally {
      await teardownHarness(harness);
    }
  });
});
