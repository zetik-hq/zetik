import type {
  ApprovalTargetKind,
  CommitPayloadResponse,
  ComplianceDiffResponse,
  FragmentCommitRecord,
  FragmentRecord,
  InspectionSearchQuery,
  InspectionSearchResponse,
  InstallationQualificationRecord,
  OperationalQualificationRecord,
  QualificationRun,
  ReauthTokenResponse,
  SbomExportResponse,
  SbomVerificationResponse,
  SignatureMeaning,
  AuditLedgerEntry,
  AuthMeResponse,
  AuthSessionToken,
  ByoCaAnchorRecord,
  CloseLeaseDisposition,
  EdgeLedgerEntryRecord,
  EdgeLedgerSegmentRecord,
  EdgeLedgerVerificationReport,
  EdgeNodeRecord,
  EdgeSyncCursorRecord,
  HealthResponse,
  HubCaInfo,
  IdpGroupMappingRecord,
  IssuedEnrollmentToken,
  LdapProviderConfig,
  LifecycleState,
  LineRecord,
  OidcAuthorizeResponse,
  OidcProviderConfig,
  OutboxStatus,
  PrinterPoolRecord,
  PublicAuthDiscoveryResponse,
  RbacAssignmentRecord,
  RevokedNodeRecord,
  Role,
  S3ArchiveOutboxRecord,
  Saml2ProviderConfig,
  SamlAuthnInitResponse,
  ScopeType,
  SerialLeaseRecord,
  SerialLeaseStatus,
  SerialPoolRecord,
  SerialScheme,
  SiteRecord,
  SsoLoginResponse,
  SsoProviderRecord,
  SsoProviderType,
  TemplateCommitRecord,
  TemplateRecord,
  TenantRecord,
  UserRecord,
  HubDelegationResponse,
  HubFountainFrameResponse,
  HubLicenseView,
} from "./types.js";

export class HubApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "HubApiError";
    this.status = status;
  }
}

/** Signature manifest fields of a Four-Eyes governed lifecycle transition. */
export interface GovernedSignature {
  signatureMeaning: SignatureMeaning;
  reauthToken: string;
}

/** Step-up re-authentication bound to one commit and target state. */
export interface LocalReauthInput {
  commitId: string;
  targetKind: ApprovalTargetKind;
  targetState: LifecycleState;
  password: string;
}

export interface CreateSsoProviderInput {
  slug: string;
  display_name: string;
  provider_type: SsoProviderType;
  enabled?: boolean | undefined;
  client_secret?: string | undefined;
  oidc?: OidcProviderConfig | undefined;
  saml2?: Saml2ProviderConfig | undefined;
  ldap?: LdapProviderConfig | undefined;
}

export interface CreateSerialPoolInput {
  site_id?: string | null | undefined;
  name: string;
  scheme: SerialScheme;
  prefix?: string | undefined;
  min_value?: number | undefined;
  max_value: number;
  step?: number | undefined;
  default_slice_size?: number | undefined;
  watermark_pct?: number | undefined;
  low_watermark?: number | undefined;
}

export interface HubApiClient {
  getToken: () => string | null;
  setToken: (token: string | null) => void;
  getHealth: () => Promise<HealthResponse>;
  getAuthDiscovery: () => Promise<PublicAuthDiscoveryResponse>;
  getMe: () => Promise<AuthMeResponse>;
  bootstrapBreakGlass: (username: string, password: string) => Promise<UserRecord>;
  loginBreakGlass: (username: string, password: string) => Promise<AuthSessionToken>;
  logout: () => Promise<void>;
  beginOidcAuthorize: (providerId: string, redirectUri?: string) => Promise<OidcAuthorizeResponse>;
  completeOidcCallback: (
    providerId: string,
    code: string,
    state: string,
  ) => Promise<SsoLoginResponse>;
  beginSamlAuthorize: (providerId: string, relayState?: string) => Promise<SamlAuthnInitResponse>;
  completeSamlAcs: (
    providerId: string,
    samlResponseB64: string,
    relayState?: string,
  ) => Promise<SsoLoginResponse>;
  loginLdap: (
    providerId: string,
    username: string,
    password: string,
  ) => Promise<SsoLoginResponse>;

