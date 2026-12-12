import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { HubApiError, type HubApiClient } from "./api.js";
import { HubControlPlaneApp } from "./App.js";
import { placeholderRecordJson } from "./components/FourEyesReview.js";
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

    getTemplateCommitPayload: vi.fn().mockImplementation((commitId: string) =>
      Promise.resolve({
        commit: { id: commitId },
        ir_payload: JSON.stringify({ ...SAMPLE_LABEL_DOCUMENT, id: `doc-${commitId}` }),
      }),
    ),
    getTemplateDiff: vi.fn().mockResolvedValue({
      from_commit_id: "cmt-0",
      to_commit_id: "cmt-1",
      changes: [],
      changed_region: null,
    }),
    listFragments: vi.fn().mockResolvedValue([]),
    createFragment: vi.fn(),
    listFragmentCommits: vi.fn().mockResolvedValue([]),
    createFragmentCommit: vi.fn(),
    getFragmentCommitPayload: vi.fn().mockImplementation((commitId: string) =>
      Promise.resolve({
        commit: { id: commitId },
        ir_payload: JSON.stringify({
          ir_version: "1.0",
          id: `frag-${commitId}`,
          width_um: 40000,
          height_um: 10000,
          layers: [],
        }),
      }),
    ),
    transitionFragmentCommit: vi.fn().mockResolvedValue({}),
    attachTemplateFragmentDependency: vi.fn().mockResolvedValue(undefined),
    reauthLocal: vi.fn().mockResolvedValue({
      reauth_token: "reauth-token-1",
      reauth_method: "LOCAL_COMPLIANCE_PIN",
      expires_at_unix: 4102444800,
    }),
    setCompliancePin: vi.fn().mockResolvedValue(undefined),
    searchInspection: vi.fn().mockResolvedValue({ records: [] }),
    downloadInspectionDossier: vi.fn().mockResolvedValue(new Blob(["%PDF-1.7"], { type: "application/pdf" })),
    runInstallationQualification: vi.fn(),
    runOperationalQualification: vi.fn(),
    exportSbom: vi.fn(),
    verifySbom: vi.fn(),
    getLicense: vi.fn().mockResolvedValue({
      status: "community",
      enterprise_features_locked: true,
      edition: "community",
      license_id: null,
      tenant_id: null,
      max_sites: null,
      hardware_fingerprint: null,
      hardware_fingerprint_qr_svg: null,
      expires_at_unix_ms: null,
      grace_ends_at_unix_ms: null,
      expired_at_unix_ms: null,
      grace_reason: null,
      allows_new_site_enrollment: true,
      enrolled_sites: null,
      fountain: null,
    }),
    uploadZlic: vi.fn(),
    importDelegation: vi.fn(),
    submitFountainFrame: vi.fn(),
    resetFountain: vi.fn(),
    ...overrides,
  };
}

describe("License tab", () => {
  it("opens the fleet license panel from the shell tabs", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi();
    render(<HubControlPlaneApp apiClient={api} />);

    await user.click(await screen.findByRole("tab", { name: /^License$/i }));
    expect(await screen.findByTestId("hub-license-status")).toHaveTextContent(/community/i);
    expect(api.getLicense).toHaveBeenCalled();
  });
});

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

const QUALITY_APPROVER_ME = {
  user_id: "usr-qa",
  username: "qa-reviewer",
  is_break_glass: false,
  assignments: [{ role: "QUALITY_APPROVER", scope_type: "TENANT", scope_id: "ten-1" }],
} as const;

const FAKE_WASM = () => createFakeWasmClient();

describe("Four-Eyes placeholder ERP record", () => {
  it("binds every variable both revisions declare so ERP-bound layers render", () => {
    const after = JSON.stringify({
      ...SAMPLE_LABEL_DOCUMENT,
      variables: { ...SAMPLE_LABEL_DOCUMENT.variables, qty: { type: "int", min: 5 }, dlc: { type: "date" } },
    });
    const record = JSON.parse(
      placeholderRecordJson([JSON.stringify(SAMPLE_LABEL_DOCUMENT), after, "not json"], "2026-12-11"),
    ) as Record<string, unknown>;
    expect(record).toEqual({
      gtin: "03456789012340",
      lot: "LOT",
      ingredients: "INGREDIENTS",
      qty: 5,
      dlc: "2026-12-11",
    });
  });
});

