export type Role =
  | "SUPER_ADMIN"
  | "SITE_ADMIN"
  | "QUALITY_APPROVER"
  | "DESIGNER"
  | "SUPERVISOR"
  | "OPERATOR"
  | "AUDITOR";

export const ALL_ROLES: readonly Role[] = [
  "SUPER_ADMIN",
  "SITE_ADMIN",
  "QUALITY_APPROVER",
  "DESIGNER",
  "SUPERVISOR",
  "OPERATOR",
  "AUDITOR",
] as const;

export type ScopeType = "GLOBAL" | "TENANT" | "SITE" | "LINE";

export const ALL_SCOPE_TYPES: readonly ScopeType[] = [
  "GLOBAL",
  "TENANT",
  "SITE",
  "LINE",
] as const;

export type LifecycleState = "DRAFT" | "QA_REVIEW" | "APPROVED_PROD" | "RETIRED";

export type SerialScheme =
  | "SSCC_18"
  | "SGTIN_96"
  | "GENERIC_NUMERIC"
  | "DPP_NUMERIC";

export const ALL_SERIAL_SCHEMES: readonly SerialScheme[] = [
  "SSCC_18",
  "SGTIN_96",
  "GENERIC_NUMERIC",
  "DPP_NUMERIC",
] as const;

export type SerialLeaseStatus = "ACTIVE" | "EXHAUSTED" | "RELEASED";
export type CloseLeaseDisposition = "RELEASED" | "EXHAUSTED";
export type SsoProviderType = "OIDC" | "SAML2" | "LDAP";
export type LdapTlsMode = "LDAPS" | "START_TLS";
export type OutboxStatus = "PENDING" | "ARCHIVED" | "FAILED";
export type OutboxArtifactKind =
  | "LEDGER_SEGMENT"
  | "RENDERED_PREVIEW"
  | "TEMPLATE_COMMIT_SNAPSHOT";

export interface HealthResponse {
  status: string;
  migrations: number[];
}

export interface AuthMeAssignment {
  role: Role;
  scope_type: ScopeType;
  scope_id: string;
}

export interface AuthMeResponse {
  user_id: string;
  username: string;
  is_break_glass: boolean;
  assignments: AuthMeAssignment[];
}

export interface AuthSessionToken {
  token: string;
  user_id: string;
  is_break_glass: boolean;
  expires_at: string;
}

export interface PublicSsoProviderSummary {
  id: string;
  tenant_id: string;
  slug: string;
  display_name: string;
  provider_type: SsoProviderType;
}

export interface PublicAuthDiscoveryResponse {
  break_glass_bootstrapped: boolean;
  providers: PublicSsoProviderSummary[];
}

export interface SsoLoginResponse {
  session: AuthSessionToken;
  user: UserRecord;
  assignments: RbacAssignmentRecord[];
  matched_groups: string[];
}

export interface OidcAuthorizeResponse {
  authorization_url: string;
  state: string;
  nonce: string;
  code_challenge: string;
}

export interface SamlAuthnInitResponse {
  request_id: string;
  idp_sso_url: string;
  saml_request_b64: string;
  relay_state: string | null;
}

export interface TenantRecord {
  id: string;
  slug: string;
  name: string;
  status: string;
  created_at: string;
  updated_at: string;
}

export interface SiteRecord {
  id: string;
  tenant_id: string;
  slug: string;
  name: string;
  timezone: string;
  created_at: string;
  updated_at: string;
}

export interface LineRecord {
  id: string;
  tenant_id: string;
  site_id: string;
  slug: string;
  name: string;
  created_at: string;
  updated_at: string;
}

