import { execFileSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { installAirGapGuard } from "./airgap-guard.js";
import {
  allocateFreeTcpPort,
  spawnDrained,
  stopProcess,
  waitForHttpReady,
  withHarnessRetry,
  type DrainedProcess,
} from "./harness.js";
import { createEphemeralPgDatabase, type EphemeralPgDatabase } from "./pg-ephemeral.js";

const REPO_ROOT = process.cwd();
const TARGET_DEBUG_DIR = path.join(REPO_ROOT, "target", "debug");
const EDGE_ENTERPRISE_BIN = path.join(TARGET_DEBUG_DIR, "zetik-edge-enterprise");
const PRINTER_SIM_BIN = path.join(TARGET_DEBUG_DIR, "zetik-printer-sim");
const HUB_BIN = path.join(TARGET_DEBUG_DIR, "zetik-hub");
/** Test-only key generator: every key it prints derives from a fixed public seed. */
const AIRGAP_FIXTURE_BIN = path.join(TARGET_DEBUG_DIR, "examples", "airgap_fixture");

const ADMIN = { username: "admin", password: "factory-secret-99" };
const FRAMES_PATH = "/api/v1/license/fountain/frames";
/**
 * Hybrid post-quantum signature checks run unoptimized in debug binaries and
 * slow down sharply on a loaded CI host, so license steps get a wider window.
 */
const SIGNATURE_TIMEOUT_MS = 60_000;

function requireBinaries(bins: string[]): void {
  const missing = bins.filter((bin) => !fs.existsSync(bin));
  if (missing.length > 0) {
    throw new Error(
      `Missing compiled binaries (${missing.join(", ")}). Run pnpm build:edge-bins and pnpm build:hub-bin first.`,
    );
  }
}

/** Runs the Air-Gap fixture generator and returns its stdout. */
function fixture(args: string[]): string {
  return execFileSync(AIRGAP_FIXTURE_BIN, args, { encoding: "utf8" }).trim();
}

/** Reads a fixture frame file: one Fountain Code frame per line. */
function readFrames(file: string): string[] {
  return fs
    .readFileSync(file, "utf8")
    .split("\n")
    .filter((line) => line.length > 0);
}

/**
 * Types a keyboard-wedge scan as one in-page burst, as `station.spec.ts` does: a
 * per-key CDP round trip can stretch past the 80 ms burst gap on a loaded machine.
 */
async function scanHidBurst(page: Page, payload: string): Promise<void> {
  await page.evaluate((text) => {
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
    for (const key of [...text, "Enter"]) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
    }
  }, payload);
}

interface EdgeHarness {
  tmpDir: string;
  edgeOrigin: string;
  printerTcpPort: number;
  printerHttpPort: number;
  processes: ChildProcess[];
}

async function startEdgeHarnessOnce(coldRootHex: string): Promise<EdgeHarness> {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-airgap-e2e-"));
  const [edgePort, printerTcpPort, printerSnmpPort, printerHttpPort] = await Promise.all([
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
    allocateFreeTcpPort(),
  ]);
  const processes: ChildProcess[] = [];

  const sim = spawnDrained(PRINTER_SIM_BIN, [
    "--name",
    "Air-Gap Line Printer",
    "--tcp-addr",
    `127.0.0.1:${printerTcpPort}`,
    "--snmp-addr",
    `127.0.0.1:${printerSnmpPort}`,
    "--http-addr",
    `127.0.0.1:${printerHttpPort}`,
  ]);
  processes.push(sim.child);

  // Air-gap serve mode: no Hub, a .zlic license directory, and the fixture Cold Root
  // trusted for both License Delegation Certificates and .zfix patches.
  const edge = spawnDrained(EDGE_ENTERPRISE_BIN, [
    "serve",
    "--bind",
    `127.0.0.1:${edgePort}`,
    "--root",
    tmpDir,
    "--db",
    path.join(tmpDir, "edge.db"),
    "--license-dir",
    path.join(tmpDir, "license"),
    "--license-cold-root-hex",
    coldRootHex,
    "--zfix-cold-root-hex",
    coldRootHex,
  ]);
  processes.push(edge.child);

  const edgeOrigin = `http://127.0.0.1:${edgePort}`;
  try {
    await Promise.all([
      waitForHttpReady(`http://127.0.0.1:${printerHttpPort}/status`, sim),
      waitForHttpReady(`${edgeOrigin}/healthz`, edge),
    ]);
  } catch (err) {
    await Promise.all(processes.map((p) => stopProcess(p)));
    fs.rmSync(tmpDir, { recursive: true, force: true });
    throw err;
  }
  return { tmpDir, edgeOrigin, printerTcpPort, printerHttpPort, processes };
}

