import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { installAirGapGuard } from "./airgap-guard.js";
import {
  allocateFreeTcpPort,
  spawnDrained,
  stopProcess,
  waitForHttpReady,
  withHarnessRetry,
  type DrainedProcess,
} from "./harness.js";
import {
  createEphemeralPgDatabase,
  type EphemeralPgDatabase,
} from "./pg-ephemeral.js";

const REPO_ROOT = process.cwd();
const HUB_BIN = path.join(REPO_ROOT, "target", "debug", "zetik-hub");

interface LiveHubHarness {
  db: EphemeralPgDatabase;
  hubOrigin: string;
  proc: DrainedProcess;
}

async function startLiveHubHarness(): Promise<LiveHubHarness> {
  if (!fs.existsSync(HUB_BIN)) {
    throw new Error(
      `Missing compiled zetik-hub binary (${HUB_BIN}). Run pnpm build:hub-bin first.`,
    );
  }
  return withHarnessRetry(startLiveHubHarnessOnce);
}

async function startLiveHubHarnessOnce(): Promise<LiveHubHarness> {
  const db = await createEphemeralPgDatabase();
  const port = await allocateFreeTcpPort();
  const hubOrigin = `http://127.0.0.1:${port}`;
  const proc = spawnDrained(HUB_BIN, [], {
    ...process.env,
    ZETIK_HUB_DATABASE_URL: db.dbUrl,
    ZETIK_HUB_CA_MASTER_KEY:
      "3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a",
    ZETIK_HUB_BIND_ADDR: `127.0.0.1:${port}`,
    ZETIK_HUB_PG_TLS_MODE: "disable",
  });

  try {
    await waitForHttpReady(`${hubOrigin}/healthz`, proc);
  } catch (err) {
    await stopProcess(proc.child);
    await db.drop();
    throw err;
  }

  return { db, hubOrigin, proc };
}

async function stopLiveHubHarness(harness: LiveHubHarness | null): Promise<void> {
  if (!harness) return;
  await stopProcess(harness.proc.child);
  await harness.db.drop();
}