  // Organization hierarchy
  listTenants: () => Promise<TenantRecord[]>;
  createTenant: (slug: string, name: string) => Promise<TenantRecord>;
  listSites: (tenantId: string) => Promise<SiteRecord[]>;
  createSite: (tenantId: string, slug: string, name: string, timezone?: string) => Promise<SiteRecord>;
  listLines: (siteId: string) => Promise<LineRecord[]>;
  createLine: (siteId: string, slug: string, name: string) => Promise<LineRecord>;
  listEdgeNodes: (siteId: string) => Promise<EdgeNodeRecord[]>;
  listSiteEdgeSyncStatus: (siteId: string) => Promise<EdgeSyncCursorRecord[]>;
  createEdgeNode: (
    siteId: string,
    hostname: string,
    displayName: string,
    lineId?: string | null,
  ) => Promise<EdgeNodeRecord>;
  listPrinterPools: (siteId: string) => Promise<PrinterPoolRecord[]>;

  // Users & RBAC
  listUsers: () => Promise<UserRecord[]>;
  createUser: (username: string, displayName: string, email?: string) => Promise<UserRecord>;
  issueUserSession: (userId: string) => Promise<AuthSessionToken>;
  listRbacAssignments: (userId?: string) => Promise<RbacAssignmentRecord[]>;
  createRbacAssignment: (
    userId: string,
    role: Role,
    scopeType: ScopeType,
    scopeId: string,
  ) => Promise<RbacAssignmentRecord>;
  deleteRbacAssignment: (id: string) => Promise<void>;

  // Templates & lifecycle approval
  listTemplates: (tenantId: string) => Promise<TemplateRecord[]>;
  createTemplate: (
    tenantId: string,
    slug: string,
    name: string,
    siteId?: string | null,
    lineId?: string | null,
    description?: string,
  ) => Promise<TemplateRecord>;
  listTemplateCommits: (templateId: string) => Promise<TemplateCommitRecord[]>;
  createTemplateCommit: (
    templateId: string,
    irPayload: string,
    commitMessage?: string,
  ) => Promise<TemplateCommitRecord>;
  transitionTemplateCommit: (
    commitId: string,
    targetState: LifecycleState,
    reason?: string,
    signature?: GovernedSignature,
  ) => Promise<TemplateCommitRecord>;
  getTemplateCommitPayload: (
    commitId: string,
  ) => Promise<CommitPayloadResponse<TemplateCommitRecord>>;
  getTemplateDiff: (
    templateId: string,
    fromCommitId: string,
    toCommitId: string,
  ) => Promise<ComplianceDiffResponse>;

  // Master Fragments
  listFragments: (tenantId: string) => Promise<FragmentRecord[]>;
  createFragment: (tenantId: string, slug: string, name: string) => Promise<FragmentRecord>;
  listFragmentCommits: (fragmentId: string) => Promise<FragmentCommitRecord[]>;
  createFragmentCommit: (
    fragmentId: string,
    irPayload: string,
    commitMessage?: string,
  ) => Promise<FragmentCommitRecord>;
  getFragmentCommitPayload: (
    commitId: string,
  ) => Promise<CommitPayloadResponse<FragmentCommitRecord>>;
  transitionFragmentCommit: (
    commitId: string,
    targetState: LifecycleState,
    reason?: string,
    signature?: GovernedSignature,
  ) => Promise<FragmentCommitRecord>;
  attachTemplateFragmentDependency: (
    templateCommitId: string,
    fragmentCommitId: string,
    alias: string,
  ) => Promise<void>;

  // Four-Eyes step-up re-authentication
  reauthLocal: (input: LocalReauthInput) => Promise<ReauthTokenResponse>;
  setCompliancePin: (userId: string, pin: string) => Promise<void>;

  // Sanitary Inspection
  searchInspection: (
    tenantId: string,
    query: InspectionSearchQuery,
  ) => Promise<InspectionSearchResponse>;
  downloadInspectionDossier: (entryId: string) => Promise<Blob>;