describe("Four-Eyes review in hub-ui", () => {
  it("lets an RBAC manager provision a compliance PIN for step-up re-auth", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi();
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    const pin = await screen.findByLabelText("Compliance PIN");
    const submit = screen.getByRole("button", { name: /Set Compliance PIN/i });
    await user.type(pin, "1234567");
    expect(submit).toBeDisabled();
    await user.type(pin, "8");
    await user.click(submit);

    await waitFor(() => expect(api.setCompliancePin).toHaveBeenCalledWith(expect.any(String), "12345678"));
    expect(pin).toHaveValue("");
    expect(await screen.findByText(/Compliance PIN set for/i)).toBeInTheDocument();
  });

  it("signs a template approval with step-up re-auth, the enumerated meaning, and a valid reason", async () => {
    const user = userEvent.setup();
    const transitionTemplateCommit = vi.fn().mockResolvedValue({});
    const api = createMockHubApi({
      getMe: vi.fn().mockResolvedValue(QUALITY_APPROVER_ME),
      transitionTemplateCommit,
    });
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    await user.click(await screen.findByRole("button", { name: /Approve \(APPROVED_PROD\)/i }));

    expect(await screen.findByTestId("four-eyes-comparator")).toBeInTheDocument();
    expect(screen.getByTestId("four-eyes-sample-data-note")).toHaveTextContent(/generated sample values/i);
    expect(screen.getByLabelText("Signature Meaning")).toHaveValue("APPROVED_FOR_PRODUCTION");

    const sign = screen.getByRole("button", { name: /Signer & Publier PQC/i });
    await user.type(screen.getByLabelText("Regulatory Reason"), "   short   ");
    await user.type(screen.getByLabelText("Step-up Credential"), "123456");
    expect(sign).toBeDisabled();
    expect(screen.getByTestId("four-eyes-reason-hint")).toHaveTextContent("5/10");

    await user.clear(screen.getByLabelText("Regulatory Reason"));
    await user.type(screen.getByLabelText("Regulatory Reason"), "Allergen panel verified against spec");
    expect(sign).toBeEnabled();
    await user.click(sign);

    await waitFor(() => {
      expect(transitionTemplateCommit).toHaveBeenCalledWith(
        "cmt-1",
        "APPROVED_PROD",
        "Allergen panel verified against spec",
        { signatureMeaning: "APPROVED_FOR_PRODUCTION", reauthToken: "reauth-token-1" },
      );
    });
    expect(api.reauthLocal).toHaveBeenCalledWith({
      commitId: "cmt-1",
      targetKind: "TEMPLATE_COMMIT",
      targetState: "APPROVED_PROD",
      password: "123456",
    });
    expect(await screen.findByTestId("org-feedback-banner")).toHaveTextContent(/APPROVED_FOR_PRODUCTION/);
  });

  it("blocks signing when the selected meaning does not match the transition", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi({ getMe: vi.fn().mockResolvedValue(QUALITY_APPROVER_ME) });
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    await user.click(await screen.findByRole("button", { name: /Reject to DRAFT/i }));
    const meaning = await screen.findByLabelText("Signature Meaning");
    expect(meaning).toHaveValue("REJECTED_QA");
    await user.selectOptions(meaning, "APPROVED_FOR_PRODUCTION");
    await user.type(screen.getByLabelText("Regulatory Reason"), "Barcode quiet zone too narrow");
    await user.type(screen.getByLabelText("Step-up Credential"), "123456");

    expect(screen.getByTestId("four-eyes-meaning-error")).toHaveTextContent(/select REJECTED_QA/);
    expect(screen.getByRole("button", { name: /Signer & Publier PQC/i })).toBeDisabled();
  });

  it("denies self-approval with an actionable message before any step-up prompt", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi({
      getMe: vi.fn().mockResolvedValue({ ...QUALITY_APPROVER_ME, user_id: "usr-root" }),
    });
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    await user.click(await screen.findByRole("button", { name: /Approve \(APPROVED_PROD\)/i }));

    const banner = await screen.findByTestId("rbac-denial-banner");
    expect(banner).toHaveTextContent(/you authored this commit/i);
    expect(banner).toHaveTextContent(/second QUALITY_APPROVER/i);
    expect(screen.queryByTestId("four-eyes-signature-card")).not.toBeInTheDocument();
    expect(api.reauthLocal).not.toHaveBeenCalled();
  });

  it("explains a publication blocked by an unapproved Master Fragment", async () => {
    const user = userEvent.setup();
    const api = createMockHubApi({
      getMe: vi.fn().mockResolvedValue(QUALITY_APPROVER_ME),
      transitionTemplateCommit: vi
        .fn()
        .mockRejectedValue(new HubApiError(409, "transitive fragment commit frc-9 is not APPROVED_PROD")),
    });
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    await user.click(await screen.findByRole("button", { name: /Approve \(APPROVED_PROD\)/i }));
    await user.type(await screen.findByLabelText("Regulatory Reason"), "Label verified against spec");
    await user.type(screen.getByLabelText("Step-up Credential"), "123456");
    await user.click(screen.getByRole("button", { name: /Signer & Publier PQC/i }));

    const banner = await screen.findByTestId("org-feedback-banner");
    expect(banner).toHaveTextContent(/Master Fragment is not APPROVED_PROD/);
    expect(banner).toHaveTextContent(/frc-9/);
  });

  it("reviews and signs a Master Fragment commit through the fragment transition route", async () => {
    const user = userEvent.setup();
    const transitionFragmentCommit = vi.fn().mockResolvedValue({});
    const api = createMockHubApi({
      getMe: vi.fn().mockResolvedValue(QUALITY_APPROVER_ME),
      listFragments: vi.fn().mockResolvedValue([
        {
          id: "frg-1",
          tenant_id: "ten-1",
          slug: "allergens",
          name: "Allergen Block",
          active_commit_id: null,
          lifecycle_state: "QA_REVIEW",
          created_at: "2026-12-10T00:00:00Z",
          updated_at: "2026-12-10T00:00:00Z",
        },
      ]),
      listFragmentCommits: vi.fn().mockResolvedValue([
        {
          id: "frc-1",
          fragment_id: "frg-1",
          parent_commit_id: null,
          content_hash_hex: "d".repeat(128),
          lifecycle_state: "QA_REVIEW",
          author_id: "usr-designer",
          commit_message: "allergen v1",
          created_at: "2026-12-10T00:00:00Z",
        },
      ]),
      transitionFragmentCommit,
    });
    render(<HubControlPlaneApp apiClient={api} createWasmClient={FAKE_WASM} />);

    await user.click(await screen.findByRole("button", { name: /Review Fragment \(APPROVED_PROD\)/i }));
    expect(await screen.findByTestId("four-eyes-comparator")).toBeInTheDocument();
    await user.type(screen.getByLabelText("Regulatory Reason"), "Allergen wording approved by QA");
    await user.type(screen.getByLabelText("Step-up Credential"), "123456");
    await user.click(screen.getByRole("button", { name: /Signer & Publier PQC/i }));

    await waitFor(() => {
      expect(transitionFragmentCommit).toHaveBeenCalledWith(
        "frc-1",
        "APPROVED_PROD",
        "Allergen wording approved by QA",
        { signatureMeaning: "APPROVED_FOR_PRODUCTION", reauthToken: "reauth-token-1" },
      );
    });
    expect(api.reauthLocal).toHaveBeenCalledWith(
      expect.objectContaining({ commitId: "frc-1", targetKind: "FRAGMENT_COMMIT" }),
    );
  });
});