async function stopEdgeHarness(harness: EdgeHarness): Promise<void> {
  await Promise.all(harness.processes.map((p) => stopProcess(p)));
  fs.rmSync(harness.tmpDir, { recursive: true, force: true });
}

async function printerLabelCount(printerHttpPort: number): Promise<number> {
  const resp = await fetch(`http://127.0.0.1:${printerHttpPort}/labels`);
  expect(resp.ok).toBe(true);
  const body = (await resp.json()) as { count: number };
  return body.count;
}

/** Prints one label through the live Edge and waits for the simulator to receive it. */
async function printOneLabel(
  request: APIRequestContext,
  harness: EdgeHarness,
  idempotencyKey: string,
): Promise<void> {
  const before = await printerLabelCount(harness.printerHttpPort);
  const resp = await request.post(`${harness.edgeOrigin}/api/v1/print`, {
    data: {
      pool_id: "pool-airgap",
      idempotency_key: idempotencyKey,
      raw_payload: `^XA^FO20,20^FD${idempotencyKey}^FS^XZ`,
      quantity: 1,
      height_um: 50_000,
      gap_um: 3_000,
    },
  });
  expect(resp.status()).toBe(201);
  await expect
    .poll(() => printerLabelCount(harness.printerHttpPort), { timeout: 20_000 })
    .toBe(before + 1);
}