test.describe("Zetik Hub embedded hub-ui Control Plane (Air-Gapped E2E)", () => {
  test.setTimeout(120_000);

  let harness: LiveHubHarness | null = null;

  test.beforeEach(async () => {
    harness = await startLiveHubHarness();
  });

  test.afterEach(async () => {
    await stopLiveHubHarness(harness);
    harness = null;
  });

  test("covers all 6 Hub workflows, RBAC denial feedback, and zero external requests", async ({
    context,
    page,
  }) => {
    if (!harness) throw new Error("Hub harness not started");
    const airgap = await installAirGapGuard(context, [harness.hubOrigin]);

    // 1. Load embedded SPA and bootstrap + sign in as local break-glass admin.
    await page.goto(harness.hubOrigin, { waitUntil: "networkidle" });
    await expect(
      page.getByRole("heading", { name: /Zetik Hub — Multi-Site Control Plane/i }),
    ).toBeVisible();

    await page.getByLabel("Administrator Username").fill("hub-root");
    await page.getByLabel("Administrator Password").fill("Hub-Break-Glass-2026!");
    await page.getByRole("button", { name: /Bootstrap & Sign In/i }).click();

    await expect(page.getByText(/Zetik Hub Control Plane/i)).toBeVisible();
    await expect(page.getByText(/hub-root \(BREAK-GLASS\)/i)).toBeVisible();

    // 2. Organization hierarchy (tenant -> site -> line), RBAC assignment, template QA denial, Four-Eyes slot.
    await page.getByLabel("New Tenant Slug").fill("acme-pharma");
    await page.getByLabel("New Tenant Name").fill("Acme Pharma");
    await page.getByRole("button", { name: /Create Tenant/i }).click();
    await expect(page.getByText('Tenant "Acme Pharma" created.')).toBeVisible();

    await page.getByLabel("New Site Slug").fill("lyon-plant");
    await page.getByLabel("New Site Name").fill("Lyon Plant");
    await page.getByRole("button", { name: /Add Site/i }).click();
    await expect(page.getByText('Site "Lyon Plant" created.')).toBeVisible();

    await page.getByLabel("New Line Slug").fill("pack-01");
    await page.getByLabel("New Line Name").fill("Packaging Line 01");
    await page.getByRole("button", { name: /Add Line/i }).click();
    await expect(page.getByText('Line "Packaging Line 01" created.')).toBeVisible();

    await page.getByLabel("New User Username").fill("qa-alice");
    await page.getByLabel("New User Display Name").fill("Alice QA");
    await page.getByRole("button", { name: /Create User/i }).click();
    await expect(page.getByText('User "qa-alice" created.')).toBeVisible();

    await page.getByLabel("RBAC Role").selectOption("QUALITY_APPROVER");
    await page.getByRole("button", { name: /Grant Role/i }).click();
    await expect(page.getByText(/Granted QUALITY_APPROVER/i)).toBeVisible();

    await expect(page.getByTestId("four-eyes-comparator-slot")).toBeVisible();

    await page.getByLabel("New Template Slug").fill("gs1-carton");
    await page.getByLabel("New Template Name").fill("GS1 Carton Label");
    await page.getByRole("button", { name: /Create Template/i }).click();
    await expect(page.getByText('Template "GS1 Carton Label" created.')).toBeVisible();

    await page.getByRole("button", { name: /Record Commit/i }).click();
    await expect(
      page.getByText(/Immutable SHA-512 template commit recorded/i),
    ).toBeVisible();

    await page.getByRole("button", { name: /Submit QA_REVIEW/i }).click();
    await expect(page.getByText(/transitioned to QA_REVIEW/i)).toBeVisible();

    // Non-QUALITY_APPROVER (SUPER_ADMIN) attempts approval -> actionable RBAC denial banner.
    await page.getByRole("button", { name: /Approve \(APPROVED_PROD\)/i }).click();
    await expect(page.getByTestId("rbac-denial-banner")).toContainText(
      /only a QUALITY_APPROVER/i,
    );

    // 3. Edge Fleet & HA: register active node + compromised node, mint Enrollment Token, revoke compromised node.
    await page.getByRole("tab", { name: /Edge Fleet & HA/i }).click();
    await page.getByLabel("Edge Node Hostname").fill("edge-lyon-01");
    await page.getByLabel("Edge Node Display Name").fill("Lyon Edge 01");
    await page.getByRole("button", { name: /Register Node/i }).click();
    await expect(page.getByText('Edge node "Lyon Edge 01" registered.')).toBeVisible();
    await expect(
      page.locator("tr", { hasText: "edge-lyon-01" }).getByText("AWAITING_HEARTBEAT"),
    ).toBeVisible();

    await page.getByLabel("Edge Node Hostname").fill("edge-lyon-02");
    await page.getByLabel("Edge Node Display Name").fill("Lyon Edge 02");
    await page.getByRole("button", { name: /Register Node/i }).click();
    await expect(page.getByText('Edge node "Lyon Edge 02" registered.')).toBeVisible();

    await page.getByRole("button", { name: /Mint Enrollment Token/i }).click();
    await expect(page.getByTestId("minted-enrollment-token")).toBeVisible();

    const edge2Row = page.locator("tr", { hasText: "edge-lyon-02" });
    await edge2Row.getByRole("button", { name: /Revoke Node/i }).click();
    await expect(
      page.getByText(/Immediate gRPC \/ mTLS Revocation Denylist \(1\)/i),
    ).toBeVisible();

    // 4. Serial Pools & Range Leases: create SSCC_18 pool and allocate Range Lease to active node.
    await page.getByRole("tab", { name: /Serial Pools & Leases/i }).click();
    await page.getByLabel("Serial Pool Name").fill("EU-SSCC-Pallets");
    await page.getByRole("button", { name: /Create Serial Pool/i }).click();
    await expect(page.getByText('Serial pool "EU-SSCC-Pallets" created.')).toBeVisible();

    await page
      .getByLabel("Target Edge Node for Lease")
      .selectOption({ label: "Lyon Edge 01 (edge-lyon-01)" });
    await page.getByRole("button", { name: /Allocate Range Lease/i }).click();
    await expect(page.getByText(/Allocated exclusive Range Lease/i)).toBeVisible();
    await expect(page.getByText(/\[1 \.\. 1000\]/)).toBeVisible();

    // 5. Consolidated Print Ledger & WORM: one-click cryptographic verification.
    await page.getByRole("tab", { name: /Print Ledger & WORM/i }).click();
    await page
      .getByRole("button", { name: /Verify SHA-512 Chain & PQC Seals/i })
      .click();
    await expect(page.getByTestId("ledger-verification-report")).toContainText(
      /Cryptographic Verification PASSED/i,
    );

    // 6. SSO Providers (OIDC) + IdP Group Mapping + Internal CA + Sign Out discovery check.
    await page.getByRole("tab", { name: /SSO & Trust Anchors/i }).click();
    await expect(page.getByText(/INTERNAL CA: Ed25519/i)).toBeVisible();

    await page.getByLabel("SSO Provider Slug").fill("corp-okta");
    await page.getByLabel("SSO Provider Display Name").fill("Corporate Okta");
    await page.getByRole("button", { name: /Save SSO Provider/i }).click();
    await expect(
      page.getByText(/SSO provider "Corporate Okta" \(OIDC\) configured/i),
    ).toBeVisible();

    await page.getByLabel("IdP Group Name").fill("qa-approvers-eu");
    await page.getByRole("button", { name: /Add Mapping/i }).click();
    await expect(page.getByText(/qa-approvers-eu ->/)).toBeVisible();

    // Sign out and verify the newly configured SSO provider is discovered on the Auth screen.
    await page.getByRole("button", { name: /Sign Out/i }).click();
    await expect(
      page.getByRole("button", { name: /Start OIDC PKCE Flow/i }),
    ).toBeVisible();

    // Air-gap invariant: zero external network requests across the entire session.
    airgap.assertZeroExternalRequests();
  });
});
