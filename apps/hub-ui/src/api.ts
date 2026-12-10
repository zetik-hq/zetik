import type {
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
} from "./types.js";

export class HubApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "HubApiError";
    this.status = status;
  }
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
  ) => Promise<TemplateCommitRecord>;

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
    } = {},
  ): Promise<T> {
    const headers: Record<string, string> = {};
    if (options.body !== undefined) {
      headers["Content-Type"] = "application/json";
    }
    if (options.auth !== false && activeToken) {
      headers["Authorization"] = `Bearer ${activeToken}`;
    }

    const init: RequestInit = {
      method: options.method ?? "GET",
      headers,
    };
    if (options.body !== undefined) {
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

    if (!response.ok) {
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
    transitionTemplateCommit: (commitId, targetState, reason) =>
      request<TemplateCommitRecord>(
        `/api/v1/template-commits/${encodeURIComponent(commitId)}/transition`,
        {
          method: "POST",
          body: {
            target_state: targetState,
            reason: reason || undefined,
          },
        },
      ),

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
  };
}