test.describe("Air-Gap diagnostics and optical .zlic activation (live zetik-edge-enterprise and zetik-hub, zero external network)", () => {
  test.describe.configure({ timeout: 240_000 });

  test("exports .zdiag, previews and applies .zfix, activates a .zlic over Fountain frames, and keeps printing in Grace and Expired", async ({
    context,
    page,
  }) => {
    requireBinaries([EDGE_ENTERPRISE_BIN, PRINTER_SIM_BIN, AIRGAP_FIXTURE_BIN]);
    const coldRootHex = fixture(["cold-root-hex"]);
    const harness = await withHarnessRetry(() => startEdgeHarnessOnce(coldRootHex));
    try {
      const airGap = await installAirGapGuard(context, [harness.edgeOrigin]);
      const api = page.request;

      // 1. Bootstrap the Edge administrator. The session cookie lands in the browser
      //    context, so the cockpit and the Station kiosk below share it.
      expect((await api.post(`${harness.edgeOrigin}/api/v1/auth/bootstrap`, { data: ADMIN })).status()).toBe(201);
      expect((await api.post(`${harness.edgeOrigin}/api/v1/auth/login`, { data: ADMIN })).status()).toBe(200);

      const licenseResp = await api.get(`${harness.edgeOrigin}/api/v1/license`);
      expect(licenseResp.status()).toBe(200);
      const initial = (await licenseResp.json()) as { status: string; hardware_fingerprint: string };
      expect(initial.status).toBe("community");
      expect(initial.hardware_fingerprint).toMatch(/\S/);

      // The License Authority answers the scanned fingerprint with a bundle bound to it.
      const bundleDir = path.join(harness.tmpDir, "bundle");
      fixture(["bundle", "--fingerprint", initial.hardware_fingerprint, "--out-dir", bundleDir]);

      expect(
        (
          await api.post(`${harness.edgeOrigin}/api/v1/pools`, {
            data: {
              id: "pool-airgap",
              site_id: "site-airgap",
              name: "Air-Gap Line",
              failover_policy: "ACTIVE_STANDBY",
              max_in_flight: 1,
            },
          })
        ).status(),
      ).toBe(201);
      expect(
        (
          await api.post(`${harness.edgeOrigin}/api/v1/pools/pool-airgap/printers`, {
            data: {
              id: "prt-airgap",
              name: "Air-Gap Printer",
              host: "127.0.0.1",
              port: harness.printerTcpPort,
              protocol: "ZPL",
              role: "PRIMARY",
              dpi: 203,
              head_max_um: 50_000_000,
            },
          })
        ).status(),
      ).toBe(201);

      // 2. Cockpit Air-Gap tab: the Hardware Fingerprint QR and the delegation import.
      await page.goto(harness.edgeOrigin, { waitUntil: "domcontentloaded" });
      await page.getByTestId("tab-air-gap").click();
      await expect(page.getByTestId("hardware-fingerprint")).toContainText(initial.hardware_fingerprint);
      await expect(page.getByAltText(/Hardware Fingerprint QR/i)).toBeVisible();
      await expect(page.getByTestId("high-legibility-guidance")).toBeVisible();

      await page.getByTestId("delegation-file-input").setInputFiles(path.join(bundleDir, "delegation.ldc"));
      await expect(page.getByTestId("airgap-message")).toContainText(
        "Delegation certificate ldc-e2e-0001 imported.",
        { timeout: SIGNATURE_TIMEOUT_MS },
      );

      // 3. Optical activation at the Station kiosk: each Fountain frame arrives as one
      //    USB HID keyboard-wedge burst; progress streams as received / k.
      await page.goto(`${harness.edgeOrigin}/station/`, { waitUntil: "domcontentloaded" });
      await page.getByRole("button", { name: "Activate node license" }).click();
      await expect(page.getByTestId("station-node-fingerprint")).toContainText(initial.hardware_fingerprint);
      const progress = page.getByTestId("station-fountain-progress");
      await expect(progress).toHaveText("0 / ?");

      let completed = false;
      let scanned = 0;
      for (const frame of readFrames(path.join(bundleDir, "valid.frames"))) {
        const answer = page.waitForResponse((r) => r.url().endsWith(FRAMES_PATH));
        await scanHidBurst(page, frame);
        const resp = await answer;
        expect(resp.status()).toBe(200);
        scanned += 1;
        const body = (await resp.json()) as { complete: boolean; needed: number | null };
        if (!body.complete) {
          // The answer reports progress only while the transfer is pending.
          expect(body.needed).toBe(3);
          await expect(progress).toHaveText(/^\d+ \/ 3$/);
        } else {
          completed = true;
          break;
        }
      }
      expect(completed).toBe(true);
      // Decoding needs at least k = 3 distinct frames.
      expect(scanned).toBeGreaterThanOrEqual(3);
      await expect(page.getByRole("status")).toContainText("Node activated: license lic-e2e-valid (valid).", {
        timeout: SIGNATURE_TIMEOUT_MS,
      });

      // 4. Back in the cockpit: one-click .zdiag export.
      await page.goto(harness.edgeOrigin, { waitUntil: "domcontentloaded" });
      await page.getByTestId("tab-air-gap").click();
      await expect(page.getByTestId("license-status")).toContainText(/valid/i);

      const downloadPromise = page.waitForEvent("download");
      await page.getByTestId("zdiag-export-btn").click();
      const download = await downloadPromise;
      expect(download.suggestedFilename()).toMatch(/\.zdiag$/);
      const zdiagPath = path.join(harness.tmpDir, download.suggestedFilename());
      await download.saveAs(zdiagPath);
      expect(fs.statSync(zdiagPath).size).toBeGreaterThan(0);
      await expect(page.getByTestId("airgap-message")).toContainText("exported.");

      // 5. Two-step .zfix: visual diff preview, then the digest-bound confirmation.
      const zfixPath = path.join(harness.tmpDir, "retune.zfix");
      fixture(["zfix", "--printer-id", "prt-airgap", "--out", zfixPath]);
      await page.getByTestId("zfix-file-input").setInputFiles(zfixPath);
      const diff = page.getByTestId("zfix-diff");
      await expect(diff).toBeVisible();
      await expect(diff).toContainText("prt-airgap");
      await expect(diff).toContainText("300");
      const applyBtn = page.getByTestId("zfix-apply-btn");
      await expect(applyBtn).toBeDisabled();
      const digest = ((await page.getByTestId("zfix-digest").textContent()) ?? "").trim();
      expect(digest).toMatch(/^[0-9a-f]{128}$/i);
      await page.getByTestId("zfix-digest-confirm").fill(digest.slice(0, 8));
      await expect(applyBtn).toBeEnabled();
      await applyBtn.click();
      await expect(page.getByTestId("airgap-message")).toContainText("Patch zfix-e2e-0001 applied", {
        timeout: SIGNATURE_TIMEOUT_MS,
      });

      const printersResp = await api.get(`${harness.edgeOrigin}/api/v1/pools/pool-airgap/printers`);
      if (printersResp.ok()) {
        expect(JSON.stringify(await printersResp.json())).toContain('"dpi":300');
      }

      await printOneLabel(api, harness, "airgap-valid-print");

      // 6. Grace: a non-blocking banner, and printing continues.
      await page.getByTestId("zlic-file-input").setInputFiles(path.join(bundleDir, "grace.zlic"));
      await expect(page.getByTestId("airgap-message")).toContainText("License lic-e2e-grace installed (grace).", {
        timeout: SIGNATURE_TIMEOUT_MS,
      });
      await expect(page.getByTestId("license-grace-banner")).toBeVisible();
      await printOneLabel(api, harness, "airgap-grace-print");
      await expect(page.getByTestId("tab-air-gap")).toBeEnabled();

      // 7. Expired: enterprise features lock, the banner stays non-blocking, and
      //    printing still continues.
      await page.getByTestId("zlic-file-input").setInputFiles(path.join(bundleDir, "expired.zlic"));
      await expect(page.getByTestId("airgap-message")).toContainText(
        "License lic-e2e-expired installed (expired).",
        { timeout: SIGNATURE_TIMEOUT_MS },
      );
      await expect(page.getByTestId("license-expired-banner")).toBeVisible();
      await printOneLabel(api, harness, "airgap-expired-print");

      const expiredExport = await api.post(`${harness.edgeOrigin}/api/v1/assist/zdiag/export`, {
        data: { recipient: "support" },
      });
      expect(expiredExport.status()).toBe(403);

      airGap.assertZeroExternalRequests();
    } finally {
      await stopEdgeHarness(harness);
    }
  });

  test("activates the Hub fleet license over High-Legibility Fountain frames from the License tab", async ({
    context,
    page,
  }) => {
    requireBinaries([HUB_BIN, AIRGAP_FIXTURE_BIN]);
    const coldRootHex = fixture(["cold-root-hex"]);
    const bundleDir = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-airgap-hub-e2e-"));
    let db: EphemeralPgDatabase | null = null;
    let proc: DrainedProcess | null = null;
    try {
      const started = await withHarnessRetry(async () => {
        const pg = await createEphemeralPgDatabase();
        const port = await allocateFreeTcpPort();
        const hub = spawnDrained(HUB_BIN, [], {
          ...process.env,
          ZETIK_HUB_DATABASE_URL: pg.dbUrl,
          ZETIK_HUB_CA_MASTER_KEY: "3a".repeat(32),
          ZETIK_HUB_BIND_ADDR: `127.0.0.1:${port}`,
          ZETIK_HUB_PG_TLS_MODE: "disable",
          ZETIK_LICENSE_COLD_ROOT: coldRootHex,
        });
        try {
          await waitForHttpReady(`http://127.0.0.1:${port}/healthz`, hub);
        } catch (err) {
          await stopProcess(hub.child);
          await pg.drop();
          throw err;
        }
        return { pg, hub, hubOrigin: `http://127.0.0.1:${port}` };
      });
      db = started.pg;
      proc = started.hub;
      const { hubOrigin } = started;
      const airGap = await installAirGapGuard(context, [hubOrigin]);

      await page.goto(hubOrigin, { waitUntil: "networkidle" });
      await page.getByLabel("Administrator Username").fill("hub-root");
      await page.getByLabel("Administrator Password").fill("Hub-Break-Glass-2026!");
      await page.getByRole("button", { name: /Bootstrap & Sign In/i }).click();
      await expect(page.getByText(/Zetik Hub Control Plane/i)).toBeVisible();

      await page.getByTestId("hub-tab-license").click();
      await expect(page.getByTestId("hub-license-status")).toContainText(/community/i);
      const fingerprint = ((await page.getByTestId("hub-license-fingerprint").textContent()) ?? "").trim();
      expect(fingerprint).toMatch(/\S/);
      await expect(page.getByAltText("Hub Hardware Fingerprint QR code")).toBeVisible();

      fixture(["bundle", "--fingerprint", fingerprint, "--out-dir", bundleDir]);

      await page.getByTestId("hub-delegation-file-input").setInputFiles(path.join(bundleDir, "delegation.ldc"));
      await expect(page.getByText("Delegation certificate ldc-e2e-0001 imported.")).toBeVisible({
        timeout: SIGNATURE_TIMEOUT_MS,
      });

      const guidance = page.getByTestId("hub-high-legibility-guidance");
      await expect(guidance).toContainText("Standard frames");
      await page.getByRole("switch", { name: "High-Legibility mode" }).click();
      await expect(guidance).toContainText("High-Legibility frames");

      const frames = readFrames(path.join(bundleDir, "valid-hl.frames"));
      await page.getByTestId("hub-fountain-frames-input").fill(frames.join("\n"));
      await page.getByRole("button", { name: "Ingest frames" }).click();
      await expect(page.getByText(/License lic-e2e-valid activated from \d+ frame\(s\)\./)).toBeVisible({
        timeout: SIGNATURE_TIMEOUT_MS,
      });
      await expect(page.getByTestId("hub-license-status")).toContainText(/valid/i);
      await expect(page.getByTestId("hub-license-sites")).toHaveText("0 / 5");

      airGap.assertZeroExternalRequests();
    } finally {
      await stopProcess(proc?.child ?? null);
      await db?.drop();
      fs.rmSync(bundleDir, { recursive: true, force: true });
    }
  });
});