  // Qualification & Homologation
  runInstallationQualification: (
    tenantId: string,
  ) => Promise<QualificationRun<InstallationQualificationRecord>>;
  runOperationalQualification: (
    tenantId: string,
  ) => Promise<QualificationRun<OperationalQualificationRecord>>;
  exportSbom: () => Promise<SbomExportResponse>;
  verifySbom: (sbomBase64: string, envelopeBase64: string) => Promise<SbomVerificationResponse>;

  // PKI, Enrollment & Revocation
  getHubCa: () => Promise<HubCaInfo>;
  mintEnrollmentToken: (
    tenantId: string,
    siteId: string,
    lineId?: string | null,
    ttlSecs?: number,
  ) => Promise<IssuedEnrollmentToken>;
  listRevokedNodes: () => Promise<RevokedNodeRecord[]>;
  revokeEdgeNode: (edgeNodeId: string, reason: string) => Promise<RevokedNodeRecord>;
  listByoCaAnchors: () => Promise<ByoCaAnchorRecord[]>;
  addByoCaAnchor: (name: string, certPem: string) => Promise<ByoCaAnchorRecord>;
  deleteByoCaAnchor: (id: string) => Promise<void>;

  // Serial Pools & Range Leases
  listSerialPools: (tenantId: string) => Promise<SerialPoolRecord[]>;
  createSerialPool: (tenantId: string, input: CreateSerialPoolInput) => Promise<SerialPoolRecord>;
  listSerialLeases: (
    poolId: string,
    status?: SerialLeaseStatus,
  ) => Promise<SerialLeaseRecord[]>;
  allocateSerialLease: (
    poolId: string,
    edgeNodeId: string,
    sliceSize?: number,
  ) => Promise<SerialLeaseRecord>;
  closeSerialLease: (
    leaseId: string,
    disposition: CloseLeaseDisposition,
    finalCursor?: number,
    reason?: string,
  ) => Promise<SerialLeaseRecord>;

  // Consolidated Ledger & WORM Outbox
  listAuditLedger: (limit?: number) => Promise<AuditLedgerEntry[]>;
  listS3Outbox: (params?: {
    status?: OutboxStatus | undefined;
    tenantId?: string | undefined;
    limit?: number | undefined;
  }) => Promise<S3ArchiveOutboxRecord[]>;
  listEdgeLedgerSegments: (edgeNodeId: string, limit?: number) => Promise<EdgeLedgerSegmentRecord[]>;
  listEdgeLedgerEntries: (
    edgeNodeId: string,
    fromSeq?: number,
    limit?: number,
  ) => Promise<EdgeLedgerEntryRecord[]>;
  verifyEdgeLedger: (edgeNodeId: string) => Promise<EdgeLedgerVerificationReport>;

  // SSO Providers & Group Mappings
  listSsoProviders: (tenantId: string) => Promise<SsoProviderRecord[]>;
  createSsoProvider: (
    tenantId: string,
    input: CreateSsoProviderInput,
  ) => Promise<SsoProviderRecord>;
  deleteSsoProvider: (id: string) => Promise<void>;
  listIdpGroupMappings: (providerId: string) => Promise<IdpGroupMappingRecord[]>;
  createIdpGroupMapping: (
    providerId: string,
    idpGroup: string,
    role: Role,
    scopeType: ScopeType,
    scopeId: string,
  ) => Promise<IdpGroupMappingRecord>;
  deleteIdpGroupMapping: (id: string) => Promise<void>;

  // .zlic license runtime (Air-Gap)
  getLicense: () => Promise<HubLicenseView>;
  uploadZlic: (file: Blob) => Promise<HubLicenseView>;
  importDelegation: (file: Blob) => Promise<HubDelegationResponse>;
  submitFountainFrame: (frame: string) => Promise<HubFountainFrameResponse>;
  resetFountain: () => Promise<void>;
}

const SESSION_STORAGE_KEY = "zetik_hub_bearer_token";

function readStoredToken(): string | null {
  try {
    return window.sessionStorage.getItem(SESSION_STORAGE_KEY);
  } catch {
    return null;
  }
}

