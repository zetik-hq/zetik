//! Versioned embedded PostgreSQL 17+ SQL migrations for `zetik-hub`.

// Rust guideline compliant 2026-10-09

use tokio_postgres::Client;

use crate::error::HubError;

/// One immutable embedded PostgreSQL schema migration step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubMigration {
    /// Strictly monotonic migration version starting at `1`.
    pub version: u32,
    /// Human-readable migration name stored in `schema_migrations`.
    pub name: &'static str,
    /// PostgreSQL DDL statements executed atomically during migration.
    pub sql: &'static str,
}

/// Migration v1: canonical `00.1` domain tables (64-byte `SHA-512`, 4-state lifecycle)
/// and multi-site organizational hierarchy (`tenant -> site -> line -> edge_node/pool`).
const MIGRATION_001_CANONICAL_AND_ORG: &str = r"
CREATE TABLE tenants (
    id TEXT PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'SUSPENDED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE sites (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    timezone TEXT NOT NULL DEFAULT 'UTC',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE INDEX idx_sites_tenant_id ON sites(tenant_id);

CREATE TABLE lines (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (site_id, slug)
);

CREATE INDEX idx_lines_site_id ON lines(site_id);

CREATE TABLE edge_nodes (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    hostname TEXT NOT NULL,
    display_name TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'PENDING' CHECK (status IN ('PENDING', 'ACTIVE', 'REVOKED')),
    cert_fingerprint_sha256 TEXT,
    last_seen_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_edge_nodes_site_id ON edge_nodes(site_id);
CREATE INDEX idx_edge_nodes_line_id ON edge_nodes(line_id);

CREATE TABLE printer_pools (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    edge_node_id TEXT REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    failover_policy TEXT NOT NULL DEFAULT 'ACTIVE_STANDBY'
        CHECK (failover_policy IN ('ACTIVE_STANDBY', 'LOAD_BALANCED')),
    max_in_flight INTEGER NOT NULL DEFAULT 1 CHECK (max_in_flight >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (site_id, name)
);

CREATE INDEX idx_printer_pools_site_id ON printer_pools(site_id);

CREATE TABLE templates (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    active_commit_id TEXT,
    lifecycle_state TEXT NOT NULL DEFAULT 'DRAFT'
        CHECK (lifecycle_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE INDEX idx_templates_tenant_id ON templates(tenant_id);

CREATE TABLE template_commits (
    id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    content_hash BYTEA NOT NULL CHECK (octet_length(content_hash) = 64),
    ir_payload BYTEA NOT NULL,
    lifecycle_state TEXT NOT NULL DEFAULT 'DRAFT'
        CHECK (lifecycle_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    author_id TEXT NOT NULL,
    commit_message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (template_id, content_hash)
);

CREATE INDEX idx_template_commits_template_id ON template_commits(template_id);

CREATE TABLE fragments (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    active_commit_id TEXT,
    lifecycle_state TEXT NOT NULL DEFAULT 'DRAFT'
        CHECK (lifecycle_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE TABLE fragment_commits (
    id TEXT PRIMARY KEY,
    fragment_id TEXT NOT NULL REFERENCES fragments(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    content_hash BYTEA NOT NULL CHECK (octet_length(content_hash) = 64),
    ir_payload BYTEA NOT NULL,
    author_id TEXT NOT NULL,
    commit_message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (fragment_id, content_hash)
);

CREATE INDEX idx_fragment_commits_fragment_id ON fragment_commits(fragment_id);

CREATE TABLE fragment_dependencies (
    template_commit_id TEXT NOT NULL REFERENCES template_commits(id) ON DELETE CASCADE,
    fragment_commit_id TEXT NOT NULL REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    alias TEXT NOT NULL,
    PRIMARY KEY (template_commit_id, fragment_commit_id, alias)
);

CREATE TABLE compliance_approvals (
    id TEXT PRIMARY KEY,
    template_commit_id TEXT NOT NULL REFERENCES template_commits(id) ON DELETE RESTRICT,
    approver_id TEXT NOT NULL,
    approver_role TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('APPROVED', 'REJECTED', 'REVOKED')),
    reason TEXT NOT NULL DEFAULT '',
    suite_id INTEGER NOT NULL DEFAULT 0,
    signature BYTEA NOT NULL DEFAULT ''::bytea,
    verifying_key BYTEA NOT NULL DEFAULT ''::bytea,
    signed_at TEXT NOT NULL
);

CREATE INDEX idx_compliance_approvals_commit_id ON compliance_approvals(template_commit_id);

CREATE TABLE serial_pools (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT REFERENCES sites(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    scheme TEXT NOT NULL,
    prefix TEXT NOT NULL DEFAULT '',
    next_value BIGINT NOT NULL DEFAULT 1,
    max_value BIGINT NOT NULL,
    step BIGINT NOT NULL DEFAULT 1 CHECK (step > 0),
    low_watermark BIGINT NOT NULL DEFAULT 0 CHECK (low_watermark >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, name)
);

CREATE TABLE serial_leases (
    id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL REFERENCES serial_pools(id) ON DELETE RESTRICT,
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    range_start BIGINT NOT NULL,
    range_end BIGINT NOT NULL CHECK (range_end >= range_start),
    cursor BIGINT NOT NULL,
    leased_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'ACTIVE'
        CHECK (status IN ('ACTIVE', 'EXHAUSTED', 'RELEASED', 'EXPIRED'))
);

CREATE INDEX idx_serial_leases_pool_id ON serial_leases(pool_id);

CREATE TABLE print_ledger (
    seq_no BIGSERIAL PRIMARY KEY,
    event_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    tenant_id TEXT,
    site_id TEXT,
    line_id TEXT,
    edge_node_id TEXT,
    job_id TEXT,
    actor_id TEXT NOT NULL,
    actor_kind TEXT NOT NULL DEFAULT 'USER',
    payload_json TEXT NOT NULL,
    prev_entry_hash BYTEA NOT NULL CHECK (octet_length(prev_entry_hash) = 64),
    entry_hash BYTEA NOT NULL CHECK (octet_length(entry_hash) = 64),
    seal_suite_id INTEGER,
    seal_signature BYTEA,
    seal_verifying_key BYTEA
);

CREATE INDEX idx_print_ledger_event_type ON print_ledger(event_type);
CREATE INDEX idx_print_ledger_actor_id ON print_ledger(actor_id);

CREATE OR REPLACE FUNCTION fn_print_ledger_append_only()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION 'print_ledger is strictly append-only: % is forbidden', TG_OP;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_print_ledger_no_mutate
BEFORE UPDATE OR DELETE ON print_ledger
FOR EACH ROW EXECUTE FUNCTION fn_print_ledger_append_only();
";

/// Migration v2: hub users, encrypted break-glass credentials, sessions, and 7-role RBAC.
const MIGRATION_002_RBAC_AND_BREAK_GLASS: &str = r"
CREATE TABLE hub_users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    email TEXT,
    is_break_glass BOOLEAN NOT NULL DEFAULT FALSE,
    disabled BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE break_glass_credentials (
    user_id TEXT PRIMARY KEY REFERENCES hub_users(id) ON DELETE RESTRICT,
    password_salt BYTEA NOT NULL CHECK (octet_length(password_salt) = 16),
    password_hash BYTEA NOT NULL CHECK (octet_length(password_hash) = 32),
    rotated_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE hub_sessions (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES hub_users(id) ON DELETE CASCADE,
    token_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    is_break_glass BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT,
    last_seen_at TEXT NOT NULL
);

CREATE INDEX idx_hub_sessions_user_id ON hub_sessions(user_id);

CREATE TABLE rbac_assignments (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES hub_users(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (
        role IN (
            'SUPER_ADMIN',
            'SITE_ADMIN',
            'QUALITY_APPROVER',
            'DESIGNER',
            'SUPERVISOR',
            'OPERATOR',
            'AUDITOR'
        )
    ),
    scope_type TEXT NOT NULL CHECK (scope_type IN ('GLOBAL', 'TENANT', 'SITE', 'LINE')),
    scope_id TEXT NOT NULL,
    granted_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (user_id, role, scope_type, scope_id)
);

CREATE INDEX idx_rbac_assignments_user_id ON rbac_assignments(user_id);
";

/// Migration v3: append-only Edge ledger segments/entries and idempotent S3 WORM archive outbox.
const MIGRATION_003_WORM_ARCHIVE_AND_EDGE_LEDGER: &str = r"
CREATE TABLE edge_ledger_segments (
    id TEXT PRIMARY KEY,
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    first_seq_no BIGINT NOT NULL CHECK (first_seq_no >= 1),
    last_seq_no BIGINT NOT NULL CHECK (last_seq_no >= first_seq_no),
    entry_count BIGINT NOT NULL CHECK (entry_count >= 1),
    sealed_count BIGINT NOT NULL CHECK (sealed_count >= 1),
    segment_sha256 BYTEA NOT NULL CHECK (octet_length(segment_sha256) = 32),
    compressed_bytes_len BIGINT NOT NULL CHECK (compressed_bytes_len >= 1),
    decompressed_bytes_len BIGINT NOT NULL CHECK (decompressed_bytes_len >= 1),
    s3_object_key TEXT NOT NULL UNIQUE,
    ingested_at TEXT NOT NULL,
    UNIQUE (edge_node_id, first_seq_no, last_seq_no)
);

CREATE INDEX idx_edge_ledger_segments_edge_node_id ON edge_ledger_segments(edge_node_id);
CREATE INDEX idx_edge_ledger_segments_site_id ON edge_ledger_segments(site_id);

CREATE TABLE edge_ledger_entries (
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    seq_no BIGINT NOT NULL CHECK (seq_no >= 1),
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    segment_id TEXT NOT NULL REFERENCES edge_ledger_segments(id) ON DELETE RESTRICT,
    event_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    job_id TEXT,
    actor_id TEXT NOT NULL,
    payload_cbor BYTEA NOT NULL,
    prev_entry_hash BYTEA NOT NULL CHECK (octet_length(prev_entry_hash) = 64),
    entry_hash BYTEA NOT NULL CHECK (octet_length(entry_hash) = 64),
    seal_suite_id INTEGER,
    seal_signature BYTEA,
    seal_verifying_key BYTEA,
    ingested_at TEXT NOT NULL,
    PRIMARY KEY (edge_node_id, seq_no)
);

CREATE INDEX idx_edge_ledger_entries_site_id ON edge_ledger_entries(site_id);
CREATE INDEX idx_edge_ledger_entries_event_type ON edge_ledger_entries(event_type);

CREATE TRIGGER trg_edge_ledger_entries_no_mutate
BEFORE UPDATE OR DELETE ON edge_ledger_entries
FOR EACH ROW EXECUTE FUNCTION fn_print_ledger_append_only();

CREATE TABLE s3_archive_outbox (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    artifact_kind TEXT NOT NULL CHECK (
        artifact_kind IN ('LEDGER_SEGMENT', 'RENDERED_PREVIEW', 'TEMPLATE_COMMIT_SNAPSHOT')
    ),
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT REFERENCES sites(id) ON DELETE RESTRICT,
    edge_node_id TEXT REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    reference_id TEXT NOT NULL,
    s3_object_key TEXT NOT NULL UNIQUE,
    content_type TEXT NOT NULL,
    content_sha256 BYTEA NOT NULL CHECK (octet_length(content_sha256) = 32),
    payload BYTEA NOT NULL,
    status TEXT NOT NULL DEFAULT 'PENDING' CHECK (status IN ('PENDING', 'ARCHIVED', 'FAILED')),
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    last_error TEXT,
    retention_mode TEXT CHECK (retention_mode IN ('COMPLIANCE', 'GOVERNANCE')),
    retain_until TEXT,
    etag TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    archived_at TEXT
);

CREATE INDEX idx_s3_archive_outbox_status ON s3_archive_outbox(status, created_at);
CREATE INDEX idx_s3_archive_outbox_tenant_id ON s3_archive_outbox(tenant_id);
";

/// Migration v4: range-lease slice configuration, consumption audit fields, and migration handshake.
const MIGRATION_004_SERIAL_LEASES_RANGE_MANAGEMENT: &str = r"
ALTER TABLE serial_pools
    ADD COLUMN min_value BIGINT NOT NULL DEFAULT 1 CHECK (min_value >= 0),
    ADD COLUMN default_slice_size BIGINT NOT NULL DEFAULT 1000 CHECK (default_slice_size > 0),
    ADD COLUMN watermark_pct SMALLINT NOT NULL DEFAULT 70
        CHECK (watermark_pct >= 1 AND watermark_pct <= 99),
    ADD CONSTRAINT chk_serial_pools_scheme
        CHECK (scheme IN ('SSCC_18', 'SGTIN_96', 'GENERIC_NUMERIC', 'DPP_NUMERIC')),
    ADD CONSTRAINT chk_serial_pools_bounds
        CHECK (max_value >= min_value AND next_value >= min_value);

CREATE INDEX idx_serial_pools_tenant_id ON serial_pools(tenant_id);
CREATE INDEX idx_serial_pools_site_id ON serial_pools(site_id);

ALTER TABLE serial_leases
    ADD COLUMN consumed_count BIGINT NOT NULL DEFAULT 0 CHECK (consumed_count >= 0),
    ADD COLUMN closed_at TEXT,
    ADD COLUMN close_reason TEXT,
    ADD CONSTRAINT uq_serial_leases_pool_range_start UNIQUE (pool_id, range_start);

CREATE INDEX idx_serial_leases_edge_node_id ON serial_leases(edge_node_id);
CREATE INDEX idx_serial_leases_pool_status ON serial_leases(pool_id, status);

CREATE TABLE serial_pool_migrations (
    id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL REFERENCES serial_pools(id) ON DELETE RESTRICT,
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    reported_high_water_mark BIGINT NOT NULL CHECK (reported_high_water_mark >= 0),
    pool_next_value_before BIGINT NOT NULL,
    pool_next_value_after BIGINT NOT NULL,
    initial_lease_id TEXT NOT NULL REFERENCES serial_leases(id) ON DELETE RESTRICT,
    migrated_at TEXT NOT NULL,
    UNIQUE (pool_id, edge_node_id)
);

CREATE INDEX idx_serial_pool_migrations_pool_id ON serial_pool_migrations(pool_id);
";

/// Migration v5: Enterprise SSO providers, `IdP` group-to-RBAC mappings, and OIDC auth states.
const MIGRATION_005_SSO_PROVIDERS_AND_MAPPINGS: &str = r"
CREATE TABLE sso_providers (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    slug TEXT NOT NULL,
    display_name TEXT NOT NULL,
    provider_type TEXT NOT NULL CHECK (provider_type IN ('OIDC', 'SAML2', 'LDAP')),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    config_json TEXT NOT NULL,
    client_secret TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE INDEX idx_sso_providers_tenant_id ON sso_providers(tenant_id);

CREATE TABLE idp_group_mappings (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES sso_providers(id) ON DELETE CASCADE,
    idp_group TEXT NOT NULL,
    role TEXT NOT NULL CHECK (
        role IN (
            'SUPER_ADMIN',
            'SITE_ADMIN',
            'QUALITY_APPROVER',
            'DESIGNER',
            'SUPERVISOR',
            'OPERATOR',
            'AUDITOR'
        )
    ),
    scope_type TEXT NOT NULL CHECK (scope_type IN ('GLOBAL', 'TENANT', 'SITE', 'LINE')),
    scope_id TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (provider_id, idp_group, role, scope_type, scope_id)
);

CREATE INDEX idx_idp_group_mappings_provider_id ON idp_group_mappings(provider_id);

CREATE TABLE sso_identities (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES sso_providers(id) ON DELETE CASCADE,
    external_subject TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES hub_users(id) ON DELETE CASCADE,
    last_groups_json TEXT NOT NULL DEFAULT '[]',
    last_login_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (provider_id, external_subject)
);

CREATE INDEX idx_sso_identities_user_id ON sso_identities(user_id);

CREATE TABLE oidc_auth_states (
    state TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES sso_providers(id) ON DELETE CASCADE,
    nonce TEXT NOT NULL,
    code_verifier TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    consumed_at TEXT
);

CREATE INDEX idx_oidc_auth_states_provider_id ON oidc_auth_states(provider_id);

ALTER TABLE rbac_assignments
    ADD COLUMN source_provider_id TEXT REFERENCES sso_providers(id) ON DELETE CASCADE;

CREATE INDEX idx_rbac_assignments_source_provider_id
    ON rbac_assignments(source_provider_id);
";

/// Migration v6: internal Hub CA encrypted key persistence, Enrollment Tokens,
/// edge certificates, immediate revocation denylist, and BYO-CA trust anchors.
const MIGRATION_006_HUB_PKI: &str = r"
CREATE TABLE hub_pki_ca (
    id TEXT PRIMARY KEY,
    common_name TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    ca_cert_pem TEXT NOT NULL,
    ca_cert_der BYTEA NOT NULL,
    ca_fingerprint_sha256 TEXT NOT NULL,
    ca_key_nonce BYTEA NOT NULL CHECK (octet_length(ca_key_nonce) = 12),
    ca_key_ciphertext BYTEA NOT NULL,
    server_cert_pem TEXT NOT NULL,
    server_cert_der BYTEA NOT NULL,
    server_key_nonce BYTEA NOT NULL CHECK (octet_length(server_key_nonce) = 12),
    server_key_ciphertext BYTEA NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE enrollment_tokens (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    token_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    expires_at_unix BIGINT NOT NULL,
    consumed_at TEXT,
    consumed_by_edge_node_id TEXT REFERENCES edge_nodes(id) ON DELETE RESTRICT
);

CREATE INDEX idx_enrollment_tokens_site_id ON enrollment_tokens(site_id);

CREATE TABLE edge_certificates (
    id TEXT PRIMARY KEY,
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    serial_hex TEXT NOT NULL UNIQUE,
    fingerprint_sha256 TEXT NOT NULL UNIQUE,
    cert_pem TEXT NOT NULL,
    not_before TEXT NOT NULL,
    not_after TEXT NOT NULL,
    not_after_unix BIGINT NOT NULL,
    issuer_kind TEXT NOT NULL CHECK (issuer_kind IN ('HUB_CA', 'BYO_CA')),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'SUPERSEDED', 'REVOKED')),
    created_at TEXT NOT NULL
);

CREATE INDEX idx_edge_certificates_node_id ON edge_certificates(edge_node_id);

CREATE TABLE revoked_nodes (
    edge_node_id TEXT PRIMARY KEY REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    reason TEXT NOT NULL DEFAULT '',
    revoked_by TEXT NOT NULL,
    revoked_at TEXT NOT NULL
);

CREATE TABLE byo_ca_anchors (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    cert_pem TEXT NOT NULL,
    cert_der BYTEA NOT NULL,
    fingerprint_sha256 TEXT NOT NULL UNIQUE,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);
";

/// Migration v7: SAML 2.0 in-flight `AuthnRequests` and assertion replay-protection ledger.
const MIGRATION_007_SSO_SAML_AND_LDAP: &str = "
CREATE TABLE saml_authn_requests (
    request_id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES sso_providers(id) ON DELETE CASCADE,
    acs_url TEXT NOT NULL,
    relay_state TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    consumed_at TEXT
);

CREATE INDEX idx_saml_authn_requests_provider_expires
    ON saml_authn_requests(provider_id, expires_at);

CREATE TABLE saml_consumed_assertions (
    provider_id TEXT NOT NULL REFERENCES sso_providers(id) ON DELETE CASCADE,
    assertion_id TEXT NOT NULL,
    consumed_at TEXT NOT NULL,
    not_on_or_after TEXT NOT NULL,
    PRIMARY KEY (provider_id, assertion_id)
);

CREATE INDEX idx_saml_consumed_assertions_expiry
    ON saml_consumed_assertions(not_on_or_after);
";

/// Migration v8: Edge sync cursors, transitive fragment dependencies, and monotonic sync logs.
const MIGRATION_008_EDGE_SYNC_CURSORS: &str = r"
CREATE TABLE edge_sync_cursors (
    edge_node_id TEXT PRIMARY KEY REFERENCES edge_nodes(id) ON DELETE CASCADE,
    last_template_cursor BIGINT NOT NULL DEFAULT 0 CHECK (last_template_cursor >= 0),
    last_lease_cursor BIGINT NOT NULL DEFAULT 0 CHECK (last_lease_cursor >= 0),
    last_ledger_seq_no BIGINT NOT NULL DEFAULT 0 CHECK (last_ledger_seq_no >= 0),
    cnsa_mode BOOLEAN NOT NULL DEFAULT FALSE,
    edge_kem_ek BYTEA,
    last_heartbeat_at TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE fragment_fragment_dependencies (
    parent_fragment_commit_id TEXT NOT NULL REFERENCES fragment_commits(id) ON DELETE CASCADE,
    child_fragment_commit_id TEXT NOT NULL REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    alias TEXT NOT NULL,
    PRIMARY KEY (parent_fragment_commit_id, child_fragment_commit_id, alias)
);

CREATE TABLE template_sync_log (
    sync_seq BIGSERIAL PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE RESTRICT,
    template_commit_id TEXT NOT NULL REFERENCES template_commits(id) ON DELETE RESTRICT,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_template_sync_log_tenant_seq ON template_sync_log(tenant_id, sync_seq);

CREATE TABLE lease_sync_log (
    sync_seq BIGSERIAL PRIMARY KEY,
    edge_node_id TEXT NOT NULL REFERENCES edge_nodes(id) ON DELETE RESTRICT,
    lease_id TEXT NOT NULL REFERENCES serial_leases(id) ON DELETE RESTRICT,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_lease_sync_log_edge_seq ON lease_sync_log(edge_node_id, sync_seq);
";

/// Migration v9: Edge HA Raft role/term/leader/quorum health and queue metrics on sync cursors.
const MIGRATION_009_EDGE_RAFT_HEALTH: &str = r"
ALTER TABLE edge_sync_cursors
    ADD COLUMN raft_role TEXT NOT NULL DEFAULT 'STANDALONE',
    ADD COLUMN raft_term BIGINT NOT NULL DEFAULT 0 CHECK (raft_term >= 0),
    ADD COLUMN raft_leader_id BIGINT,
    ADD COLUMN raft_voter_count INTEGER NOT NULL DEFAULT 1 CHECK (raft_voter_count >= 0),
    ADD COLUMN queued_jobs INTEGER NOT NULL DEFAULT 0 CHECK (queued_jobs >= 0),
    ADD COLUMN active_lease_count INTEGER NOT NULL DEFAULT 0 CHECK (active_lease_count >= 0);
";

/// Migration v10: Four-Eyes governance, Compliance PQC Authority Key, and step-up reauth tokens.
const MIGRATION_010_FOUR_EYES_COMPLIANCE: &str = r"
CREATE TABLE hub_compliance_keys (
    key_id TEXT PRIMARY KEY,
    suite_id INTEGER NOT NULL,
    seed_nonce BYTEA NOT NULL CHECK (octet_length(seed_nonce) = 12),
    seed_ciphertext BYTEA NOT NULL,
    verifying_key BYTEA NOT NULL,
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'RETIRED')),
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX idx_hub_compliance_keys_single_active
    ON hub_compliance_keys(status) WHERE status = 'ACTIVE';

CREATE TABLE reauth_tokens (
    token_hash BYTEA PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id TEXT NOT NULL REFERENCES hub_users(id) ON DELETE CASCADE,
    commit_id TEXT NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('TEMPLATE_COMMIT', 'FRAGMENT_COMMIT')),
    target_state TEXT NOT NULL
        CHECK (target_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    reauth_method TEXT NOT NULL
        CHECK (reauth_method IN ('OIDC', 'SAML', 'LDAP', 'LOCAL_COMPLIANCE')),
    auth_instant_unix BIGINT NOT NULL,
    created_at_unix BIGINT NOT NULL,
    expires_at_unix BIGINT NOT NULL,
    consumed_at_unix BIGINT
);

CREATE INDEX idx_reauth_tokens_user_id ON reauth_tokens(user_id);

CREATE TABLE reauth_challenges (
    challenge_id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES hub_users(id) ON DELETE CASCADE,
    commit_id TEXT NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('TEMPLATE_COMMIT', 'FRAGMENT_COMMIT')),
    target_state TEXT NOT NULL
        CHECK (target_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    reauth_method TEXT NOT NULL CHECK (reauth_method IN ('OIDC', 'SAML')),
    created_at_unix BIGINT NOT NULL,
    expires_at_unix BIGINT NOT NULL,
    consumed_at_unix BIGINT
);

CREATE TABLE hub_user_compliance_pins (
    user_id TEXT PRIMARY KEY REFERENCES hub_users(id) ON DELETE CASCADE,
    pin_salt BYTEA NOT NULL CHECK (octet_length(pin_salt) = 16),
    pin_hash BYTEA NOT NULL CHECK (octet_length(pin_hash) = 32),
    rotated_at TEXT NOT NULL
);

ALTER TABLE fragment_commits
    ADD COLUMN lifecycle_state TEXT NOT NULL DEFAULT 'DRAFT'
        CHECK (lifecycle_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED'));

-- Pre-v10 fragments were implicitly approved: keep their active commits releasable.
UPDATE fragment_commits c
SET lifecycle_state = 'APPROVED_PROD'
FROM fragments f
WHERE f.active_commit_id = c.id AND f.lifecycle_state = 'APPROVED_PROD';

ALTER TABLE compliance_approvals
    ALTER COLUMN template_commit_id DROP NOT NULL,
    ADD COLUMN target_kind TEXT NOT NULL DEFAULT 'TEMPLATE_COMMIT'
        CHECK (target_kind IN ('TEMPLATE_COMMIT', 'FRAGMENT_COMMIT')),
    ADD COLUMN fragment_commit_id TEXT REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    ADD COLUMN signature_meaning TEXT,
    ADD COLUMN key_id TEXT REFERENCES hub_compliance_keys(key_id) ON DELETE RESTRICT,
    ADD COLUMN manifest_bytes BYTEA,
    ADD COLUMN manifest_signature BYTEA,
    ADD COLUMN reauth_method TEXT,
    ADD CONSTRAINT compliance_approvals_single_target CHECK (
        (template_commit_id IS NULL) <> (fragment_commit_id IS NULL)
    );

CREATE INDEX idx_compliance_approvals_fragment_commit_id
    ON compliance_approvals(fragment_commit_id);

ALTER TABLE s3_archive_outbox DROP CONSTRAINT s3_archive_outbox_artifact_kind_check;
ALTER TABLE s3_archive_outbox ADD CONSTRAINT s3_archive_outbox_artifact_kind_check CHECK (
    artifact_kind IN (
        'LEDGER_SEGMENT', 'RENDERED_PREVIEW', 'TEMPLATE_COMMIT_SNAPSHOT', 'COMPLIANCE_REPORT'
    )
);
";

/// Sanitary Inspection / EBR index: one row per printed label identifier extracted from an
/// ingested Edge `print_ledger` entry, filled in the same transaction as the ledger insert.
const MIGRATION_011_PRINT_INSPECTION_INDEX: &str = "
CREATE TABLE print_inspection_index (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id) ON DELETE RESTRICT,
    site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE RESTRICT,
    line_id TEXT REFERENCES lines(id) ON DELETE RESTRICT,
    edge_node_id TEXT NOT NULL,
    seq_no BIGINT NOT NULL CHECK (seq_no >= 1),
    label_index INTEGER NOT NULL CHECK (label_index >= 0),
    segment_id TEXT NOT NULL REFERENCES edge_ledger_segments(id) ON DELETE RESTRICT,
    event_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    lot_number TEXT,
    sscc TEXT,
    gtin TEXT,
    template_commit_id TEXT,
    rendered_preview_s3_key TEXT,
    indexed_at TEXT NOT NULL,
    UNIQUE (edge_node_id, seq_no, label_index),
    FOREIGN KEY (edge_node_id, seq_no)
        REFERENCES edge_ledger_entries(edge_node_id, seq_no) ON DELETE RESTRICT,
    CHECK (lot_number IS NOT NULL OR sscc IS NOT NULL OR gtin IS NOT NULL)
);

CREATE INDEX idx_print_inspection_tenant_lot
    ON print_inspection_index(tenant_id, lot_number);
CREATE INDEX idx_print_inspection_tenant_sscc
    ON print_inspection_index(tenant_id, sscc);
CREATE INDEX idx_print_inspection_tenant_gtin_occurred
    ON print_inspection_index(tenant_id, gtin, occurred_at);
";

/// Per-user step-up re-authentication failure counter: repeated wrong credentials lock the
/// user out of every step-up method until `locked_until_unix` (injected Hub clock).
const MIGRATION_012_REAUTH_FAILURE_LOCKOUT: &str = "
CREATE TABLE reauth_failures (
    user_id TEXT PRIMARY KEY REFERENCES hub_users(id) ON DELETE CASCADE,
    failure_count INTEGER NOT NULL CHECK (failure_count >= 0),
    window_started_at_unix BIGINT NOT NULL,
    locked_until_unix BIGINT
);
";

/// Hub `.zlic` license state: one row holding the node seed, the Hardware Fingerprint
/// binding, the installed license and the clock guard high-water mark, plus every
/// trusted License Delegation Certificate in import order.
const MIGRATION_013_HUB_LICENSE: &str = "
CREATE TABLE hub_license_state (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    node_seed BYTEA NOT NULL,
    binding BYTEA NOT NULL,
    zlic BYTEA,
    clock_high_water_unix_ms BIGINT,
    updated_at TEXT NOT NULL
);

CREATE TABLE hub_license_delegations (
    seq BIGSERIAL PRIMARY KEY,
    cert_id TEXT NOT NULL,
    certificate BYTEA NOT NULL,
    imported_at TEXT NOT NULL
);
";

/// Encrypts the Hub license node seed at rest under the CA master key: `node_seed` then
/// holds the `AES-256-GCM` ciphertext and `node_seed_nonce` its nonce. A row with a
/// NULL nonce predates the encryption; the Hub re-encrypts it on its next start.
const MIGRATION_014_HUB_LICENSE_NODE_SEED_ENCRYPTION: &str = "
ALTER TABLE hub_license_state ADD COLUMN node_seed_nonce BYTEA;
";

/// Ordered list of embedded PostgreSQL 17+ migrations applied on `zetik-hub` startup.
pub const HUB_MIGRATIONS: &[HubMigration] = &[
    HubMigration {
        version: 1,
        name: "001_canonical_and_org",
        sql: MIGRATION_001_CANONICAL_AND_ORG,
    },
    HubMigration {
        version: 2,
        name: "002_rbac_and_break_glass",
        sql: MIGRATION_002_RBAC_AND_BREAK_GLASS,
    },
    HubMigration {
        version: 3,
        name: "003_worm_archive_and_edge_ledger",
        sql: MIGRATION_003_WORM_ARCHIVE_AND_EDGE_LEDGER,
    },
    HubMigration {
        version: 4,
        name: "004_serial_leases_range_management",
        sql: MIGRATION_004_SERIAL_LEASES_RANGE_MANAGEMENT,
    },
    HubMigration {
        version: 5,
        name: "005_sso_providers_and_mappings",
        sql: MIGRATION_005_SSO_PROVIDERS_AND_MAPPINGS,
    },
    HubMigration {
        version: 6,
        name: "006_hub_pki",
        sql: MIGRATION_006_HUB_PKI,
    },
    HubMigration {
        version: 7,
        name: "007_sso_saml_and_ldap",
        sql: MIGRATION_007_SSO_SAML_AND_LDAP,
    },
    HubMigration {
        version: 8,
        name: "008_edge_sync_cursors",
        sql: MIGRATION_008_EDGE_SYNC_CURSORS,
    },
    HubMigration {
        version: 9,
        name: "009_edge_raft_health",
        sql: MIGRATION_009_EDGE_RAFT_HEALTH,
    },
    HubMigration {
        version: 10,
        name: "010_four_eyes_compliance",
        sql: MIGRATION_010_FOUR_EYES_COMPLIANCE,
    },
    HubMigration {
        version: 11,
        name: "011_print_inspection_index",
        sql: MIGRATION_011_PRINT_INSPECTION_INDEX,
    },
    HubMigration {
        version: 12,
        name: "012_reauth_failure_lockout",
        sql: MIGRATION_012_REAUTH_FAILURE_LOCKOUT,
    },
    HubMigration {
        version: 13,
        name: "013_hub_license",
        sql: MIGRATION_013_HUB_LICENSE,
    },
    HubMigration {
        version: 14,
        name: "014_hub_license_node_seed_encryption",
        sql: MIGRATION_014_HUB_LICENSE_NODE_SEED_ENCRYPTION,
    },
];

/// Advisory lock key serializing concurrent `zetik-hub` schema migrations.
///
/// Derived from ASCII `ZTKHMIG1` (`0x5A54_4B48_4D49_4731`) to avoid colliding
/// with application-level advisory locks.
const MIGRATION_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_4D49_4731;

/// Applies all pending embedded PostgreSQL migrations atomically.
///
/// # Errors
///
/// Returns [`HubError::Database`] if acquiring the migration lock or executing any DDL fails.
pub(crate) async fn run_migrations(client: &mut Client) -> Result<Vec<u32>, HubError> {
    let tx = client
        .transaction()
        .await
        .map_err(|err| HubError::Database(format!("begin migration transaction: {err}")))?;

    tx.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&MIGRATION_ADVISORY_LOCK_KEY],
    )
    .await
    .map_err(|err| HubError::Database(format!("acquire migration advisory lock: {err}")))?;

    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )
    .await
    .map_err(|err| HubError::Database(format!("create schema_migrations table: {err}")))?;

    let rows = tx
        .query(
            "SELECT version FROM schema_migrations ORDER BY version",
            &[],
        )
        .await
        .map_err(|err| HubError::Database(format!("query schema_migrations: {err}")))?;

    let mut applied: Vec<u32> = Vec::with_capacity(rows.len());
    for row in rows {
        let ver: i32 = row.get(0);
        let ver_u32 = u32::try_from(ver)
            .map_err(|_| HubError::Database(format!("negative migration version: {ver}")))?;
        applied.push(ver_u32);
    }

    for migration in HUB_MIGRATIONS {
        if applied.contains(&migration.version) {
            continue;
        }
        tx.batch_execute(migration.sql).await.map_err(|err| {
            HubError::Database(format!(
                "apply migration v{} ({}): {err}",
                migration.version, migration.name
            ))
        })?;
        let ver_i32 = i32::try_from(migration.version)
            .map_err(|_| HubError::Database("migration version exceeds i32".to_owned()))?;
        let now = now_rfc3339();
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES ($1, $2, $3)",
            &[&ver_i32, &migration.name, &now],
        )
        .await
        .map_err(|err| {
            HubError::Database(format!(
                "record migration v{} ({}): {err}",
                migration.version, migration.name
            ))
        })?;
        applied.push(migration.version);
    }

    tx.commit()
        .await
        .map_err(|err| HubError::Database(format!("commit migrations: {err}")))?;

    applied.sort_unstable();
    Ok(applied)
}

/// Formats the current UTC wall-clock timestamp as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`).
pub(crate) fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs());
    format_unix_secs_rfc3339(secs)
}

/// Formats `unix_secs` as an RFC 3339 UTC timestamp string.
pub(crate) fn format_unix_secs_rfc3339(unix_secs: u64) -> String {
    let days_since_epoch = unix_secs / 86_400;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar, exact for all u64 days).
    let z = days_since_epoch.cast_signed() + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}