export interface EdgeNodeRecord {
  id: string;
  tenant_id: string;
  site_id: string;
  line_id: string | null;
  hostname: string;
  display_name: string;
  status: string;
  cert_fingerprint_sha256: string | null;
  last_seen_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface EdgeSyncCursorRecord {
  edge_node_id: string;
  last_template_cursor: number;
  last_lease_cursor: number;
  last_ledger_seq_no: number;
  cnsa_mode: boolean;
  last_heartbeat_at: string | null;
  updated_at: string;
  raft_role: string;
  raft_term: number;
  raft_leader_id: number | null;
  raft_voter_count: number;
  queued_jobs: number;
  active_lease_count: number;
}

export interface PrinterPoolRecord {
  id: string;
  tenant_id: string;
  site_id: string;
  line_id: string | null;
  edge_node_id: string | null;
  name: string;
  failover_policy: string;
  max_in_flight: number;
  created_at: string;
  updated_at: string;
}

export interface UserRecord {
  id: string;
  username: string;
  display_name: string;
  email: string | null;
  is_break_glass: boolean;
  disabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface RbacAssignmentRecord {
  id: string;
  user_id: string;
  role: Role;
  scope_type: ScopeType;
  scope_id: string;
  granted_by: string;
  created_at: string;
}

export interface TemplateRecord {
  id: string;
  tenant_id: string;
  site_id: string | null;
  line_id: string | null;
  slug: string;
  name: string;
  description: string;
  active_commit_id: string | null;
  lifecycle_state: LifecycleState;
  created_at: string;
  updated_at: string;
}

export interface TemplateCommitRecord {
  id: string;
  template_id: string;
  parent_commit_id: string | null;
  content_hash_hex: string;
  lifecycle_state: LifecycleState;
  author_id: string;
  commit_message: string;
  created_at: string;
}

export interface SerialPoolRecord {
  id: string;
  tenant_id: string;
  site_id: string | null;
  name: string;
  scheme: SerialScheme;
  prefix: string;
  min_value: number;
  next_value: number;
  max_value: number;
  step: number;
  default_slice_size: number;
  watermark_pct: number;
  low_watermark: number;
  created_at: string;
  updated_at: string;
}

export interface SerialLeaseRecord {
  id: string;
  pool_id: string;
  edge_node_id: string;
  range_start: number;
  range_end: number;
  cursor: number;
  consumed_count: number;
  leased_at: string;
  expires_at: string;
  status: SerialLeaseStatus;
  closed_at: string | null;
  close_reason: string | null;
}

export interface AuditLedgerEntry {
  seq_no: number;
  event_id: string;
  event_type: string;
  occurred_at: string;
  actor_id: string;
  actor_kind: string;
  payload_json: string;
  prev_entry_hash_hex: string;
  entry_hash_hex: string;
}

export interface EdgeLedgerSegmentRecord {
  id: string;
  edge_node_id: string;
  tenant_id: string;
  site_id: string;
  line_id: string | null;
  first_seq_no: number;
  last_seq_no: number;
  entry_count: number;
  sealed_count: number;
  segment_sha256_hex: string;
  compressed_bytes_len: number;
  decompressed_bytes_len: number;
  s3_object_key: string;
  outbox_status: string | null;
  retention_mode: string | null;
  retain_until: string | null;
  ingested_at: string;
}

export interface EdgeLedgerEntryRecord {
  edge_node_id: string;
  seq_no: number;
  tenant_id: string;
  site_id: string;
  line_id: string | null;
  segment_id: string;
  event_id: string;
  event_type: string;
  occurred_at: string;
  job_id: string | null;
  actor_id: string;
  payload_cbor_b64: string;
  prev_entry_hash_hex: string;
  entry_hash_hex: string;
  seal_suite_id: number | null;
  has_seal: boolean;
  ingested_at: string;
}

export interface EdgeLedgerVerificationReport {
  edge_node_id: string;
  valid: boolean;
  total_entries: number;
  sealed_entries: number;
  last_seq_no: number;
  last_entry_hash_hex: string;
  last_sealed_seq_no: number | null;
  verified_at: string;
}

export interface S3ArchiveOutboxRecord {
  id: string;
  idempotency_key: string;
  artifact_kind: OutboxArtifactKind;
  tenant_id: string;
  site_id: string | null;
  edge_node_id: string | null;
  reference_id: string;
  s3_object_key: string;
  content_type: string;
  content_sha256_hex: string;
  status: OutboxStatus;
  attempt_count: number;
  last_error: string | null;
  retention_mode: string | null;
  retain_until: string | null;
  etag: string | null;
  created_at: string;
  updated_at: string;
  archived_at: string | null;
}

export interface OidcProviderConfig {
  issuer: string;
  client_id: string;
  discovery_url?: string | null;
  authorization_endpoint?: string | null;
  token_endpoint?: string | null;
  jwks_uri?: string | null;
  redirect_uri: string;
  scopes: string[];
  groups_claim: string;
  ca_pem?: string | null;
}

export interface Saml2ProviderConfig {
  sp_entity_id: string;
  acs_url: string;
  idp_entity_id: string;
  idp_sso_url: string;
  idp_certificates_pem: string[];
  groups_attribute: string;
  username_attribute?: string | null;
  display_name_attribute?: string | null;
  email_attribute?: string | null;
  allow_idp_initiated: boolean;
}

export interface LdapProviderConfig {
  host: string;
  port: number;
  tls_mode: LdapTlsMode;
  ca_pem: string;
  base_dn: string;
  bind_dn?: string | null;
  user_dn_template?: string | null;
  user_search_filter: string;
  group_search_base_dn?: string | null;
  group_search_filter: string;
  group_name_attribute: string;
  email_attribute: string;
  display_name_attribute: string;
}

export interface SsoProviderRecord {
  id: string;
  tenant_id: string;
  slug: string;
  display_name: string;
  provider_type: SsoProviderType;
  enabled: boolean;
  has_client_secret: boolean;
  oidc?: OidcProviderConfig;
  saml2?: Saml2ProviderConfig;
  ldap?: LdapProviderConfig;
  created_at: string;
  updated_at: string;
}

export interface IdpGroupMappingRecord {
  id: string;
  provider_id: string;
  idp_group: string;
  role: Role;
  scope_type: ScopeType;
  scope_id: string;
  created_by: string;
  created_at: string;
}

export interface HubCaInfo {
  id: string;
  common_name: string;
  algorithm: string;
  ca_cert_pem: string;
  ca_fingerprint_sha256: string;
  created_at: string;
}

export interface IssuedEnrollmentToken {
  id: string;
  token: string;
  tenant_id: string;
  site_id: string;
  line_id: string | null;
  expires_at: string;
  created_at: string;
}

export interface RevokedNodeRecord {
  edge_node_id: string;
  reason: string;
  revoked_by: string;
  revoked_at: string;
}

export interface ByoCaAnchorRecord {
  id: string;
  name: string;
  fingerprint_sha256: string;
  cert_pem: string;
  enabled: boolean;
  created_by: string;
  created_at: string;
}
