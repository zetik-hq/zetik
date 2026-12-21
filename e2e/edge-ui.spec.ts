import { execFileSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { runA11yAudit, toggleThemeAndSettle } from "./a11y-helper.js";
import { installAirGapGuard } from "./airgap-guard.js";
import {
  allocateFreeTcpPort,
  spawnDrained,
  stopProcess,
  waitForHttpReady,
  withHarnessRetry,
} from "./harness.js";

const REPO_ROOT = process.cwd();
const TARGET_DEBUG_DIR = path.join(REPO_ROOT, "target", "debug");
const EDGE_BIN = path.join(TARGET_DEBUG_DIR, "zetik-edge");
const PRINTER_SIM_BIN = path.join(TARGET_DEBUG_DIR, "zetik-printer-sim");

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
  return withHarnessRetry(startLiveEdgeHarnessOnce);
}

async function startLiveEdgeHarnessOnce(): Promise<LiveEdgeHarness> {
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

  const sim1 = spawnDrained(PRINTER_SIM_BIN, [
    "--name",
    "Printer 01",
    "--tcp-addr",
    `127.0.0.1:${printer1TcpPort}`,
    "--snmp-addr",
    `127.0.0.1:${printer1SnmpPort}`,
    "--http-addr",
    `127.0.0.1:${printer1HttpPort}`,
  ]);
  processes.push(sim1.child);

  const sim2 = spawnDrained(PRINTER_SIM_BIN, [
    "--name",
    "Printer 02",
    "--tcp-addr",
    `127.0.0.1:${printer2TcpPort}`,
    "--snmp-addr",
    `127.0.0.1:${printer2SnmpPort}`,
    "--http-addr",
    `127.0.0.1:${printer2HttpPort}`,
  ]);
  processes.push(sim2.child);

  const edgeProc = spawnDrained(EDGE_BIN, [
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
  ]);
  processes.push(edgeProc.child);

  const edgeOrigin = `http://127.0.0.1:${edgePort}`;

  try {
    await Promise.all([
      waitForHttpReady(`http://127.0.0.1:${printer1HttpPort}/status`, sim1),
      waitForHttpReady(`http://127.0.0.1:${printer2HttpPort}/status`, sim2),
      waitForHttpReady(`${edgeOrigin}/healthz`, edgeProc),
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
  // Harness startup alone may take up to HARNESS_READY_TIMEOUT_MS on a loaded machine.
  test.describe.configure({ timeout: 180_000 });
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

      // 1. Admin bootstrap + sign-in flow (verify default dark theme + dark/light WCAG 2.2 AA).
      await expect(
        page.getByText("Initialize Edge Administrator"),
      ).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.dataset.theme)).toBe("dark");
      await runA11yAudit(page);
      await toggleThemeAndSettle(page, "Switch to light theme", "light");
      await runA11yAudit(page);
      await toggleThemeAndSettle(page, "Switch to dark theme", "dark");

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
      await runA11yAudit(page);
      await toggleThemeAndSettle(page, "Switch to light theme", "light");
      await runA11yAudit(page);
      await toggleThemeAndSettle(page, "Switch to dark theme", "dark");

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

      // The assist action is ledgered after the kill switch returns, so poll for it.
      await expect
        .poll(async () => {
          const entriesResp = await page.request.get(
            `${harness.edgeOrigin}/api/v1/ledger/entries`,
          );
          expect(entriesResp.ok()).toBe(true);
          const entries = (await entriesResp.json()) as Array<{ event_type: string }>;
          return entries.some((entry) => entry.event_type === "SUPPORT_ASSIST_ACTION");
        })
        .toBe(true);

      // The edge keeps appending (failover jobs, watched-folder prints) while the CLI
      // opens the database, so an exact count match raced. The ledger is append-only:
      // the later CLI read must see at least every entry the REST read verified.
      const cliOut = execFileSync(EDGE_BIN, ["verify-ledger", "--db", harness.dbPath], {
        encoding: "utf8",
      });
      const cliReport = JSON.parse(cliOut) as { valid: boolean; total_entries: number };
      expect(cliReport.valid).toBe(true);
      expect(cliReport.total_entries).toBeGreaterThanOrEqual(verifyBody.total_entries);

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

  test("pauses an RFID job on consecutive dead chips and resumes it gap-free from Edge UI and Zetik Station (Issue #91)", async ({
    context,
    page,
  }) => {
    const harness = await startLiveEdgeHarness();
    const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);

    try {
      await page.goto(harness.edgeOrigin, { waitUntil: "domcontentloaded" });
      await page.getByLabel("Password", { exact: true }).fill("ZetikRfidResume91!");
      await page.getByLabel("Confirm Password", { exact: true }).fill("ZetikRfidResume91!");
      await page.getByRole("button", { name: "Create Admin & Sign In" }).click();
      await expect(page.getByTestId("tab-pools")).toBeVisible({ timeout: 15_000 });

      // Create an RFID pool with one RFID-capable primary (threshold 2) and one plain standby.
      const poolResp = await page.request.post(`${harness.edgeOrigin}/api/v1/pools`, {
        data: {
          id: "pool-rfid-91",
          name: "RFID Recovery Line",
          site_id: "site-e2e",
          failover_policy: "ACTIVE_STANDBY",
          max_in_flight: 4,
        },
      });
      expect(poolResp.status()).toBe(201);

      const primaryResp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/pools/pool-rfid-91/printers`,
        {
          data: {
            id: "prt-rfid-91",
            name: "Zebra ZT411R",
            host: "127.0.0.1",
            port: harness.printer1TcpPort,
            protocol: "ZPL",
            role: "PRIMARY",
            dpi: 203,
            head_max_um: 50_000_000_000,
          },
        },
      );
      expect(primaryResp.status()).toBe(201);

      const calResp = await page.request.put(
        `${harness.edgeOrigin}/api/v1/pools/pool-rfid-91/printers/prt-rfid-91/rfid`,
        {
          data: {
            rfid_capable: true,
            max_attempts: 3,
            void_length_dots: null,
            write_power: null,
            encode_position: null,
            max_consecutive_voids: 2,
          },
        },
      );
      expect(calResp.status()).toBe(200);

      const tplResp = await page.request.post(`${harness.edgeOrigin}/api/v1/templates`, {
        data: {
          id: "tpl-rfid-91",
          tenant_id: "local",
          slug: "pallet-sscc96-91",
          name: "Pallet SSCC-96 Resume",
          description: "SSCC-96 RFID pause-and-resume test",
        },
      });
      expect(tplResp.status()).toBe(201);
      const commitResp = await page.request.post(
        `${harness.edgeOrigin}/api/v1/templates/tpl-rfid-91/commits`,
        {
          data: {
            ir_payload: {
              ir_version: "1.1",
              id: "0194f1a2-7b3c-7def-8012-3456789abc91",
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
            commit_message: "SSCC-96 RFID resume template",
            activate: true,
          },
        },
      );
      expect(commitResp.status()).toBe(201);
      const commit = (await commitResp.json()) as { id: string };

      // 1. Edge UI pause & resume recovery:
      // Label 0 succeeds (SSCC 1), labels 1 and 2 fail -> 2 consecutive voids pause the job.
      for (const atLabel of [1, 2]) {
        const faultResp = await fetch(`http://127.0.0.1:${harness.printer1HttpPort}/fault`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ kind: "dead_chip", at_label: atLabel }),
        });
        expect(faultResp.ok).toBe(true);
      }

      const pauseResp = await page.request.post(`${harness.edgeOrigin}/api/v1/print`, {
        data: {
          pool_id: "pool-rfid-91",
          idempotency_key: "e2e-rfid-pause-edge-ui",
          template_commit_id: commit.id,
          variables: {},
          quantity: 3,
        },
      });
      expect(pauseResp.status()).toBe(409);

      const pausedListResp = await page.request.get(
        `${harness.edgeOrigin}/api/v1/rfid/paused-jobs?pool_id=pool-rfid-91`,
      );
      expect(pausedListResp.status()).toBe(200);
      const pausedJobs = (await pausedListResp.json()) as Array<{
        job_id: string;
        confirmed_count: number;
        total_labels: number;
        next_sscc: string;
      }>;
      expect(pausedJobs).toHaveLength(1);
      const firstPaused = pausedJobs[0];
      if (!firstPaused) {
        throw new Error("expected one paused RFID job for Edge UI recovery");
      }
      const edgeJobId = firstPaused.job_id;
      expect(firstPaused.confirmed_count).toBe(1);
      expect(firstPaused.total_labels).toBe(3);

      // Reload Edge UI and verify the paused RFID job card and Resume action appear.
      await page.reload({ waitUntil: "domcontentloaded" });
      const pausedCard = page.getByTestId("edge-paused-rfid-jobs");
      await expect(pausedCard).toBeVisible({ timeout: 15_000 });
      await expect(pausedCard).toContainText(edgeJobId);
      await expect(pausedCard).toContainText("1/3 verified");
      await expect(pausedCard).toContainText(firstPaused.next_sscc);

      // Clear media fault and click Resume Job in Edge UI.
      const clearResp = await fetch(`http://127.0.0.1:${harness.printer1HttpPort}/clear`, {
        method: "POST",
      });
      expect(clearResp.ok).toBe(true);

      await page.getByTestId(`edge-rfid-resume-btn-${edgeJobId}`).click();
      await expect(pausedCard).toBeHidden({ timeout: 15_000 });

      const completedJobResp = await page.request.get(
        `${harness.edgeOrigin}/api/v1/jobs/${encodeURIComponent(edgeJobId)}`,
      );
      expect(completedJobResp.status()).toBe(200);
      const completedJob = (await completedJobResp.json()) as {
        status: string;
        printed_count: number;
      };
      expect(completedJob.status).toBe("COMPLETED");
      expect(completedJob.printed_count).toBe(3);

      const simStatus1 = (await (
        await fetch(`http://127.0.0.1:${harness.printer1HttpPort}/status`)
      ).json()) as { rfid_counters: { valid: number; void: number } };
      expect(simStatus1.rfid_counters).toEqual({ valid: 3, void: 2 });

      // 2. Zetik Station pause & resume recovery:
      const opResp = await page.request.post(`${harness.edgeOrigin}/api/v1/station-operators`, {
        data: {
          id: "op-rfid-91",
          display_name: "Claire RFID",
          badge: "BADGE-RFID-91",
          pin: "9191",
          role: "OPERATOR",
        },
      });
      expect(opResp.status()).toBe(201);

      const stationResp = await page.request.post(`${harness.edgeOrigin}/api/v1/stations`, {
        data: {
          id: "station-rfid-91",
          name: "RFID Station 91",
          template_id: "tpl-rfid-91",
          pool_id: "pool-rfid-91",
        },
      });
      expect(stationResp.status()).toBe(201);

      // Fault next 2 physical labels (total printed so far is 5: 3 valid + 2 void -> labels 5 and 6).
      for (const atLabel of [5, 6]) {
        const faultResp = await fetch(`http://127.0.0.1:${harness.printer1HttpPort}/fault`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ kind: "dead_chip", at_label: atLabel }),
        });
        expect(faultResp.ok).toBe(true);
      }

      const pauseResp2 = await page.request.post(`${harness.edgeOrigin}/api/v1/print`, {
        data: {
          pool_id: "pool-rfid-91",
          idempotency_key: "e2e-rfid-pause-station",
          template_commit_id: commit.id,
          variables: {},
          quantity: 2,
        },
      });
      expect(pauseResp2.status()).toBe(409);

      const pausedList2 = (await (
        await page.request.get(`${harness.edgeOrigin}/api/v1/rfid/paused-jobs?pool_id=pool-rfid-91`)
      ).json()) as Array<{ job_id: string }>;
      expect(pausedList2).toHaveLength(1);
      const secondPaused = pausedList2[0];
      if (!secondPaused) {
        throw new Error("expected one paused RFID job for Zetik Station recovery");
      }
      const stationJobId = secondPaused.job_id;

      // Open Zetik Station, sign in, verify paused banner, clear fault, and click Resume.
      await page.goto(`${harness.edgeOrigin}/station/?station=station-rfid-91`, {
        waitUntil: "domcontentloaded",
      });
      const badgeInput = page.getByLabel(/Badge scan/i);
      await expect(badgeInput).toBeVisible({ timeout: 15_000 });
      await badgeInput.fill("BADGE-RFID-91");
      await badgeInput.press("Enter");
      await expect(page.getByText("Claire RFID")).toBeVisible({ timeout: 15_000 });

      const stationBanner = page.getByTestId("rfid-paused-banner");
      await expect(stationBanner).toBeVisible({ timeout: 15_000 });
      await expect(stationBanner).toContainText(stationJobId);

      const clearResp2 = await fetch(`http://127.0.0.1:${harness.printer1HttpPort}/clear`, {
        method: "POST",
      });
      expect(clearResp2.ok).toBe(true);

      await page.getByTestId("rfid-resume-btn").click();
      await expect(stationBanner).toBeHidden({ timeout: 15_000 });

      // Verify second job completed and ledger hash chain is intact.
      const completedJob2 = (await (
        await page.request.get(
          `${harness.edgeOrigin}/api/v1/jobs/${encodeURIComponent(stationJobId)}`,
        )
      ).json()) as { status: string; printed_count: number };
      expect(completedJob2.status).toBe("COMPLETED");
      expect(completedJob2.printed_count).toBe(2);

      const verifyResp = await page.request.get(`${harness.edgeOrigin}/api/v1/ledger/verify`);
      expect(verifyResp.status()).toBe(200);
      const verified = (await verifyResp.json()) as { valid: boolean };
      expect(verified.valid).toBe(true);

      airGap.assertZeroExternalRequests();
    } finally {
      await teardownHarness(harness);
    }
  });
});
