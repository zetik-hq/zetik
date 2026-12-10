import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { HubApiError, type HubApiClient } from "./api.js";
import { HubControlPlaneApp } from "./App.js";
import { computeLeaseConsumptionPct } from "./components/SerialLeasesPanel.js";
import { isAuthorized } from "./rbac.js";

function createMockHubApi(overrides: Partial<HubApiClient> = {}): HubApiClient {
  let token: string | null = "test-session-token";
  return {
    getToken: () => token,
    setToken: (next) => {
      token = next;
    },
    getHealth: vi.fn().mockResolvedValue({ status: "ok", migrations: [1, 2, 3, 4, 5, 6, 7] }),
    getAuthDiscovery: vi.fn().mockResolvedValue({
      break_glass_bootstrapped: true,
      providers: [
        {
          id: "sso-oidc-1",
          tenant_id: "ten-1",
          slug: "okta-corp",
          display_name: "Corporate Okta",
          provider_type: "OIDC",
        },
        {
          id: "sso-ldap-1",
          tenant_id: "ten-1",
          slug: "ad-factory",
          display_name: "Factory Active Directory",
          provider_type: "LDAP",
        },
      ],
    }),
    getMe: vi.fn().mockResolvedValue({
      user_id: "usr-root",
      username: "root-admin",
      is_break_glass: true,
      assignments: [{ role: "SUPER_ADMIN", scope_type: "GLOBAL", scope_id: "*" }],
    }),
    bootstrapBreakGlass: vi.fn().mockResolvedValue({
      id: "usr-root",
      username: "root-admin",
      display_name: "Break-Glass Administrator",
      email: null,
      is_break_glass: true,
      disabled: false,
      created_at: "2026-12-10T00:00:00Z",
      updated_at: "2026-12-10T00:00:00Z",
    }),
    loginBreakGlass: vi.fn().mockResolvedValue({
      token: "fresh-token",
      user_id: "usr-root",
      is_break_glass: true,
      expires_at: "2026-12-11T00:00:00Z",
    }),
    logout: vi.fn().mockResolvedValue(undefined),
    beginOidcAuthorize: vi.fn().mockResolvedValue({
      authorization_url: "https://idp.internal/authorize?state=st1",
      state: "st1",
      nonce: "n1",
      code_challenge: "cc1",
    }),
    completeOidcCallback: vi.fn(),
    beginSamlAuthorize: vi.fn(),
    completeSamlAcs: vi.fn(),
    loginLdap: vi.fn(),

    listTenants: vi.fn().mockResolvedValue([
      {
        id: "ten-1",
        slug: "acme-pharma",
        name: "Acme Pharma",
        status: "ACTIVE",
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createTenant: vi.fn(),
    listSites: vi.fn().mockResolvedValue([
      {
        id: "site-1",
        tenant_id: "ten-1",
        slug: "lyon-plant",
        name: "Lyon Plant",
        timezone: "Europe/Paris",
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createSite: vi.fn(),
    listLines: vi.fn().mockResolvedValue([
      {
        id: "line-1",
        tenant_id: "ten-1",
        site_id: "site-1",
        slug: "pack-01",
        name: "Packaging Line 01",
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createLine: vi.fn(),
    listEdgeNodes: vi.fn().mockResolvedValue([
      {
        id: "edge-1",
        tenant_id: "ten-1",
        site_id: "site-1",
        line_id: "line-1",
        hostname: "edge-lyon-01",
        display_name: "Lyon Edge 01",
        status: "ACTIVE",
        cert_fingerprint_sha256: "abcdef0123456789abcdef0123456789",
        last_seen_at: "2026-12-10T10:00:00Z",
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    listSiteEdgeSyncStatus: vi.fn().mockResolvedValue([
      {
        edge_node_id: "edge-1",
        last_template_cursor: 4,
        last_lease_cursor: 2,
        last_ledger_seq_no: 42,
        cnsa_mode: false,
        last_heartbeat_at: "2026-12-10T10:00:00Z",
        updated_at: "2026-12-10T10:00:00Z",
        raft_role: "RAFT_LEADER",
        raft_term: 3,
        raft_leader_id: 1,
        raft_voter_count: 3,
        queued_jobs: 0,
        active_lease_count: 2,
      },
    ]),
    createEdgeNode: vi.fn(),
    listPrinterPools: vi.fn().mockResolvedValue([]),

    listUsers: vi.fn().mockResolvedValue([
      {
        id: "usr-root",
        username: "root-admin",
        display_name: "Break-Glass Administrator",
        email: null,
        is_break_glass: true,
        disabled: false,
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createUser: vi.fn(),
    issueUserSession: vi.fn(),
    listRbacAssignments: vi.fn().mockResolvedValue([
      {
        id: "rbac-1",
        user_id: "usr-root",
        role: "SUPER_ADMIN",
        scope_type: "GLOBAL",
        scope_id: "*",
        granted_by: "usr-root",
        created_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createRbacAssignment: vi.fn(),
    deleteRbacAssignment: vi.fn(),

    listTemplates: vi.fn().mockResolvedValue([
      {
        id: "tpl-1",
        tenant_id: "ten-1",
        site_id: "site-1",
        line_id: null,
        slug: "gs1-carton",
        name: "GS1 Carton Label",
        description: "",
        active_commit_id: null,
        lifecycle_state: "QA_REVIEW",
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createTemplate: vi.fn(),
    listTemplateCommits: vi.fn().mockResolvedValue([
      {
        id: "cmt-1",
        template_id: "tpl-1",
        parent_commit_id: null,
        content_hash_hex: "a".repeat(128),
        lifecycle_state: "QA_REVIEW",
        author_id: "usr-root",
        commit_message: "v1 for QA",
        created_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createTemplateCommit: vi.fn(),
    transitionTemplateCommit: vi
      .fn()
      .mockRejectedValue(
        new HubApiError(
          403,
          "principal `root-admin` lacks permission `ApproveTemplate` on requested scope",
        ),
      ),

    getHubCa: vi.fn().mockResolvedValue({
      id: "ca-1",
      common_name: "Zetik Hub Internal CA",
      algorithm: "Ed25519",
      ca_cert_pem: "-----BEGIN CERTIFICATE-----\nTEST\n-----END CERTIFICATE-----",
      ca_fingerprint_sha256: "1234567890abcdef1234567890abcdef",
      created_at: "2026-12-10T00:00:00Z",
    }),
    mintEnrollmentToken: vi.fn().mockResolvedValue({
      id: "tok-1",
      token: "ztk_enroll_demo_single_use_token",
      tenant_id: "ten-1",
      site_id: "site-1",
      line_id: null,
      expires_at: "2026-12-10T11:00:00Z",
      created_at: "2026-12-10T10:00:00Z",
    }),
    listRevokedNodes: vi.fn().mockResolvedValue([]),
    revokeEdgeNode: vi.fn().mockResolvedValue({
      edge_node_id: "edge-1",
      reason: "Compromised appliance — rotated out",
      revoked_by: "usr-root",
      revoked_at: "2026-12-10T10:05:00Z",
    }),
    listByoCaAnchors: vi.fn().mockResolvedValue([]),
    addByoCaAnchor: vi.fn(),
    deleteByoCaAnchor: vi.fn(),

    listSerialPools: vi.fn().mockResolvedValue([
      {
        id: "pool-1",
        tenant_id: "ten-1",
        site_id: "site-1",
        name: "EU-SSCC-Pallets",
        scheme: "SSCC_18",
        prefix: "03456789",
        min_value: 1,
        next_value: 96001,
        max_value: 100000,
        step: 1,
        default_slice_size: 1000,
        watermark_pct: 70,
        low_watermark: 5000,
        created_at: "2026-12-10T00:00:00Z",
        updated_at: "2026-12-10T00:00:00Z",
      },
    ]),
    createSerialPool: vi.fn(),
    listSerialLeases: vi.fn().mockResolvedValue([
      {
        id: "lease-1",
        pool_id: "pool-1",
        edge_node_id: "edge-1",
        range_start: 1,
        range_end: 1000,
        cursor: 801,
        consumed_count: 800,
        leased_at: "2026-12-10T00:00:00Z",
        expires_at: "2027-01-09T00:00:00Z",
        status: "ACTIVE",
        closed_at: null,
        close_reason: null,
      },
    ]),
    allocateSerialLease: vi.fn(),
    closeSerialLease: vi.fn(),

    listAuditLedger: vi.fn().mockResolvedValue([]),
    listS3Outbox: vi.fn().mockResolvedValue([]),
    listEdgeLedgerSegments: vi.fn().mockResolvedValue([
      {
        id: "seg-1",
        edge_node_id: "edge-1",
        tenant_id: "ten-1",
        site_id: "site-1",
        line_id: "line-1",
        first_seq_no: 1,
        last_seq_no: 42,
        entry_count: 42,
        sealed_count: 2,
        segment_sha256_hex: "b".repeat(64),
        compressed_bytes_len: 1024,
        decompressed_bytes_len: 4096,
        s3_object_key: "worm/edge-1/seg-1.zst",
        outbox_status: "ARCHIVED",
        retention_mode: "COMPLIANCE",
        retain_until: "2036-12-10T00:00:00Z",
        ingested_at: "2026-12-10T10:00:00Z",
      },
    ]),
    listEdgeLedgerEntries: vi.fn().mockResolvedValue([]),
    verifyEdgeLedger: vi.fn().mockResolvedValue({
      edge_node_id: "edge-1",
      valid: true,
      total_entries: 42,
      sealed_entries: 2,
      last_seq_no: 42,
      last_entry_hash_hex: "c".repeat(128),
      last_sealed_seq_no: 40,
      verified_at: "2026-12-10T10:05:00Z",
    }),

    listSsoProviders: vi.fn().mockResolvedValue([]),
    createSsoProvider: vi.fn(),
    deleteSsoProvider: vi.fn(),
    listIdpGroupMappings: vi.fn().mockResolvedValue([]),
    createIdpGroupMapping: vi.fn(),
    deleteIdpGroupMapping: vi.fn(),
    ...overrides,
  };
}

describe("hub-ui RBAC and watermark helpers", () => {
  it("enforces strict QUALITY_APPROVER separation on ApproveTemplate", () => {
    expect(
      isAuthorized(
        [{ role: "SUPER_ADMIN", scope_type: "GLOBAL", scope_id: "*" }],
        "ApproveTemplate",
        { tenantId: "ten-1" },
      ),
    ).toBe(false);

    expect(
      isAuthorized(
        [{ role: "QUALITY_APPROVER", scope_type: "SITE", scope_id: "site-1" }],
        "ApproveTemplate",
        { tenantId: "ten-1", siteId: "site-1", lineId: "line-1" },
      ),
    ).toBe(true);

    expect(
      isAuthorized(
        [{ role: "QUALITY_APPROVER", scope_type: "SITE", scope_id: "site-2" }],
        "ApproveTemplate",
        { tenantId: "ten-1", siteId: "site-1" },
      ),
    ).toBe(false);
  });

  it("computes Range Lease consumption percentage accurately", () => {
    expect(
      computeLeaseConsumptionPct({
        id: "l1",
        pool_id: "p1",
        edge_node_id: "e1",
        range_start: 1,
        range_end: 1000,
        cursor: 751,
        consumed_count: 750,
        leased_at: "",
        expires_at: "",
        status: "ACTIVE",
        closed_at: null,
        close_reason: null,
      }),
    ).toBe(75);
  });
});

describe("HubControlPlaneApp", () => {
  it("renders authentication screen with break-glass and configured SSO providers when signed out", async () => {
    const api = createMockHubApi();
    api.setToken(null);
    render(<HubControlPlaneApp apiClient={api} />);

    expect(await screen.findByText(/Zetik Hub — Multi-Site Control Plane/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Start OIDC PKCE Flow/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Sign In \(Audited Break-Glass\)/i })).toBeInTheDocument();
  });

  it("displays actionable RBAC feedback when non-QUALITY_APPROVER attempts approval and exposes Four-Eyes slot", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi();
    render(<HubControlPlaneApp apiClient={api} />);

    expect(await screen.findByTestId("four-eyes-comparator-slot")).toBeInTheDocument();

    const approveBtn = await screen.findByRole("button", {
      name: /Approve \(APPROVED_PROD\)/i,
    });
    await user.click(approveBtn);

    const banner = await screen.findByTestId("rbac-denial-banner");
    expect(banner.textContent).toMatch(/only a QUALITY_APPROVER/i);
    expect(banner.textContent).toMatch(/ApproveTemplate/i);
  });

  it("navigates across Fleet, Serial Leases, Ledger Verification, and SSO/PKI tabs", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi();
    render(<HubControlPlaneApp apiClient={api} />);

    // Edge Fleet tab: mint token & view real sync cursors + Raft leadership health
    await user.click(await screen.findByRole("tab", { name: /Edge Fleet & HA/i }));
    expect(await screen.findByText(/tpl #4 · lease #2 · ledger #42/i)).toBeInTheDocument();
    expect(screen.getByText(/RAFT_LEADER/)).toBeInTheDocument();
    expect(screen.getByText(/term 3 · leader #1 · 3 voters/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Mint Enrollment Token/i }));
    expect(await screen.findByTestId("minted-enrollment-token")).toHaveTextContent(
      "ztk_enroll_demo_single_use_token",
    );

    // Serial Pools & Leases tab: low-buffer and pre-fetch alerts
    await user.click(screen.getByRole("tab", { name: /Serial Pools & Leases/i }));
    expect(await screen.findByText(/LOW BUFFER/i)).toBeInTheDocument();
    expect(screen.getByText(/PRE-FETCH ALERT/i)).toBeInTheDocument();

    // Print Ledger & WORM tab: one-click verify
    await user.click(screen.getByRole("tab", { name: /Print Ledger & WORM/i }));
    await user.click(
      await screen.findByRole("button", { name: /Verify SHA-512 Chain & PQC Seals/i }),
    );
    await waitFor(() => {
      expect(screen.getByTestId("ledger-verification-report")).toHaveTextContent(
        /Cryptographic Verification PASSED \(42 entries, 2 Ed25519\+ML-DSA-65 seals\)/i,
      );
    });

    // SSO & Trust Anchors tab: OIDC/SAML/LDAP selector & Hub CA
    await user.click(screen.getByRole("tab", { name: /SSO & Trust Anchors/i }));
    expect(await screen.findByText(/INTERNAL CA: Ed25519/i)).toBeInTheDocument();
  });
});