function writeStoredToken(token: string | null): void {
  try {
    if (token) {
      window.sessionStorage.setItem(SESSION_STORAGE_KEY, token);
    } else {
      window.sessionStorage.removeItem(SESSION_STORAGE_KEY);
    }
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

export function createHubApiClient(baseUrl = ""): HubApiClient {
  let activeToken: string | null = readStoredToken();

  async function request<T>(
    path: string,
    options: {
      method?: string;
      body?: unknown;
      auth?: boolean;
      /** Non-2xx statuses whose JSON body is a regular result, such as a 422 verification report. */
      acceptStatuses?: readonly number[];
      /** Raw request body sent as-is (file upload, text frame) instead of JSON. */
      rawBody?: { data: Blob | string; contentType: string };
    } = {},
  ): Promise<T> {
    const headers: Record<string, string> = {};
    if (options.rawBody !== undefined) {
      headers["Content-Type"] = options.rawBody.contentType;
    } else if (options.body !== undefined) {
      headers["Content-Type"] = "application/json";
    }
    if (options.auth !== false && activeToken) {
      headers["Authorization"] = `Bearer ${activeToken}`;
    }

    const init: RequestInit = {
      method: options.method ?? "GET",
      headers,
    };
    if (options.rawBody !== undefined) {
      init.body = options.rawBody.data;
    } else if (options.body !== undefined) {
      init.body = JSON.stringify(options.body);
    }
    const response = await fetch(`${baseUrl}${path}`, init);

    if (response.status === 204) {
      return undefined as T;
    }

    const rawText = await response.text();
    let parsed: unknown = null;
    if (rawText.length > 0) {
      try {
        parsed = JSON.parse(rawText);
      } catch {
        parsed = rawText;
      }
    }

    if (!response.ok && !options.acceptStatuses?.includes(response.status)) {
      const msg =
        typeof parsed === "object" &&
        parsed !== null &&
        "error" in parsed &&
        typeof (parsed as { error: unknown }).error === "string"
          ? (parsed as { error: string }).error
          : typeof parsed === "string" && parsed.length > 0
            ? parsed
            : `HTTP ${response.status}`;
      throw new HubApiError(response.status, msg);
    }

    return parsed as T;
  }

  async function requestVoid(
    path: string,
    options: {
      method?: string;
      body?: unknown;
      auth?: boolean;
    } = {},
  ): Promise<void> {
    await request<unknown>(path, options);
  }

  async function requestBlob(path: string): Promise<Blob> {
    const headers: Record<string, string> = {};
    if (activeToken) {
      headers["Authorization"] = `Bearer ${activeToken}`;
    }
    const response = await fetch(`${baseUrl}${path}`, { method: "GET", headers });
    if (!response.ok) {
      const text = await response.text();
      let msg = text || `HTTP ${response.status}`;
      try {
        const parsed = JSON.parse(text) as { error?: unknown };
        if (typeof parsed.error === "string") msg = parsed.error;
      } catch {
        // Keep the raw text.
      }
      throw new HubApiError(response.status, msg);
    }
    return response.blob();
  }

  function transitionBody(
    targetState: LifecycleState,
    reason: string | undefined,
    signature: GovernedSignature | undefined,
  ) {
    return {
      target_state: targetState,
      reason: reason || undefined,
      signature_meaning: signature?.signatureMeaning,
      reauth_token: signature?.reauthToken,
    };
  }

  return {
    getToken: () => activeToken,
    setToken: (token) => {
      activeToken = token;
      writeStoredToken(token);
    },
    getHealth: () => request<HealthResponse>("/healthz", { auth: false }),
    getAuthDiscovery: () =>
      request<PublicAuthDiscoveryResponse>("/api/v1/auth/providers", { auth: false }),
    getMe: () => request<AuthMeResponse>("/api/v1/auth/me"),
    bootstrapBreakGlass: (username, password) =>
      request<UserRecord>("/api/v1/auth/break-glass/bootstrap", {
        method: "POST",
        auth: false,
        body: { username, password },
      }),
    loginBreakGlass: (username, password) =>
      request<AuthSessionToken>("/api/v1/auth/break-glass/login", {
        method: "POST",
        auth: false,
        body: { username, password },
      }),
    logout: () => requestVoid("/api/v1/auth/logout", { method: "POST" }),
    beginOidcAuthorize: (providerId, redirectUri) =>
      request<OidcAuthorizeResponse>(
        `/api/v1/auth/sso/oidc/${encodeURIComponent(providerId)}/authorize`,
        {
          method: "POST",
          auth: false,
          body: redirectUri ? { redirect_uri: redirectUri } : {},
        },
      ),
    completeOidcCallback: (providerId, code, state) =>
      request<SsoLoginResponse>(
        `/api/v1/auth/sso/oidc/${encodeURIComponent(providerId)}/callback`,
        {
          method: "POST",
          auth: false,
          body: { code, state },
        },
      ),
    beginSamlAuthorize: (providerId, relayState) =>
      request<SamlAuthnInitResponse>(
        `/api/v1/auth/sso/saml/${encodeURIComponent(providerId)}/authorize`,
        {
          method: "POST",
          auth: false,
          body: relayState ? { relay_state: relayState } : {},
        },
      ),
    completeSamlAcs: (providerId, samlResponseB64, relayState) =>
      request<SsoLoginResponse>(
        `/api/v1/auth/sso/saml/${encodeURIComponent(providerId)}/acs`,
        {
          method: "POST",
          auth: false,
          body: {
            saml_response_b64: samlResponseB64,
            relay_state: relayState ?? null,
          },
        },
      ),
    loginLdap: (providerId, username, password) =>
      request<SsoLoginResponse>(
        `/api/v1/auth/sso/ldap/${encodeURIComponent(providerId)}/login`,
        {
          method: "POST",
          auth: false,
          body: { username, password },
        },
      ),

    listTenants: () => request<TenantRecord[]>("/api/v1/tenants"),
    createTenant: (slug, name) =>
      request<TenantRecord>("/api/v1/tenants", {
        method: "POST",
        body: { slug, name },
      }),
    listSites: (tenantId) =>
      request<SiteRecord[]>(`/api/v1/tenants/${encodeURIComponent(tenantId)}/sites`),
    createSite: (tenantId, slug, name, timezone) =>
      request<SiteRecord>(`/api/v1/tenants/${encodeURIComponent(tenantId)}/sites`, {
        method: "POST",
        body: { slug, name, timezone: timezone || undefined },
      }),
    listLines: (siteId) =>
      request<LineRecord[]>(`/api/v1/sites/${encodeURIComponent(siteId)}/lines`),
    createLine: (siteId, slug, name) =>
      request<LineRecord>(`/api/v1/sites/${encodeURIComponent(siteId)}/lines`, {
        method: "POST",
        body: { slug, name },
      }),
    listEdgeNodes: (siteId) =>
      request<EdgeNodeRecord[]>(`/api/v1/sites/${encodeURIComponent(siteId)}/edge-nodes`),
    listSiteEdgeSyncStatus: (siteId) =>
      request<EdgeSyncCursorRecord[]>(
        `/api/v1/sites/${encodeURIComponent(siteId)}/edge-sync-status`,
      ),
    createEdgeNode: (siteId, hostname, displayName, lineId) =>
      request<EdgeNodeRecord>(`/api/v1/sites/${encodeURIComponent(siteId)}/edge-nodes`, {
        method: "POST",
        body: { hostname, display_name: displayName, line_id: lineId ?? null },
      }),
    listPrinterPools: (siteId) =>
      request<PrinterPoolRecord[]>(
        `/api/v1/sites/${encodeURIComponent(siteId)}/printer-pools`,
      ),

    listUsers: () => request<UserRecord[]>("/api/v1/users"),
    createUser: (username, displayName, email) =>
      request<UserRecord>("/api/v1/users", {
        method: "POST",
        body: { username, display_name: displayName, email: email || null },
      }),
    issueUserSession: (userId) =>
      request<AuthSessionToken>(`/api/v1/users/${encodeURIComponent(userId)}/sessions`, {
        method: "POST",
      }),
    listRbacAssignments: (userId) => {
      const qs = userId ? `?user_id=${encodeURIComponent(userId)}` : "";
      return request<RbacAssignmentRecord[]>(`/api/v1/rbac/assignments${qs}`);
    },
    createRbacAssignment: (userId, role, scopeType, scopeId) =>
      request<RbacAssignmentRecord>("/api/v1/rbac/assignments", {
        method: "POST",
        body: {
          user_id: userId,
          role,
          scope_type: scopeType,
          scope_id: scopeId,
        },
      }),
    deleteRbacAssignment: (id) =>
      requestVoid(`/api/v1/rbac/assignments/${encodeURIComponent(id)}`, {
        method: "DELETE",
      }),

    listTemplates: (tenantId) =>
      request<TemplateRecord[]>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/templates`,
      ),
    createTemplate: (tenantId, slug, name, siteId, lineId, description) =>
      request<TemplateRecord>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/templates`,
        {
          method: "POST",
          body: {
            slug,
            name,
            site_id: siteId ?? null,
            line_id: lineId ?? null,
            description: description || undefined,
          },
        },
      ),
    listTemplateCommits: (templateId) =>
      request<TemplateCommitRecord[]>(
        `/api/v1/templates/${encodeURIComponent(templateId)}/commits`,
      ),
    createTemplateCommit: (templateId, irPayload, commitMessage) =>
      request<TemplateCommitRecord>(
        `/api/v1/templates/${encodeURIComponent(templateId)}/commits`,
        {
          method: "POST",
          body: {
            parent_commit_id: null,
            ir_payload: irPayload,
            commit_message: commitMessage || undefined,
          },
        },
      ),
    transitionTemplateCommit: (commitId, targetState, reason, signature) =>
      request<TemplateCommitRecord>(
        `/api/v1/template-commits/${encodeURIComponent(commitId)}/transition`,
        {
          method: "POST",
          body: transitionBody(targetState, reason, signature),
        },
      ),
    getTemplateCommitPayload: (commitId) =>
      request<CommitPayloadResponse<TemplateCommitRecord>>(
        `/api/v1/template-commits/${encodeURIComponent(commitId)}`,
      ),
    getTemplateDiff: (templateId, fromCommitId, toCommitId) =>
      request<ComplianceDiffResponse>(
        `/api/v1/templates/${encodeURIComponent(templateId)}/diff?from=${encodeURIComponent(fromCommitId)}&to=${encodeURIComponent(toCommitId)}`,
      ),

    listFragments: (tenantId) =>
      request<FragmentRecord[]>(`/api/v1/tenants/${encodeURIComponent(tenantId)}/fragments`),
    createFragment: (tenantId, slug, name) =>
      request<FragmentRecord>(`/api/v1/tenants/${encodeURIComponent(tenantId)}/fragments`, {
        method: "POST",
        body: { slug, name },
      }),
    listFragmentCommits: (fragmentId) =>
      request<FragmentCommitRecord[]>(
        `/api/v1/fragments/${encodeURIComponent(fragmentId)}/commits`,
      ),
    createFragmentCommit: (fragmentId, irPayload, commitMessage) =>
      request<FragmentCommitRecord>(
        `/api/v1/fragments/${encodeURIComponent(fragmentId)}/commits`,
        {
          method: "POST",
          body: {
            parent_commit_id: null,
            ir_payload: irPayload,
            commit_message: commitMessage || undefined,
          },
        },
      ),
    getFragmentCommitPayload: (commitId) =>
      request<CommitPayloadResponse<FragmentCommitRecord>>(
        `/api/v1/fragment-commits/${encodeURIComponent(commitId)}`,
      ),
    transitionFragmentCommit: (commitId, targetState, reason, signature) =>
      request<FragmentCommitRecord>(
        `/api/v1/fragment-commits/${encodeURIComponent(commitId)}/transition`,
        {
          method: "POST",
          body: transitionBody(targetState, reason, signature),
        },
      ),
    attachTemplateFragmentDependency: (templateCommitId, fragmentCommitId, alias) =>
      requestVoid(
        `/api/v1/template-commits/${encodeURIComponent(templateCommitId)}/fragment-dependencies`,
        {
          method: "POST",
          body: { fragment_commit_id: fragmentCommitId, alias },
        },
      ),

    reauthLocal: ({ commitId, targetKind, targetState, password }) =>
      request<ReauthTokenResponse>("/api/v1/reauth/local", {
        method: "POST",
        body: {
          commit_id: commitId,
          target_kind: targetKind,
          target_state: targetState,
          password,
        },
      }),
    setCompliancePin: (userId, pin) =>
      requestVoid(`/api/v1/users/${encodeURIComponent(userId)}/compliance-pin`, {
        method: "PUT",
        body: { pin },
      }),

    searchInspection: (tenantId, query) => {
      const sp = new URLSearchParams({ tenant_id: tenantId });
      if (query.lot) sp.set("lot", query.lot);
      if (query.sscc) sp.set("sscc", query.sscc);
      if (query.cursor) sp.set("cursor", query.cursor);
      return request<InspectionSearchResponse>(
        `/api/v1/compliance/inspection/search?${sp.toString()}`,
      );
    },
    downloadInspectionDossier: (entryId) =>
      requestBlob(`/api/v1/compliance/inspection/${encodeURIComponent(entryId)}/dossier.pdf`),

    runInstallationQualification: (tenantId) =>
      request<QualificationRun<InstallationQualificationRecord>>(
        "/api/v1/compliance/qualification/iq",
        { method: "POST", body: { tenant_id: tenantId } },
      ),
    runOperationalQualification: (tenantId) =>
      request<QualificationRun<OperationalQualificationRecord>>(
        "/api/v1/compliance/qualification/oq",
        { method: "POST", body: { tenant_id: tenantId } },
      ),
    exportSbom: () => request<SbomExportResponse>("/api/v1/compliance/sbom"),
    verifySbom: (sbomBase64, envelopeBase64) =>
      request<SbomVerificationResponse>("/api/v1/compliance/sbom/verify", {
        method: "POST",
        body: { sbom_base64: sbomBase64, envelope_base64: envelopeBase64 },
        acceptStatuses: [422],
      }),

    getHubCa: () => request<HubCaInfo>("/api/v1/pki/ca"),
    mintEnrollmentToken: (tenantId, siteId, lineId, ttlSecs) =>
      request<IssuedEnrollmentToken>("/api/v1/pki/enrollment-tokens", {
        method: "POST",
        body: {
          tenant_id: tenantId,
          site_id: siteId,
          line_id: lineId ?? null,
          ttl_secs: ttlSecs ?? null,
        },
      }),
    listRevokedNodes: () => request<RevokedNodeRecord[]>("/api/v1/pki/revocations"),
    revokeEdgeNode: (edgeNodeId, reason) =>
      request<RevokedNodeRecord>("/api/v1/pki/revocations", {
        method: "POST",
        body: { edge_node_id: edgeNodeId, reason },
      }),
    listByoCaAnchors: () => request<ByoCaAnchorRecord[]>("/api/v1/pki/byo-ca"),
    addByoCaAnchor: (name, certPem) =>
      request<ByoCaAnchorRecord>("/api/v1/pki/byo-ca", {
        method: "POST",
        body: { name, cert_pem: certPem },
      }),
    deleteByoCaAnchor: (id) =>
      requestVoid(`/api/v1/pki/byo-ca/${encodeURIComponent(id)}`, {
        method: "DELETE",
      }),

    listSerialPools: (tenantId) =>
      request<SerialPoolRecord[]>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/serial-pools`,
      ),
    createSerialPool: (tenantId, input) =>
      request<SerialPoolRecord>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/serial-pools`,
        {
          method: "POST",
          body: input,
        },
      ),
    listSerialLeases: (poolId, status) => {
      const qs = status ? `?status=${encodeURIComponent(status)}` : "";
      return request<SerialLeaseRecord[]>(
        `/api/v1/serial-pools/${encodeURIComponent(poolId)}/leases${qs}`,
      );
    },
    allocateSerialLease: (poolId, edgeNodeId, sliceSize) =>
      request<SerialLeaseRecord>(
        `/api/v1/serial-pools/${encodeURIComponent(poolId)}/leases`,
        {
          method: "POST",
          body: {
            edge_node_id: edgeNodeId,
            slice_size: sliceSize ?? null,
            advisory_ttl_secs: null,
          },
        },
      ),
    closeSerialLease: (leaseId, disposition, finalCursor, reason) =>
      request<SerialLeaseRecord>(
        `/api/v1/serial-leases/${encodeURIComponent(leaseId)}/close`,
        {
          method: "POST",
          body: {
            disposition,
            final_cursor: finalCursor ?? null,
            reason: reason || null,
          },
        },
      ),

    listAuditLedger: (limit = 100) =>
      request<AuditLedgerEntry[]>(`/api/v1/audit/ledger?limit=${limit}`),
    listS3Outbox: (params) => {
      const sp = new URLSearchParams();
      if (params?.status) sp.set("status", params.status);
      if (params?.tenantId) sp.set("tenant_id", params.tenantId);
      if (params?.limit) sp.set("limit", String(params.limit));
      const qs = sp.toString();
      return request<S3ArchiveOutboxRecord[]>(
        `/api/v1/audit/outbox${qs ? `?${qs}` : ""}`,
      );
    },
    listEdgeLedgerSegments: (edgeNodeId, limit = 100) =>
      request<EdgeLedgerSegmentRecord[]>(
        `/api/v1/ledger/edge-nodes/${encodeURIComponent(edgeNodeId)}/segments?limit=${limit}`,
      ),
    listEdgeLedgerEntries: (edgeNodeId, fromSeq = 1, limit = 200) =>
      request<EdgeLedgerEntryRecord[]>(
        `/api/v1/ledger/edge-nodes/${encodeURIComponent(edgeNodeId)}/entries?from_seq=${fromSeq}&limit=${limit}`,
      ),
    verifyEdgeLedger: (edgeNodeId) =>
      request<EdgeLedgerVerificationReport>(
        `/api/v1/ledger/edge-nodes/${encodeURIComponent(edgeNodeId)}/verify`,
      ),

    listSsoProviders: (tenantId) =>
      request<SsoProviderRecord[]>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/sso/providers`,
      ),
    createSsoProvider: (tenantId, input) =>
      request<SsoProviderRecord>(
        `/api/v1/tenants/${encodeURIComponent(tenantId)}/sso/providers`,
        {
          method: "POST",
          body: input,
        },
      ),
    deleteSsoProvider: (id) =>
      requestVoid(`/api/v1/sso/providers/${encodeURIComponent(id)}`, {
        method: "DELETE",
      }),
    listIdpGroupMappings: (providerId) =>
      request<IdpGroupMappingRecord[]>(
        `/api/v1/sso/providers/${encodeURIComponent(providerId)}/group-mappings`,
      ),
    createIdpGroupMapping: (providerId, idpGroup, role, scopeType, scopeId) =>
      request<IdpGroupMappingRecord>(
        `/api/v1/sso/providers/${encodeURIComponent(providerId)}/group-mappings`,
        {
          method: "POST",
          body: {
            idp_group: idpGroup,
            role,
            scope_type: scopeType,
            scope_id: scopeId,
          },
        },
      ),
    deleteIdpGroupMapping: (id) =>
      requestVoid(`/api/v1/sso/group-mappings/${encodeURIComponent(id)}`, {
        method: "DELETE",
      }),

    getLicense: () => request<HubLicenseView>("/api/v1/license"),
    uploadZlic: (file) =>
      request<HubLicenseView>("/api/v1/license/zlic", {
        method: "POST",
        rawBody: { data: file, contentType: "application/octet-stream" },
      }),
    importDelegation: (file) =>
      request<HubDelegationResponse>("/api/v1/license/delegations", {
        method: "POST",
        rawBody: { data: file, contentType: "application/octet-stream" },
      }),
    submitFountainFrame: (frame) =>
      request<HubFountainFrameResponse>("/api/v1/license/fountain/frames", {
        method: "POST",
        rawBody: { data: frame, contentType: "text/plain; charset=utf-8" },
      }),
    resetFountain: () => requestVoid("/api/v1/license/fountain", { method: "DELETE" }),
  };
}