describe("Sanitary Inspection and Qualification tabs", () => {
  it("searches by lot and shows the label duplicate, verified approvals, and the dossier download", async () => {
    const user = userEvent.setup();
    const searchInspection = vi.fn().mockResolvedValue({
      records: [
        {
          entry_id: "ent-1",
          tenant_id: "ten-1",
          site_id: "site-1",
          line_id: null,
          edge_node_id: "edge-1",
          seq_no: 7,
          label_index: 0,
          event_type: "PRINT",
          occurred_at: "2026-12-10T08:00:00Z",
          lot_number: "LOT-42",
          sscc: "00376123450000000018",
          gtin: "03761234500005",
          template_commit_id: "cmt-1",
          label_duplicate: {
            source: "RENDERED_PREVIEW",
            content_type: "image/png",
            s3_object_key: "previews/ent-1.png",
            archive_status: "ARCHIVED",
            sha256_hex: "e".repeat(64),
            content_b64: "iVBORw0KGgo=",
          },
          ledger_anchor: { segment_id: "seg-1", entry_hash_hex: "f".repeat(128), seal_seq_no: 8 },
          approval_chain: [
            {
              approval_id: "apr-1",
              target_kind: "TEMPLATE_COMMIT",
              commit_id: "cmt-1",
              decision: "APPROVED_PROD",
              signature_meaning: "APPROVED_FOR_PRODUCTION",
              approver_id: "usr-qa",
              approver_role: "QUALITY_APPROVER",
              signed_at: "2026-12-09T08:00:00Z",
              key_id: "key-1",
              verified: true,
            },
          ],
        },
      ],
    });
    const api = createMockHubApi({ searchInspection });
    const createObjectURL = vi.fn().mockReturnValue("blob:dossier");
    const revokeObjectURL = vi.fn();
    Object.assign(URL, { createObjectURL, revokeObjectURL });
    render(<HubControlPlaneApp apiClient={api} />);

    await user.click(await screen.findByRole("tab", { name: /Sanitary Inspection/i }));
    await user.type(screen.getByLabelText("Inspection Query"), "LOT-42");
    await user.click(screen.getByRole("button", { name: /^Search$/i }));

    expect(searchInspection).toHaveBeenCalledWith("ten-1", { lot: "LOT-42" });
    expect(await screen.findByTestId("inspection-label-duplicate")).toBeInTheDocument();
    expect(screen.getByTestId("inspection-approval")).toHaveTextContent(/PQC VERIFIED/);
    expect(screen.getByTestId("inspection-approval")).toHaveTextContent(/APPROVED_FOR_PRODUCTION/);
    expect(screen.getByTestId("inspection-summary")).toHaveTextContent(/1 print record/);

    await user.click(screen.getByRole("button", { name: /Download PDF\/A-2b Dossier/i }));
    await waitFor(() => expect(api.downloadInspectionDossier).toHaveBeenCalledWith("ent-1"));
    expect(createObjectURL).toHaveBeenCalled();

    await user.selectOptions(screen.getByLabelText("Inspection Query Kind"), "sscc");
    await user.clear(screen.getByLabelText("Inspection Query"));
    await user.type(screen.getByLabelText("Inspection Query"), "00376123450000000018");
    await user.click(screen.getByRole("button", { name: /^Search$/i }));
    expect(searchInspection).toHaveBeenLastCalledWith("ten-1", { sscc: "00376123450000000018" });
  });

  it("loads the next inspection page with the cursor the Hub returned", async () => {
    const user = userEvent.setup();
    const record = (entryId: string) => ({
      entry_id: entryId,
      tenant_id: "ten-1",
      site_id: "site-1",
      line_id: null,
      edge_node_id: "edge-1",
      seq_no: 1,
      label_index: 0,
      event_type: "PRINT_COMPLETED",
      occurred_at: "2026-12-10T08:00:00Z",
      lot_number: "LOT-BULK",
      sscc: null,
      gtin: null,
      template_commit_id: null,
      label_duplicate: null,
      ledger_anchor: { segment_id: "seg-1", entry_hash_hex: "f".repeat(128), seal_seq_no: null },
      approval_chain: [],
    });
    const searchInspection = vi
      .fn()
      .mockResolvedValueOnce({ records: [record("ent-1")], next_cursor: "ent-1" })
      .mockResolvedValueOnce({ records: [record("ent-2")], next_cursor: null });
    const api = createMockHubApi({ searchInspection });
    render(<HubControlPlaneApp apiClient={api} />);

    await user.click(await screen.findByRole("tab", { name: /Sanitary Inspection/i }));
    await user.type(screen.getByLabelText("Inspection Query"), "LOT-BULK");
    await user.click(screen.getByRole("button", { name: /^Search$/i }));
    expect(await screen.findByTestId("inspection-summary")).toHaveTextContent(/more records match/);

    await user.click(screen.getByTestId("inspection-load-more"));
    expect(searchInspection).toHaveBeenLastCalledWith("ten-1", { lot: "LOT-BULK", cursor: "ent-1" });
    await waitFor(() => expect(screen.getAllByTestId("inspection-record")).toHaveLength(2));
    expect(screen.queryByTestId("inspection-load-more")).not.toBeInTheDocument();
  });

  it("runs IQ and OQ with status breakdowns, then exports and verifies the SBOM", async () => {
    const user = userEvent.setup();
    const report = {
      run_id: "run-1",
      key_id: "key-1",
      pdf_sha512: "1".repeat(128),
      pdf_base64: "JVBERi0xLjc=",
      signature_base64: "c2ln",
    };
    const api = createMockHubApi({
      runInstallationQualification: vi.fn().mockResolvedValue({
        qualification: {
          probes: [
            { id: "IQ-01", name: "Database schema", status: "PASS", detail: "ok" },
            { id: "IQ-02", name: "Release manifest", status: "SKIPPED_DEV_UNSIGNED", detail: "dev build" },
          ],
          passed: true,
          non_production: true,
          environment: "DEVELOPMENT",
        },
        report,
        duration_ms: 412,
      }),
      runOperationalQualification: vi.fn().mockResolvedValue({
        qualification: {
          checks: Array.from({ length: 45 }, (_, i) => ({
            id: `OQ-${String(i + 1).padStart(2, "0")}`,
            name: `Check ${i + 1}`,
            passed: true,
            detail: "ok",
          })),
          passed: true,
        },
        report: { ...report, run_id: "run-2" },
        duration_ms: 2300,
      }),
      exportSbom: vi.fn().mockResolvedValue({
        format: "CycloneDX",
        spec_version: "1.6",
        sbom_sha512: "2".repeat(128),
        sbom_base64: "e30=",
        envelope_base64: "e30=",
        verifying_key_base64: "a2V5",
      }),
      verifySbom: vi.fn().mockResolvedValue({
        checks: [{ kind: "ED25519", status: "VALID" }],
        valid: true,
      }),
    });
    Object.assign(URL, { createObjectURL: vi.fn().mockReturnValue("blob:r"), revokeObjectURL: vi.fn() });
    render(<HubControlPlaneApp apiClient={api} />);

    await user.click(await screen.findByRole("tab", { name: /Qualification & Homologation/i }));
    await user.click(screen.getByRole("button", { name: /Run IQ/i }));
    expect(await screen.findByTestId("iq-breakdown")).toHaveTextContent("SKIPPED_DEV_UNSIGNED: 1");
    expect(screen.getByTestId("iq-breakdown")).toHaveTextContent("PASS: 1");
    expect(screen.getByText("NON-PRODUCTION")).toBeInTheDocument();
    expect(api.runInstallationQualification).toHaveBeenCalledWith("ten-1");

    await user.click(screen.getByRole("button", { name: /Run OQ/i }));
    expect(await screen.findByTestId("oq-breakdown")).toHaveTextContent("PASS: 45");
    expect(screen.getAllByTestId("oq-check")).toHaveLength(45);
    await user.click(screen.getByRole("button", { name: /Download OQ PDF/i }));
    expect(URL.createObjectURL).toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /Export & Verify SBOM/i }));
    expect(await screen.findByTestId("sbom-verification")).toHaveTextContent("SIGNATURE VALID");
    expect(screen.getByText(/CycloneDX 1.6/)).toBeInTheDocument();
    expect(api.verifySbom).toHaveBeenCalledWith("e30=", "e30=");
  });
});
