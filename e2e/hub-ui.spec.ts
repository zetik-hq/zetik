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

import { SAMPLE_LABEL_DOCUMENT } from "../packages/wasm-client/src/sample.js";

const REPO_ROOT = process.cwd();
/** Step-up compliance PIN provisioned for the E2E QUALITY_APPROVER (test-only value). */
const QA_COMPLIANCE_PIN = "e2e-qa-pin-2026";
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
  test.setTimeout(240_000);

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

    await page
      .getByLabel("Template IR Payload")
      .fill(JSON.stringify(SAMPLE_LABEL_DOCUMENT));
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

    // Provision the reviewer's step-up compliance PIN and mint the session used at the end.
    await page.getByLabel("Compliance PIN").fill(QA_COMPLIANCE_PIN);
    await page.getByRole("button", { name: /Set Compliance PIN/i }).click();
    await expect(page.getByText(/Compliance PIN set for qa-alice/i)).toBeVisible();
    await page
      .locator("tr", { hasText: "qa-alice" })
      .getByRole("button", { name: /Mint Token/i })
      .click();
    const qaSessionToken = (
      await page.getByTestId("issued-user-session-token").innerText()
    ).trim();
    expect(qaSessionToken.length).toBeGreaterThan(0);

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

    // 6. Sanitary inspection: lot search answers well under the 10 s budget.
    await page.getByRole("tab", { name: /Sanitary Inspection/i }).click();
    await page.getByLabel("Inspection Query", { exact: true }).fill("LOT-E2E-NONE");
    await page.getByRole("button", { name: /^Search$/ }).click();
    await expect(page.getByTestId("inspection-summary")).toContainText(
      /0 print record\(s\) found/i,
      { timeout: 10_000 },
    );

    // 7. Qualification & homologation: IQ (<= 30 s, dev-unsigned badge), 45-check OQ, signed SBOM.
    await page.getByRole("tab", { name: /Qualification & Homologation/i }).click();
    await page.getByRole("button", { name: /Run IQ/i }).click();
    await expect(page.getByTestId("iq-breakdown")).toContainText(/SKIPPED_DEV_UNSIGNED/, {
      timeout: 30_000,
    });
    await expect(page.getByRole("button", { name: /Download IQ PDF/i })).toBeVisible();

    await page.getByRole("button", { name: /Run OQ/i }).click();
    await expect(page.getByTestId("oq-breakdown")).toBeVisible({ timeout: 60_000 });
    await expect(page.getByTestId("oq-check")).toHaveCount(45);
    await expect(page.getByRole("button", { name: /Download OQ PDF/i })).toBeVisible();

    await page.getByRole("button", { name: /Export & Verify SBOM/i }).click();
    await expect(page.getByTestId("sbom-verification")).toContainText(/SIGNATURE VALID/, {
      timeout: 30_000,
    });
    await expect(page.getByTestId("sbom-card")).toContainText(/CycloneDX 1\.6/);

    // 8. SSO Providers (OIDC) + IdP Group Mapping + Internal CA + Sign Out discovery check.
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

    // 9. Four-Eyes: the second person (QUALITY_APPROVER) reviews the lazy-loaded Wasm
    // comparator, re-authenticates with the compliance PIN, and signs the publication.
    await page.getByRole("button", { name: /^Session Token$/ }).click();
    await page.getByLabel("Bearer Session Token").fill(qaSessionToken);
    await page.getByRole("button", { name: /Sign In with Session Token/i }).click();
    await expect(page.getByText(/QUALITY_APPROVER@TENANT/)).toBeVisible();

    await page.getByRole("tab", { name: /Organization & RBAC/i }).click();
    await page.getByRole("button", { name: /Approve \(APPROVED_PROD\)/i }).click();
    await expect(page.getByTestId("four-eyes-comparator")).toBeVisible();
    await expect(page.getByTestId("comparator-pixel-count")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByLabel("Signature Meaning")).toHaveValue("APPROVED_FOR_PRODUCTION");

    const sign = page.getByRole("button", { name: /Signer & Publier PQC/i });
    await page.getByLabel("Regulatory Reason").fill("  too short ");
    await page.getByLabel("Step-up Credential").fill(QA_COMPLIANCE_PIN);
    await expect(sign).toBeDisabled();
    await page
      .getByLabel("Regulatory Reason")
      .fill("GS1 carton layout verified against the approved artwork");
    await sign.click();
    await expect(page.getByTestId("org-feedback-banner")).toContainText(
      /signed \(APPROVED_FOR_PRODUCTION\) and moved to APPROVED_PROD/i,
    );

    // Air-gap invariant: zero external network requests across the entire session.
    airgap.assertZeroExternalRequests();
  });
});
