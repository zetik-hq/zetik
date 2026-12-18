//! Versioned embedded SQL migrations and PostgreSQL 17+ structural DDL parity checks.

// Rust guideline compliant 2026-12-13

use rusqlite::Connection;
use zetik_crypto::compute_content_hash;

use crate::error::EdgeError;

/// One immutable embedded SQL schema migration step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    /// Strictly monotonic migration version starting at `1`.
    pub version: u32,
    /// Human-readable migration name stored in `schema_migrations`.
    pub name: &'static str,
    /// SQL statements executed atomically during migration.
    pub sql: &'static str,
}

/// Canonical `00.1` tables and Epic 1.6 local operational tables.
const EXPECTED_TABLES: &[&str] = &[
    "schema_migrations",
    // Canonical 00.1 domain tables (12)
    "templates",
    "template_commits",
    "fragments",
    "fragment_commits",
    "fragment_dependencies",
    "compliance_approvals",
    "serial_pools",
    "serial_leases",
    "printer_pools",
    "printer_endpoints",
    "print_jobs",
    "print_ledger",
    // Epic 1.6 local operational tables (5)
    "edge_api_keys",
    "edge_admin_users",
    "edge_admin_sessions",
    "edge_watched_folder_rules",
    "edge_mqtt_configs",
    // Epic 1.7 connector pairing & webhook tables (3)
    "edge_pairing_tokens",
    "edge_connector_secrets",
    "edge_odoo_webhooks",
    // Epic 2.1 certified industrial scales (1)
    "edge_scales",
    // Epic 2.1 Zetik Station kiosk operational tables (5)
    "station_operators",
    "station_products",
    "station_work_orders",
    "station_profiles",
    "station_print_jobs",
    // Epic 2.3 shadow campaigns, sinks and captures (3)
    "shadow_campaigns",
    "shadow_sinks",
    "shadow_captures",
    // Epic 3.3 Flight Recorder (1)
    "flight_recorder_frames",
    // Epic 4.1 OT Bridge configuration (3)
    "ot_plc_handshake_profiles",
    "ot_vision_camera_endpoints",
    "ot_vision_escalation_policies",
    // Epic 4.2 ERP Bridge configuration & dedup state (4)
    "erp_connector_profiles",
    "erp_field_mappings",
    "erp_subscription_state",
    "erp_idempotency_dedup",
    // v1.0 OT Bridge durable idempotency replay state (1)
    "ot_idempotency_state",
    // v1.0 RFID ~RV baseline & pending decision persistence (2)
    "rfid_counter_baselines",
    "rfid_pending_decisions",
    // v1.0 paused RFID job continuation state (1)
    "rfid_paused_jobs",
];

/// Migration v1: canonical `00.1` schema and append-only `print_ledger` triggers.
const MIGRATION_001_CANONICAL_SCHEMA: &str = r"
CREATE TABLE templates (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    active_commit_id TEXT,
    status TEXT NOT NULL DEFAULT 'DRAFT' CHECK (status IN ('DRAFT', 'ACTIVE', 'ARCHIVED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE TABLE template_commits (
    id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    content_hash BLOB NOT NULL CHECK (length(content_hash) = 32),
    ir_payload BLOB NOT NULL,
    author_id TEXT NOT NULL,
    commit_message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (template_id, content_hash)
);

CREATE INDEX idx_template_commits_template_id ON template_commits(template_id);

CREATE TABLE fragments (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    active_commit_id TEXT,
    status TEXT NOT NULL DEFAULT 'DRAFT' CHECK (status IN ('DRAFT', 'ACTIVE', 'ARCHIVED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

CREATE TABLE fragment_commits (
    id TEXT PRIMARY KEY,
    fragment_id TEXT NOT NULL REFERENCES fragments(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    content_hash BLOB NOT NULL CHECK (length(content_hash) = 32),
    ir_payload BLOB NOT NULL,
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

CREATE INDEX idx_fragment_dependencies_fragment_commit_id
    ON fragment_dependencies(fragment_commit_id);

CREATE TABLE compliance_approvals (
    id TEXT PRIMARY KEY,
    template_commit_id TEXT NOT NULL REFERENCES template_commits(id) ON DELETE RESTRICT,
    approver_id TEXT NOT NULL,
    approver_role TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('APPROVED', 'REJECTED', 'REVOKED')),
    reason TEXT NOT NULL DEFAULT '',
    suite_id INTEGER NOT NULL,
    signature BLOB NOT NULL,
    verifying_key BLOB NOT NULL,
    signed_at TEXT NOT NULL
);

CREATE INDEX idx_compliance_approvals_template_commit_id
    ON compliance_approvals(template_commit_id);

CREATE TABLE serial_pools (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    name TEXT NOT NULL,
    scheme TEXT NOT NULL,
    prefix TEXT NOT NULL DEFAULT '',
    next_value INTEGER NOT NULL DEFAULT 1,
    max_value INTEGER NOT NULL,
    step INTEGER NOT NULL DEFAULT 1 CHECK (step > 0),
    low_watermark INTEGER NOT NULL DEFAULT 0 CHECK (low_watermark >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, name)
);

CREATE TABLE serial_leases (
    id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL REFERENCES serial_pools(id) ON DELETE RESTRICT,
    edge_node_id TEXT NOT NULL,
    range_start INTEGER NOT NULL,
    range_end INTEGER NOT NULL CHECK (range_end >= range_start),
    cursor INTEGER NOT NULL,
    leased_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'ACTIVE'
        CHECK (status IN ('ACTIVE', 'EXHAUSTED', 'RELEASED', 'EXPIRED'))
);

CREATE INDEX idx_serial_leases_pool_id ON serial_leases(pool_id);

CREATE TABLE printer_pools (
    id TEXT PRIMARY KEY,
    site_id TEXT NOT NULL,
    name TEXT NOT NULL,
    failover_policy TEXT NOT NULL DEFAULT 'ACTIVE_STANDBY'
        CHECK (failover_policy IN ('ACTIVE_STANDBY', 'LOAD_BALANCED')),
    max_in_flight INTEGER NOT NULL DEFAULT 1 CHECK (max_in_flight >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (site_id, name)
);

CREATE TABLE printer_endpoints (
    id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL DEFAULT 9100 CHECK (port BETWEEN 1 AND 65535),
    protocol TEXT NOT NULL CHECK (protocol IN ('ZPL', 'ESC_LABEL', 'TSPL', 'SBPL', 'IPL', 'PDF', 'RAW')),
    role TEXT NOT NULL DEFAULT 'PRIMARY'
        CHECK (role IN ('PRIMARY', 'STANDBY_FAILOVER', 'LOAD_BALANCED')),
    dpi INTEGER NOT NULL DEFAULT 203 CHECK (dpi > 0),
    head_odometer_um INTEGER NOT NULL DEFAULT 0 CHECK (head_odometer_um >= 0),
    head_max_um INTEGER NOT NULL DEFAULT 50000000000 CHECK (head_max_um > 0),
    status TEXT NOT NULL DEFAULT 'ONLINE'
        CHECK (status IN ('ONLINE', 'DEGRADED', 'OFFLINE', 'FAULT')),
    last_seen_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (pool_id, name)
);

CREATE INDEX idx_printer_endpoints_pool_id ON printer_endpoints(pool_id);

CREATE TABLE print_jobs (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    payload_hash BLOB NOT NULL CHECK (length(payload_hash) = 32),
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    printer_endpoint_id TEXT REFERENCES printer_endpoints(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    printed_count INTEGER NOT NULL DEFAULT 0 CHECK (printed_count >= 0),
    status TEXT NOT NULL DEFAULT 'QUEUED'
        CHECK (status IN ('QUEUED', 'DISPATCHING', 'COMPLETED', 'FAILED', 'CANCELLED')),
    source TEXT NOT NULL DEFAULT 'REST'
        CHECK (source IN ('REST', 'WATCHED_FOLDER', 'MQTT', 'CLI', 'UI')),
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_print_jobs_pool_status ON print_jobs(pool_id, status);

CREATE TABLE print_ledger (
    seq_no INTEGER PRIMARY KEY,
    event_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    job_id TEXT,
    actor_id TEXT NOT NULL,
    payload_cbor BLOB NOT NULL,
    prev_entry_hash BLOB NOT NULL CHECK (length(prev_entry_hash) = 64),
    entry_hash BLOB NOT NULL CHECK (length(entry_hash) = 64),
    seal_suite_id INTEGER,
    seal_signature BLOB,
    seal_verifying_key BLOB
);

CREATE INDEX idx_print_ledger_job_id ON print_ledger(job_id);
CREATE INDEX idx_print_ledger_event_type ON print_ledger(event_type);

CREATE TRIGGER trg_print_ledger_no_update
BEFORE UPDATE ON print_ledger
BEGIN
    SELECT RAISE(ABORT, 'print_ledger is strictly append-only: UPDATE is forbidden');
END;

CREATE TRIGGER trg_print_ledger_no_delete
BEFORE DELETE ON print_ledger
BEGIN
    SELECT RAISE(ABORT, 'print_ledger is strictly append-only: DELETE is forbidden');
END;
";

/// Migration v2: local Epic 1.6 operational tables for keys, sessions, watched folders, and MQTT.
const MIGRATION_002_LOCAL_OPERATIONAL: &str = r"
CREATE TABLE edge_api_keys (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    key_prefix TEXT NOT NULL,
    key_hash BLOB NOT NULL UNIQUE CHECK (length(key_hash) = 32),
    scope TEXT NOT NULL CHECK (scope IN ('print', 'supervise', 'admin')),
    revoked_at TEXT,
    expires_at TEXT,
    last_used_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE edge_admin_sessions (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL,
    token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT,
    last_seen_at TEXT NOT NULL
);

CREATE INDEX idx_edge_admin_sessions_username ON edge_admin_sessions(username);

CREATE TABLE edge_watched_folder_rules (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    directory_path TEXT NOT NULL,
    file_format TEXT NOT NULL CHECK (file_format IN ('CSV', 'XML', 'TXT')),
    template_id TEXT NOT NULL,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    field_mapping_json TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE edge_mqtt_configs (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    broker_host TEXT NOT NULL,
    broker_port INTEGER NOT NULL DEFAULT 1883 CHECK (broker_port BETWEEN 1 AND 65535),
    client_id TEXT NOT NULL,
    use_tls INTEGER NOT NULL DEFAULT 0 CHECK (use_tls IN (0, 1)),
    subscribe_topic TEXT NOT NULL,
    telemetry_topic TEXT NOT NULL,
    qos INTEGER NOT NULL DEFAULT 1 CHECK (qos IN (0, 1, 2)),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

/// Migration v3: local administrator credentials for initial bootstrap and session login.
const MIGRATION_003_EDGE_ADMIN_USERS: &str = r"
CREATE TABLE edge_admin_users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_salt BLOB NOT NULL CHECK (length(password_salt) = 16),
    password_hash BLOB NOT NULL CHECK (length(password_hash) = 32),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

/// Migration v4: UNS site identifier and events topic template on `edge_mqtt_configs`.
const MIGRATION_004_EDGE_MQTT_UNS_TOPICS: &str = r"
ALTER TABLE edge_mqtt_configs
    ADD COLUMN site_id TEXT NOT NULL DEFAULT 'site-local';

ALTER TABLE edge_mqtt_configs
    ADD COLUMN events_topic TEXT NOT NULL DEFAULT 'zetik/{site}/{pool}/events';
";

/// Migration v5: unique nullable `idempotency_key` column on `print_ledger`.
const MIGRATION_005_PRINT_LEDGER_IDEMPOTENCY_KEY: &str = r"
ALTER TABLE print_ledger
    ADD COLUMN idempotency_key TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_print_ledger_idempotency_key
    ON print_ledger(idempotency_key)
    WHERE idempotency_key IS NOT NULL;
";

/// Migration v6: `connector` API key scope and single-use `edge_pairing_tokens` table.
const MIGRATION_006_CONNECTOR_SCOPE_AND_PAIRING: &str = r"
ALTER TABLE edge_api_keys RENAME TO edge_api_keys_v2;

CREATE TABLE edge_api_keys (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    key_prefix TEXT NOT NULL,
    key_hash BLOB NOT NULL UNIQUE CHECK (length(key_hash) = 32),
    scope TEXT NOT NULL CHECK (scope IN ('print', 'supervise', 'connector', 'admin')),
    revoked_at TEXT,
    expires_at TEXT,
    last_used_at TEXT,
    created_at TEXT NOT NULL
);

INSERT INTO edge_api_keys (
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
)
SELECT
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
FROM edge_api_keys_v2;

DROP TABLE edge_api_keys_v2;

CREATE TABLE edge_pairing_tokens (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    edge_url TEXT NOT NULL,
    relay_url TEXT,
    node_id TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    consumed_at TEXT
);

CREATE INDEX idx_edge_pairing_tokens_expires ON edge_pairing_tokens(expires_at_ms);
";

/// Migration v7: persisted connector webhook secrets and Odoo webhook registrations.
const MIGRATION_007_ODOO_WEBHOOKS: &str = r"
CREATE TABLE edge_connector_secrets (
    api_key_id TEXT PRIMARY KEY REFERENCES edge_api_keys(id) ON DELETE CASCADE,
    webhook_secret TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE edge_odoo_webhooks (
    id TEXT PRIMARY KEY,
    api_key_id TEXT UNIQUE REFERENCES edge_api_keys(id) ON DELETE CASCADE,
    callback_url TEXT NOT NULL,
    allowed_origins_json TEXT NOT NULL DEFAULT '[]',
    webhook_secret TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

/// Migration v9: `station` API key scope and Zetik Station operational tables.
const MIGRATION_009_STATION_CORE: &str = r#"
CREATE TABLE edge_api_keys_bak (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    key_hash BLOB NOT NULL,
    scope TEXT NOT NULL,
    revoked_at TEXT,
    expires_at TEXT,
    last_used_at TEXT,
    created_at TEXT NOT NULL
);

INSERT INTO edge_api_keys_bak (
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
)
SELECT
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
FROM edge_api_keys;

CREATE TABLE edge_connector_secrets_bak (
    api_key_id TEXT PRIMARY KEY,
    webhook_secret TEXT NOT NULL,
    created_at TEXT NOT NULL
);

INSERT INTO edge_connector_secrets_bak (api_key_id, webhook_secret, created_at)
SELECT api_key_id, webhook_secret, created_at FROM edge_connector_secrets;

CREATE TABLE edge_odoo_webhooks_bak (
    id TEXT PRIMARY KEY,
    api_key_id TEXT,
    callback_url TEXT NOT NULL,
    allowed_origins_json TEXT NOT NULL,
    webhook_secret TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO edge_odoo_webhooks_bak (
    id, api_key_id, callback_url, allowed_origins_json, webhook_secret, enabled, created_at, updated_at
)
SELECT
    id, api_key_id, callback_url, allowed_origins_json, webhook_secret, enabled, created_at, updated_at
FROM edge_odoo_webhooks;

DROP TABLE edge_odoo_webhooks;
DROP TABLE edge_connector_secrets;
DROP TABLE edge_api_keys;

CREATE TABLE edge_api_keys (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    key_prefix TEXT NOT NULL,
    key_hash BLOB NOT NULL UNIQUE CHECK (length(key_hash) = 32),
    scope TEXT NOT NULL CHECK (scope IN ('print', 'supervise', 'connector', 'station', 'admin')),
    revoked_at TEXT,
    expires_at TEXT,
    last_used_at TEXT,
    created_at TEXT NOT NULL
);

INSERT INTO edge_api_keys (
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
)
SELECT
    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
FROM edge_api_keys_bak;

CREATE TABLE edge_connector_secrets (
    api_key_id TEXT PRIMARY KEY REFERENCES edge_api_keys(id) ON DELETE CASCADE,
    webhook_secret TEXT NOT NULL,
    created_at TEXT NOT NULL
);

INSERT INTO edge_connector_secrets (api_key_id, webhook_secret, created_at)
SELECT api_key_id, webhook_secret, created_at FROM edge_connector_secrets_bak;

CREATE TABLE edge_odoo_webhooks (
    id TEXT PRIMARY KEY,
    api_key_id TEXT UNIQUE REFERENCES edge_api_keys(id) ON DELETE CASCADE,
    callback_url TEXT NOT NULL,
    allowed_origins_json TEXT NOT NULL DEFAULT '[]',
    webhook_secret TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO edge_odoo_webhooks (
    id, api_key_id, callback_url, allowed_origins_json, webhook_secret, enabled, created_at, updated_at
)
SELECT
    id, api_key_id, callback_url, allowed_origins_json, webhook_secret, enabled, created_at, updated_at
FROM edge_odoo_webhooks_bak;

DROP TABLE edge_odoo_webhooks_bak;
DROP TABLE edge_connector_secrets_bak;
DROP TABLE edge_api_keys_bak;

CREATE TABLE station_operators (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    badge_hash BLOB NOT NULL UNIQUE CHECK (length(badge_hash) = 32),
    pin_salt BLOB CHECK (pin_salt IS NULL OR length(pin_salt) = 16),
    pin_hash BLOB CHECK (pin_hash IS NULL OR length(pin_hash) = 32),
    role TEXT NOT NULL DEFAULT 'OPERATOR' CHECK (role IN ('OPERATOR', 'OPERATOR_REPRINT', 'SUPERVISOR')),
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE station_products (
    id TEXT PRIMARY KEY,
    sku TEXT NOT NULL UNIQUE,
    gtin TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    min_target_mg INTEGER,
    max_target_mg INTEGER,
    photo_mime TEXT,
    photo_bytes BLOB CHECK (photo_bytes IS NULL OR length(photo_bytes) <= 524288),
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE station_work_orders (
    id TEXT PRIMARY KEY,
    of_number TEXT NOT NULL UNIQUE,
    product_id TEXT NOT NULL REFERENCES station_products(id) ON DELETE RESTRICT,
    locked_lot TEXT NOT NULL,
    target_quantity INTEGER NOT NULL DEFAULT 1 CHECK (target_quantity >= 1),
    printed_quantity INTEGER NOT NULL DEFAULT 0 CHECK (printed_quantity >= 0),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('QUEUED', 'ACTIVE', 'COMPLETED', 'CANCELLED')),
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_station_work_orders_product_id ON station_work_orders(product_id);

CREATE TABLE station_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    scale_id TEXT,
    auto_print_config_json TEXT NOT NULL DEFAULT '{}',
    match_verify_config_json TEXT NOT NULL DEFAULT '{}',
    allow_remote_tare_zero INTEGER NOT NULL DEFAULT 0 CHECK (allow_remote_tare_zero IN (0, 1)),
    reprint_reasons_json TEXT NOT NULL DEFAULT '["DAMAGED_LABEL","ROLL_CHANGE","PRINT_DEFECT","PEEL_ERROR","OTHER"]',
    max_reprints_per_job INTEGER,
    visible_fields_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// Ordered list of embedded schema migrations applied to `zetik-edge` SQLite databases.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "001_canonical_00_1_schema",
        sql: MIGRATION_001_CANONICAL_SCHEMA,
    },
    Migration {
        version: 2,
        name: "002_epic_1_6_local_operational",
        sql: MIGRATION_002_LOCAL_OPERATIONAL,
    },
    Migration {
        version: 3,
        name: "003_edge_admin_users",
        sql: MIGRATION_003_EDGE_ADMIN_USERS,
    },
    Migration {
        version: 4,
        name: "004_edge_mqtt_uns_topics",
        sql: MIGRATION_004_EDGE_MQTT_UNS_TOPICS,
    },
    Migration {
        version: 5,
        name: "005_print_ledger_idempotency_key",
        sql: MIGRATION_005_PRINT_LEDGER_IDEMPOTENCY_KEY,
    },
    Migration {
        version: 6,
        name: "006_connector_scope_and_pairing",
        sql: MIGRATION_006_CONNECTOR_SCOPE_AND_PAIRING,
    },
    Migration {
        version: 7,
        name: "007_odoo_webhooks_and_secrets",
        sql: MIGRATION_007_ODOO_WEBHOOKS,
    },
    Migration {
        version: 8,
        name: "008_edge_scales",
        sql: MIGRATION_008_EDGE_SCALES,
    },
    Migration {
        version: 9,
        name: "009_station_core",
        sql: MIGRATION_009_STATION_CORE,
    },
    Migration {
        version: 10,
        name: "010_station_reprint_jobs",
        sql: MIGRATION_010_STATION_REPRINT_JOBS,
    },
    Migration {
        version: 11,
        name: "011_printer_rfid_calibration",
        sql: MIGRATION_011_PRINTER_RFID_CALIBRATION,
    },
    Migration {
        version: 12,
        name: "012_print_job_paused_status",
        sql: MIGRATION_012_PRINT_JOB_PAUSED_STATUS,
    },
    Migration {
        version: 13,
        name: "013_shadow_campaigns",
        sql: MIGRATION_013_SHADOW_CAMPAIGNS,
    },
    Migration {
        version: 14,
        name: "014_shadow_campaign_folder_and_purge",
        sql: MIGRATION_014_SHADOW_CAMPAIGN_FOLDER_AND_PURGE,
    },
    Migration {
        version: 15,
        name: "015_shadow_campaign_folder_dpi",
        sql: MIGRATION_015_SHADOW_CAMPAIGN_FOLDER_DPI,
    },
    Migration {
        version: 16,
        name: "016_sha512_lifecycle_state_and_hub_pools",
        sql: MIGRATION_016_SHA512_LIFECYCLE_AND_HUB_POOLS,
    },
    Migration {
        version: 17,
        name: "017_flight_recorder_frames",
        sql: MIGRATION_017_FLIGHT_RECORDER_FRAMES,
    },
    Migration {
        version: 18,
        name: "018_printer_print_offsets",
        sql: MIGRATION_018_PRINTER_PRINT_OFFSETS,
    },
    Migration {
        version: 19,
        name: "019_applied_zfix_patches",
        sql: MIGRATION_019_APPLIED_ZFIX_PATCHES,
    },
    Migration {
        version: 20,
        name: "020_ot_bridge_schema",
        sql: MIGRATION_020_OT_BRIDGE_SCHEMA,
    },
    Migration {
        version: 21,
        name: "021_erp_bridge_schema",
        sql: MIGRATION_021_ERP_BRIDGE_SCHEMA,
    },
    Migration {
        version: 22,
        name: "022_ot_idempotency_state",
        sql: MIGRATION_022_OT_IDEMPOTENCY_STATE,
    },
    Migration {
        version: 23,
        name: "023_rfid_reconciliation_state",
        sql: MIGRATION_023_RFID_RECONCILIATION_STATE,
    },
    Migration {
        version: 24,
        name: "024_rfid_paused_jobs",
        sql: MIGRATION_024_RFID_PAUSED_JOBS,
    },
    Migration {
        version: 25,
        name: "025_modbus_server_protocol",
        sql: MIGRATION_025_MODBUS_SERVER_PROTOCOL,
    },
];

/// Migration v25: allows `MODBUS_SERVER` in `ot_plc_handshake_profiles.protocol`
/// and `print_jobs.source`.
const MIGRATION_025_MODBUS_SERVER_PROTOCOL: &str = r"
CREATE TABLE print_jobs_v25 (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    payload_hash BLOB NOT NULL CHECK (length(payload_hash) = 32),
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    printer_endpoint_id TEXT REFERENCES printer_endpoints(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    printed_count INTEGER NOT NULL DEFAULT 0 CHECK (printed_count >= 0),
    status TEXT NOT NULL DEFAULT 'QUEUED'
        CHECK (status IN ('QUEUED', 'DISPATCHING', 'PAUSED', 'COMPLETED', 'FAILED', 'CANCELLED')),
    source TEXT NOT NULL DEFAULT 'REST'
        CHECK (source IN (
            'REST', 'WATCHED_FOLDER', 'MQTT', 'CLI', 'UI',
            'OPC_UA', 'MODBUS', 'MODBUS_SERVER', 'SPARKPLUG_B', 'ERP'
        )),
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO print_jobs_v25 (
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
)
SELECT
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
FROM print_jobs;

DROP TABLE print_jobs;
ALTER TABLE print_jobs_v25 RENAME TO print_jobs;
CREATE INDEX idx_print_jobs_pool_status ON print_jobs(pool_id, status);

CREATE TABLE ot_plc_handshake_profiles_v25 (
    id TEXT PRIMARY KEY,
    line_id TEXT NOT NULL UNIQUE,
    protocol TEXT NOT NULL CHECK (protocol IN ('OPC_UA', 'MODBUS', 'MODBUS_SERVER', 'SPARKPLUG_B')),
    endpoint_url TEXT NOT NULL,
    pool_id TEXT REFERENCES printer_pools(id) ON DELETE RESTRICT,
    profile_json TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO ot_plc_handshake_profiles_v25 (
    id, line_id, protocol, endpoint_url, pool_id, profile_json, enabled, created_at, updated_at
)
SELECT
    id, line_id, protocol, endpoint_url, pool_id, profile_json, enabled, created_at, updated_at
FROM ot_plc_handshake_profiles;

DROP TABLE ot_plc_handshake_profiles;
ALTER TABLE ot_plc_handshake_profiles_v25 RENAME TO ot_plc_handshake_profiles;
";

/// Migration v24: durable paused RFID job continuation state for authorized operator resume.
const MIGRATION_024_RFID_PAUSED_JOBS: &str = r"
CREATE TABLE rfid_paused_jobs (
    job_id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL,
    printer_id TEXT,
    paused_sequence INTEGER NOT NULL CHECK (paused_sequence >= 0),
    total_labels INTEGER NOT NULL CHECK (total_labels >= 0),
    confirmed_count INTEGER NOT NULL CHECK (confirmed_count >= 0),
    void_count INTEGER NOT NULL CHECK (void_count >= 0),
    consecutive_voids INTEGER NOT NULL CHECK (consecutive_voids >= 0),
    next_sscc TEXT,
    pause_reason TEXT NOT NULL,
    serials_released INTEGER NOT NULL DEFAULT 0 CHECK (serials_released IN (0, 1)),
    continuation_json TEXT NOT NULL,
    paused_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_rfid_paused_jobs_pool_id ON rfid_paused_jobs(pool_id, paused_at);
";

/// Migration v23: durable per-printer `~RV` baselines and pending RFID reconciliation decisions.
const MIGRATION_023_RFID_RECONCILIATION_STATE: &str = r"
CREATE TABLE rfid_counter_baselines (
    printer_id TEXT PRIMARY KEY,
    valid_count INTEGER NOT NULL CHECK (valid_count >= 0),
    void_count INTEGER NOT NULL CHECK (void_count >= 0),
    updated_at TEXT NOT NULL
);

CREATE TABLE rfid_pending_decisions (
    decision_id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL,
    pool_id TEXT NOT NULL,
    printer_id TEXT,
    sequence INTEGER NOT NULL CHECK (sequence >= 0),
    sscc TEXT,
    intended_epc TEXT NOT NULL,
    expected_valid INTEGER CHECK (expected_valid IS NULL OR expected_valid >= 0),
    expected_void INTEGER CHECK (expected_void IS NULL OR expected_void >= 0),
    observed_valid INTEGER CHECK (observed_valid IS NULL OR observed_valid >= 0),
    observed_void INTEGER CHECK (observed_void IS NULL OR observed_void >= 0),
    status TEXT NOT NULL DEFAULT 'PENDING'
        CHECK (status IN ('PENDING', 'CONFIRMED', 'VOIDED')),
    continuation_json TEXT,
    resolved_by TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    resolved_at TEXT,
    CHECK ((expected_valid IS NULL) = (expected_void IS NULL)),
    CHECK ((observed_valid IS NULL) = (observed_void IS NULL))
);

CREATE INDEX idx_rfid_pending_decisions_status ON rfid_pending_decisions(status, decision_id);
CREATE INDEX idx_rfid_pending_decisions_job_id ON rfid_pending_decisions(job_id);
";

/// Migration v22: durable per-line OT idempotency replay state for restarts and HA failover.
const MIGRATION_022_OT_IDEMPOTENCY_STATE: &str = r"
CREATE TABLE ot_idempotency_state (
    line_id TEXT PRIMARY KEY,
    session_epoch INTEGER NOT NULL CHECK (session_epoch >= 0),
    last_trigger_seq INTEGER CHECK (last_trigger_seq IS NULL OR last_trigger_seq >= 0),
    pending_trigger_seq INTEGER CHECK (pending_trigger_seq IS NULL OR pending_trigger_seq >= 0),
    last_outcome_json TEXT,
    updated_at TEXT NOT NULL
);
";

/// Migration versions that rebuild referenced tables, so they run with foreign keys off.
const FOREIGN_KEYS_OFF_REBUILDS: &[u32] = &[20, 25];

/// Migration v21: ERP Bridge non-secret configuration, subscription state, and dedup tables (EPIC 4.2).
///
/// Leaves `print_jobs` untouched (`source = 'ERP'` was already added by migration v20)
/// and never stores plaintext credentials in SQLite.
const MIGRATION_021_ERP_BRIDGE_SCHEMA: &str = r"
CREATE TABLE erp_connector_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    connector_kind TEXT NOT NULL CHECK (connector_kind IN (
        'SAP_IDOC', 'SAP_BC_XOM', 'DYNAMICS_BC', 'DYNAMICS_FSCM', 'SAGE_X3'
    )),
    transport_mode TEXT NOT NULL CHECK (transport_mode IN (
        'IDOC_XML_HTTP', 'BC_XOM_CLI', 'ODATA_V4',
        'CLASSIC_SOAP', 'SYRACUSE_REST', 'XTREM_GRAPHQL'
    )),
    endpoint_url TEXT NOT NULL,
    callback_url TEXT,
    secret_env_ref TEXT,
    options_json TEXT NOT NULL DEFAULT '{}',
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_erp_connector_profiles_kind ON erp_connector_profiles(connector_kind);

CREATE TABLE erp_field_mappings (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL REFERENCES erp_connector_profiles(id) ON DELETE CASCADE,
    document_type TEXT NOT NULL,
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    rules_json TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (profile_id, document_type)
);

CREATE INDEX idx_erp_field_mappings_profile ON erp_field_mappings(profile_id);

CREATE TABLE erp_subscription_state (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL REFERENCES erp_connector_profiles(id) ON DELETE CASCADE,
    subscription_id TEXT NOT NULL,
    resource TEXT NOT NULL,
    notification_url TEXT NOT NULL,
    client_state_ref TEXT,
    expiration_date_time TEXT NOT NULL,
    last_renewed_at TEXT,
    last_renewal_status TEXT NOT NULL DEFAULT 'ACTIVE'
        CHECK (last_renewal_status IN ('ACTIVE', 'RENEWING', 'FAILED', 'EXPIRED')),
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (profile_id, subscription_id)
);

CREATE INDEX idx_erp_subscription_state_expiry
    ON erp_subscription_state(expiration_date_time);

CREATE TABLE erp_idempotency_dedup (
    profile_id TEXT NOT NULL REFERENCES erp_connector_profiles(id) ON DELETE CASCADE,
    dedup_key TEXT NOT NULL,
    job_id TEXT NOT NULL REFERENCES print_jobs(id) ON DELETE CASCADE,
    external_ref TEXT,
    created_at TEXT NOT NULL,
    PRIMARY KEY (profile_id, dedup_key)
);

CREATE INDEX idx_erp_idempotency_dedup_job ON erp_idempotency_dedup(job_id);
";

/// Migration v20: OT Bridge schema (EPIC 4.1).
///
/// Rebuilds `printer_endpoints` (adds `last_vision_grade` and the `CODER_*`
/// protocols) and `print_jobs` (adds the OT and ERP job sources), then creates
/// the PLC Handshake Profile, vision camera and escalation policy tables.
const MIGRATION_020_OT_BRIDGE_SCHEMA: &str = r"
CREATE TABLE printer_endpoints_v20 (
    id TEXT PRIMARY KEY,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL DEFAULT 9100 CHECK (port BETWEEN 1 AND 65535),
    protocol TEXT NOT NULL CHECK (protocol IN (
        'ZPL', 'ESC_LABEL', 'TSPL', 'SBPL', 'IPL', 'PDF', 'RAW',
        'CODER_DOMINO', 'CODER_MARKEM', 'CODER_VIDEOJET'
    )),
    role TEXT NOT NULL DEFAULT 'PRIMARY'
        CHECK (role IN ('PRIMARY', 'STANDBY_FAILOVER', 'LOAD_BALANCED')),
    dpi INTEGER NOT NULL DEFAULT 203 CHECK (dpi > 0),
    head_odometer_um INTEGER NOT NULL DEFAULT 0 CHECK (head_odometer_um >= 0),
    head_max_um INTEGER NOT NULL DEFAULT 50000000000 CHECK (head_max_um > 0),
    status TEXT NOT NULL DEFAULT 'ONLINE'
        CHECK (status IN ('ONLINE', 'DEGRADED', 'OFFLINE', 'FAULT')),
    last_seen_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    rfid_capable INTEGER NOT NULL DEFAULT 0 CHECK (rfid_capable IN (0, 1)),
    rfid_max_attempts INTEGER NOT NULL DEFAULT 3
        CHECK (rfid_max_attempts BETWEEN 1 AND 10),
    rfid_void_length_dots INTEGER
        CHECK (rfid_void_length_dots IS NULL OR rfid_void_length_dots > 0),
    rfid_write_power INTEGER
        CHECK (rfid_write_power IS NULL OR rfid_write_power BETWEEN 0 AND 30),
    rfid_encode_position TEXT,
    rfid_max_consecutive_voids INTEGER NOT NULL DEFAULT 3
        CHECK (rfid_max_consecutive_voids >= 1),
    offset_x_um INTEGER NOT NULL DEFAULT 0
        CHECK (offset_x_um BETWEEN -50000 AND 50000),
    offset_y_um INTEGER NOT NULL DEFAULT 0
        CHECK (offset_y_um BETWEEN -50000 AND 50000),
    last_vision_grade TEXT
        CHECK (last_vision_grade IS NULL OR last_vision_grade IN ('A', 'B', 'C', 'D', 'F')),
    UNIQUE (pool_id, name)
);

INSERT INTO printer_endpoints_v20 (
    id, pool_id, name, host, port, protocol, role, dpi, head_odometer_um, head_max_um,
    status, last_seen_at, created_at, updated_at, rfid_capable, rfid_max_attempts,
    rfid_void_length_dots, rfid_write_power, rfid_encode_position,
    rfid_max_consecutive_voids, offset_x_um, offset_y_um
)
SELECT
    id, pool_id, name, host, port, protocol, role, dpi, head_odometer_um, head_max_um,
    status, last_seen_at, created_at, updated_at, rfid_capable, rfid_max_attempts,
    rfid_void_length_dots, rfid_write_power, rfid_encode_position,
    rfid_max_consecutive_voids, offset_x_um, offset_y_um
FROM printer_endpoints;

DROP TABLE printer_endpoints;
ALTER TABLE printer_endpoints_v20 RENAME TO printer_endpoints;
CREATE INDEX idx_printer_endpoints_pool_id ON printer_endpoints(pool_id);

CREATE TABLE print_jobs_v20 (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    payload_hash BLOB NOT NULL CHECK (length(payload_hash) = 32),
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    printer_endpoint_id TEXT REFERENCES printer_endpoints(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    printed_count INTEGER NOT NULL DEFAULT 0 CHECK (printed_count >= 0),
    status TEXT NOT NULL DEFAULT 'QUEUED'
        CHECK (status IN ('QUEUED', 'DISPATCHING', 'PAUSED', 'COMPLETED', 'FAILED', 'CANCELLED')),
    source TEXT NOT NULL DEFAULT 'REST'
        CHECK (source IN (
            'REST', 'WATCHED_FOLDER', 'MQTT', 'CLI', 'UI',
            'OPC_UA', 'MODBUS', 'SPARKPLUG_B', 'ERP'
        )),
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO print_jobs_v20 (
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
)
SELECT
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
FROM print_jobs;

DROP TABLE print_jobs;
ALTER TABLE print_jobs_v20 RENAME TO print_jobs;
CREATE INDEX idx_print_jobs_pool_status ON print_jobs(pool_id, status);

CREATE TABLE ot_plc_handshake_profiles (
    id TEXT PRIMARY KEY,
    line_id TEXT NOT NULL UNIQUE,
    protocol TEXT NOT NULL CHECK (protocol IN ('OPC_UA', 'MODBUS', 'SPARKPLUG_B')),
    endpoint_url TEXT NOT NULL,
    pool_id TEXT REFERENCES printer_pools(id) ON DELETE RESTRICT,
    profile_json TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE ot_vision_camera_endpoints (
    id TEXT PRIMARY KEY,
    line_id TEXT NOT NULL,
    name TEXT NOT NULL,
    vendor TEXT NOT NULL
        CHECK (vendor IN ('COGNEX', 'KEYENCE', 'SICK_COLA_A', 'SICK_COLA_B', 'DATALOGIC')),
    host TEXT NOT NULL,
    port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    printer_endpoint_id TEXT REFERENCES printer_endpoints(id) ON DELETE RESTRICT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (line_id, name)
);

CREATE INDEX idx_ot_vision_camera_endpoints_line ON ot_vision_camera_endpoints(line_id);

CREATE TABLE ot_vision_escalation_policies (
    line_id TEXT PRIMARY KEY,
    grade_c_action TEXT NOT NULL DEFAULT 'WARN_ONLY'
        CHECK (grade_c_action IN ('WARN_ONLY', 'PAUSE_LINE', 'EJECT_CARTON')),
    diverter_enabled INTEGER NOT NULL DEFAULT 0 CHECK (diverter_enabled IN (0, 1)),
    failover_after_consecutive_failures INTEGER NOT NULL DEFAULT 3
        CHECK (failover_after_consecutive_failures BETWEEN 1 AND 255),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

/// Migration v19: SHA-512 digests of applied `.zfix` files, so a signed patch applies once.
const MIGRATION_019_APPLIED_ZFIX_PATCHES: &str = r"
CREATE TABLE applied_zfix_patches (
    digest_sha512 BLOB PRIMARY KEY CHECK (length(digest_sha512) = 64),
    patch_id TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    ledger_seq_no INTEGER NOT NULL,
    applied_at TEXT NOT NULL
);
";

/// Migration v18: per-printer print origin offsets in micrometers, tunable by `.zfix` patches.
const MIGRATION_018_PRINTER_PRINT_OFFSETS: &str = r"
ALTER TABLE printer_endpoints
    ADD COLUMN offset_x_um INTEGER NOT NULL DEFAULT 0
        CHECK (offset_x_um BETWEEN -50000 AND 50000);
ALTER TABLE printer_endpoints
    ADD COLUMN offset_y_um INTEGER NOT NULL DEFAULT 0
        CHECK (offset_y_um BETWEEN -50000 AND 50000);
";

/// Migration v17: bounded Flight Recorder ring of canonical CBOR frames (EPIC 3.3).
const MIGRATION_017_FLIGHT_RECORDER_FRAMES: &str = r"
CREATE TABLE flight_recorder_frames (
    seq INTEGER PRIMARY KEY,
    recorded_at TEXT NOT NULL,
    frame_cbor BLOB NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0)
);
";

/// Migration v16: align `templates`/`fragments` on `lifecycle_state`, upgrade commits to 64-byte `SHA-512`, and add `serial_pools.hub_managed`.
const MIGRATION_016_SHA512_LIFECYCLE_AND_HUB_POOLS: &str = r"
CREATE TABLE templates_v15_bak (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    active_commit_id TEXT,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO templates_v15_bak (
    id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at
)
SELECT
    id,
    tenant_id,
    slug,
    name,
    description,
    active_commit_id,
    CASE status
        WHEN 'ACTIVE' THEN 'APPROVED_PROD'
        WHEN 'ARCHIVED' THEN 'RETIRED'
        ELSE 'DRAFT'
    END,
    created_at,
    updated_at
FROM templates;

DROP TABLE templates;

CREATE TABLE templates (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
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

INSERT INTO templates (
    id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at
)
SELECT
    id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at
FROM templates_v15_bak;

DROP TABLE templates_v15_bak;

DROP TABLE template_commits;

CREATE TABLE template_commits (
    id TEXT PRIMARY KEY,
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    content_hash BLOB NOT NULL CHECK (length(content_hash) = 64),
    ir_payload BLOB NOT NULL,
    author_id TEXT NOT NULL,
    commit_message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (template_id, content_hash)
);

CREATE INDEX idx_template_commits_template_id ON template_commits(template_id);

CREATE TABLE fragments_v15_bak (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    active_commit_id TEXT,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO fragments_v15_bak (
    id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
)
SELECT
    id,
    tenant_id,
    slug,
    name,
    active_commit_id,
    CASE status
        WHEN 'ACTIVE' THEN 'APPROVED_PROD'
        WHEN 'ARCHIVED' THEN 'RETIRED'
        ELSE 'DRAFT'
    END,
    created_at,
    updated_at
FROM fragments;

DROP TABLE fragments;

CREATE TABLE fragments (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    active_commit_id TEXT,
    lifecycle_state TEXT NOT NULL DEFAULT 'DRAFT'
        CHECK (lifecycle_state IN ('DRAFT', 'QA_REVIEW', 'APPROVED_PROD', 'RETIRED')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, slug)
);

INSERT INTO fragments (
    id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
)
SELECT
    id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
FROM fragments_v15_bak;

DROP TABLE fragments_v15_bak;

DROP TABLE fragment_commits;

CREATE TABLE fragment_commits (
    id TEXT PRIMARY KEY,
    fragment_id TEXT NOT NULL REFERENCES fragments(id) ON DELETE RESTRICT,
    parent_commit_id TEXT REFERENCES fragment_commits(id) ON DELETE RESTRICT,
    content_hash BLOB NOT NULL CHECK (length(content_hash) = 64),
    ir_payload BLOB NOT NULL,
    author_id TEXT NOT NULL,
    commit_message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (fragment_id, content_hash)
);

CREATE INDEX idx_fragment_commits_fragment_id ON fragment_commits(fragment_id);

ALTER TABLE serial_pools
    ADD COLUMN hub_managed INTEGER NOT NULL DEFAULT 0 CHECK (hub_managed IN (0, 1));
";

/// Migration v15: print density of the files dropped in a campaign's watched folder.
///
/// A dropped file does not declare its density, so the campaign does, as a sink does
/// for the streams it receives.
const MIGRATION_015_SHADOW_CAMPAIGN_FOLDER_DPI: &str = r"
ALTER TABLE shadow_campaigns
    ADD COLUMN watched_folder_dpi INTEGER NOT NULL DEFAULT 203 CHECK (watched_folder_dpi > 0);
";

/// Migration v14: watched folder of a shadow campaign and the instant its raw streams
/// were purged.
///
/// `raw_purged_at` stays `NULL` until the purge runs; capture rows are never deleted.
const MIGRATION_014_SHADOW_CAMPAIGN_FOLDER_AND_PURGE: &str = r"
ALTER TABLE shadow_campaigns ADD COLUMN watched_folder TEXT;
ALTER TABLE shadow_campaigns ADD COLUMN raw_purged_at TEXT;
";

/// Migration v13: shadow campaigns, their sinks, and the captures they receive.
///
/// `shadow_captures.sink_id` is nullable so a capture can come from a source other
/// than a TCP sink. `verdict` stays `NULL` until a comparison fills it.
const MIGRATION_013_SHADOW_CAMPAIGNS: &str = r"
CREATE TABLE shadow_campaigns (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    site_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'OPEN' CHECK (status IN ('OPEN', 'CLOSED')),
    size_cap_bytes INTEGER NOT NULL CHECK (size_cap_bytes > 0),
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    capture_stopped_at TEXT
);

CREATE INDEX idx_shadow_campaigns_status ON shadow_campaigns(status);

CREATE TABLE shadow_sinks (
    id TEXT PRIMARY KEY,
    campaign_id TEXT NOT NULL REFERENCES shadow_campaigns(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    tcp_port INTEGER NOT NULL CHECK (tcp_port BETWEEN 1 AND 65535),
    dpi INTEGER NOT NULL CHECK (dpi > 0),
    language TEXT NOT NULL CHECK (language IN ('ZPL', 'TSPL')),
    reply_mode TEXT NOT NULL CHECK (reply_mode IN ('READY_STATUS', 'NEVER_REPLY')),
    created_at TEXT NOT NULL
);

CREATE INDEX idx_shadow_sinks_campaign ON shadow_sinks(campaign_id);

CREATE TABLE shadow_captures (
    id TEXT PRIMARY KEY,
    campaign_id TEXT NOT NULL REFERENCES shadow_campaigns(id) ON DELETE RESTRICT,
    sink_id TEXT REFERENCES shadow_sinks(id) ON DELETE RESTRICT,
    captured_at TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    language TEXT NOT NULL CHECK (language IN ('ZPL', 'TSPL')),
    reply BLOB NOT NULL,
    verdict TEXT
);

CREATE INDEX idx_shadow_captures_campaign ON shadow_captures(campaign_id, captured_at);
CREATE INDEX idx_shadow_captures_sha256 ON shadow_captures(sha256);
";

/// Migration v12: `PAUSED` print job status for RFID jobs left without an encoder.
const MIGRATION_012_PRINT_JOB_PAUSED_STATUS: &str = r"
CREATE TABLE print_jobs_bak (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL,
    payload_hash BLOB NOT NULL,
    template_commit_id TEXT,
    pool_id TEXT NOT NULL,
    printer_endpoint_id TEXT,
    quantity INTEGER NOT NULL,
    printed_count INTEGER NOT NULL,
    status TEXT NOT NULL,
    source TEXT NOT NULL,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO print_jobs_bak (
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
)
SELECT
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
FROM print_jobs;

CREATE TABLE station_print_jobs_bak (
    job_id TEXT PRIMARY KEY,
    station_id TEXT NOT NULL,
    pool_id TEXT NOT NULL,
    template_commit_id TEXT,
    variables_json TEXT NOT NULL,
    quantity INTEGER NOT NULL,
    work_order_id TEXT,
    of_number TEXT,
    sku TEXT,
    locked_lot TEXT,
    operator_id TEXT,
    reprint_count INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO station_print_jobs_bak (
    job_id, station_id, pool_id, template_commit_id, variables_json, quantity, work_order_id,
    of_number, sku, locked_lot, operator_id, reprint_count, created_at, updated_at
)
SELECT
    job_id, station_id, pool_id, template_commit_id, variables_json, quantity, work_order_id,
    of_number, sku, locked_lot, operator_id, reprint_count, created_at, updated_at
FROM station_print_jobs;

DROP TABLE station_print_jobs;
DROP TABLE print_jobs;

CREATE TABLE print_jobs (
    id TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    payload_hash BLOB NOT NULL CHECK (length(payload_hash) = 32),
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    printer_endpoint_id TEXT REFERENCES printer_endpoints(id) ON DELETE RESTRICT,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    printed_count INTEGER NOT NULL DEFAULT 0 CHECK (printed_count >= 0),
    status TEXT NOT NULL DEFAULT 'QUEUED'
        CHECK (status IN ('QUEUED', 'DISPATCHING', 'PAUSED', 'COMPLETED', 'FAILED', 'CANCELLED')),
    source TEXT NOT NULL DEFAULT 'REST'
        CHECK (source IN ('REST', 'WATCHED_FOLDER', 'MQTT', 'CLI', 'UI')),
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_print_jobs_pool_status ON print_jobs(pool_id, status);

INSERT INTO print_jobs (
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
)
SELECT
    id, idempotency_key, payload_hash, template_commit_id, pool_id, printer_endpoint_id,
    quantity, printed_count, status, source, error_message, created_at, updated_at
FROM print_jobs_bak;

CREATE TABLE station_print_jobs (
    job_id TEXT PRIMARY KEY REFERENCES print_jobs(id) ON DELETE CASCADE,
    station_id TEXT NOT NULL REFERENCES station_profiles(id) ON DELETE CASCADE,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    variables_json TEXT NOT NULL,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    work_order_id TEXT,
    of_number TEXT,
    sku TEXT,
    locked_lot TEXT,
    operator_id TEXT,
    reprint_count INTEGER NOT NULL DEFAULT 0 CHECK (reprint_count >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_station_print_jobs_station_created
    ON station_print_jobs(station_id, created_at DESC);

INSERT INTO station_print_jobs (
    job_id, station_id, pool_id, template_commit_id, variables_json, quantity, work_order_id,
    of_number, sku, locked_lot, operator_id, reprint_count, created_at, updated_at
)
SELECT
    job_id, station_id, pool_id, template_commit_id, variables_json, quantity, work_order_id,
    of_number, sku, locked_lot, operator_id, reprint_count, created_at, updated_at
FROM station_print_jobs_bak;

DROP TABLE station_print_jobs_bak;
DROP TABLE print_jobs_bak;
";

/// Migration v11: per-printer RFID calibration; existing printers get the defaults.
const MIGRATION_011_PRINTER_RFID_CALIBRATION: &str = r"
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_capable INTEGER NOT NULL DEFAULT 0 CHECK (rfid_capable IN (0, 1));
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_max_attempts INTEGER NOT NULL DEFAULT 3
        CHECK (rfid_max_attempts BETWEEN 1 AND 10);
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_void_length_dots INTEGER
        CHECK (rfid_void_length_dots IS NULL OR rfid_void_length_dots > 0);
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_write_power INTEGER
        CHECK (rfid_write_power IS NULL OR rfid_write_power BETWEEN 0 AND 30);
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_encode_position TEXT;
ALTER TABLE printer_endpoints
    ADD COLUMN rfid_max_consecutive_voids INTEGER NOT NULL DEFAULT 3
        CHECK (rfid_max_consecutive_voids >= 1);
";

/// Migration v10: station print job snapshots for exact controlled reprint and cap enforcement.
const MIGRATION_010_STATION_REPRINT_JOBS: &str = r"
CREATE TABLE station_print_jobs (
    job_id TEXT PRIMARY KEY REFERENCES print_jobs(id) ON DELETE CASCADE,
    station_id TEXT NOT NULL REFERENCES station_profiles(id) ON DELETE CASCADE,
    pool_id TEXT NOT NULL REFERENCES printer_pools(id) ON DELETE RESTRICT,
    template_commit_id TEXT REFERENCES template_commits(id) ON DELETE RESTRICT,
    variables_json TEXT NOT NULL,
    quantity INTEGER NOT NULL DEFAULT 1 CHECK (quantity >= 1),
    work_order_id TEXT,
    of_number TEXT,
    sku TEXT,
    locked_lot TEXT,
    operator_id TEXT,
    reprint_count INTEGER NOT NULL DEFAULT 0 CHECK (reprint_count >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_station_print_jobs_station_created
    ON station_print_jobs(station_id, created_at DESC);
";

/// Migration v8: certified industrial scale configurations for TCP, RS-232/USB-Serial, and Virtual drivers.
const MIGRATION_008_EDGE_SCALES: &str = r"
CREATE TABLE edge_scales (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    protocol TEXT NOT NULL CHECK (protocol IN ('METTLER_TOLEDO_SICS', 'OHAUS', 'SARTORIUS', 'PRECIA_MOLEN', 'VIRTUAL')),
    transport_type TEXT NOT NULL CHECK (transport_type IN ('TCP', 'SERIAL', 'VIRTUAL')),
    host TEXT,
    port INTEGER CHECK (port IS NULL OR (port BETWEEN 1 AND 65535)),
    device_path TEXT,
    baud_rate INTEGER NOT NULL DEFAULT 9600 CHECK (baud_rate > 0),
    data_bits INTEGER NOT NULL DEFAULT 8 CHECK (data_bits IN (5, 6, 7, 8)),
    parity TEXT NOT NULL DEFAULT 'NONE' CHECK (parity IN ('NONE', 'EVEN', 'ODD')),
    stop_bits INTEGER NOT NULL DEFAULT 1 CHECK (stop_bits IN (1, 2)),
    poll_interval_ms INTEGER NOT NULL DEFAULT 250 CHECK (poll_interval_ms BETWEEN 20 AND 60000),
    allow_remote_tare_zero INTEGER NOT NULL DEFAULT 0 CHECK (allow_remote_tare_zero IN (0, 1)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_edge_scales_enabled ON edge_scales(enabled);
";

/// Returns all canonical `00.1` and local Epic 1.6 table names.
#[must_use]
pub const fn expected_schema_tables() -> &'static [&'static str] {
    EXPECTED_TABLES
}

/// Validates embedded migration DDL for PostgreSQL 17+ structural compatibility.
///
/// # Errors
///
/// Returns [`EdgeError::DdlParityViolation`] if migration versions are non-sequential,
/// any canonical table is missing, or SQLite-only table clauses appear in the DDL.
pub fn check_pg17_ddl_parity() -> Result<(), EdgeError> {
    let mut combined = String::new();
    for (idx, migration) in MIGRATIONS.iter().enumerate() {
        let expected_version = u32::try_from(idx + 1)
            .map_err(|_| EdgeError::DdlParityViolation("migration version overflow".to_owned()))?;
        if migration.version != expected_version {
            return Err(EdgeError::DdlParityViolation(format!(
                "expected migration version {expected_version}, found {}",
                migration.version
            )));
        }
        combined.push_str(migration.sql);
        combined.push('\n');
    }

    let upper = combined.to_ascii_uppercase();
    for forbidden in ["AUTOINCREMENT", "WITHOUT ROWID", ") STRICT"] {
        if upper.contains(forbidden) {
            return Err(EdgeError::DdlParityViolation(format!(
                "SQLite-only clause `{forbidden}` breaks PostgreSQL 17+ DDL parity"
            )));
        }
    }

    for &table in EXPECTED_TABLES {
        if table == "schema_migrations" {
            continue;
        }
        let needle = format!("CREATE TABLE {table}");
        if !combined.contains(&needle) {
            return Err(EdgeError::DdlParityViolation(format!(
                "missing `{needle}` in embedded migrations"
            )));
        }
    }

    Ok(())
}

/// Applies all pending embedded migrations inside `BEGIN IMMEDIATE` transactions.
///
/// # Errors
///
/// Returns [`EdgeError::MigrationFailed`] or [`EdgeError::Storage`] if a migration fails.
pub(crate) fn apply_migrations(conn: &mut Connection, now_unix_ms: i64) -> Result<u32, EdgeError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at_ms INTEGER NOT NULL
        );",
    )
    .map_err(|err| EdgeError::Storage(format!("failed to create schema_migrations: {err}")))?;

    let mut current_version: u32 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|err| EdgeError::Storage(format!("failed to read schema_migrations: {err}")))?;

    for migration in MIGRATIONS {
        if migration.version <= current_version {
            continue;
        }

        if migration.version == 16 {
            apply_migration_v16(conn, migration, now_unix_ms)?;
            current_version = migration.version;
            continue;
        }

        if FOREIGN_KEYS_OFF_REBUILDS.contains(&migration.version) {
            apply_rebuild_migration(conn, migration, now_unix_ms)?;
            current_version = migration.version;
            continue;
        }

        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: format!("failed to begin immediate transaction: {err}"),
            })?;

        tx.execute_batch(migration.sql)
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: err.to_string(),
            })?;

        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![migration.version, migration.name, now_unix_ms],
        )
        .map_err(|err| EdgeError::MigrationFailed {
            version: migration.version,
            message: format!("failed to record applied migration: {err}"),
        })?;

        tx.commit().map_err(|err| EdgeError::MigrationFailed {
            version: migration.version,
            message: format!("failed to commit migration: {err}"),
        })?;

        current_version = migration.version;
    }

    Ok(current_version)
}

/// Applies a table-rebuild migration with foreign keys off, then checks referential integrity.
///
/// `PRAGMA foreign_keys` is a no-op inside a transaction, so it is switched
/// around the `BEGIN IMMEDIATE` block. Dropping a referenced table with foreign
/// keys on would cascade into its children (e.g. `station_print_jobs`).
fn apply_rebuild_migration(
    conn: &mut Connection,
    migration: &Migration,
    now_unix_ms: i64,
) -> Result<(), EdgeError> {
    let version = migration.version;
    conn.execute_batch("PRAGMA foreign_keys = OFF;")
        .map_err(|err| EdgeError::MigrationFailed {
            version,
            message: format!("failed to disable foreign_keys for rebuild: {err}"),
        })?;

    let result = (|| -> Result<(), EdgeError> {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|err| EdgeError::MigrationFailed {
                version,
                message: format!("failed to begin immediate transaction: {err}"),
            })?;
        tx.execute_batch(migration.sql)
            .map_err(|err| EdgeError::MigrationFailed {
                version,
                message: err.to_string(),
            })?;
        let fk_violations: i64 = tx
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .map_err(|err| EdgeError::MigrationFailed {
                version,
                message: format!("failed to run foreign_key_check: {err}"),
            })?;
        if fk_violations > 0 {
            return Err(EdgeError::MigrationFailed {
                version,
                message: format!("foreign_key_check reported {fk_violations} violation(s)"),
            });
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![version, migration.name, now_unix_ms],
        )
        .map_err(|err| EdgeError::MigrationFailed {
            version,
            message: format!("failed to record applied migration: {err}"),
        })?;
        tx.commit().map_err(|err| EdgeError::MigrationFailed {
            version,
            message: format!("failed to commit migration: {err}"),
        })
    })();

    let reenable = conn.execute_batch("PRAGMA foreign_keys = ON;");
    result?;
    reenable.map_err(|err| EdgeError::MigrationFailed {
        version,
        message: format!("failed to re-enable foreign_keys after v{version}: {err}"),
    })
}

struct LegacyCommitRow {
    id: String,
    owner_id: String,
    parent_commit_id: Option<String>,
    ir_payload: Vec<u8>,
    author_id: String,
    commit_message: String,
    created_at: String,
}

fn read_legacy_commits(
    tx: &rusqlite::Transaction<'_>,
    sql: &str,
) -> Result<Vec<LegacyCommitRow>, EdgeError> {
    let mut stmt = tx.prepare(sql).map_err(|err| EdgeError::MigrationFailed {
        version: 16,
        message: format!("failed to prepare legacy commit read: {err}"),
    })?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LegacyCommitRow {
                id: r.get(0)?,
                owner_id: r.get(1)?,
                parent_commit_id: r.get(2)?,
                ir_payload: r.get(3)?,
                author_id: r.get(4)?,
                commit_message: r.get(5)?,
                created_at: r.get(6)?,
            })
        })
        .map_err(|err| EdgeError::MigrationFailed {
            version: 16,
            message: format!("failed to query legacy commits: {err}"),
        })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|err| EdgeError::MigrationFailed {
            version: 16,
            message: format!("failed to decode legacy commit row: {err}"),
        })?);
    }
    Ok(out)
}

fn reinsert_upgraded_commits(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    owner_col: &str,
    rows: Vec<LegacyCommitRow>,
) -> Result<(), EdgeError> {
    let sql = format!(
        "INSERT INTO {table} (
            id, {owner_col}, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
    );
    for row in rows {
        let digest = compute_content_hash(&row.ir_payload);
        tx.execute(
            &sql,
            rusqlite::params![
                row.id,
                row.owner_id,
                row.parent_commit_id,
                digest.as_bytes().as_slice(),
                row.ir_payload,
                row.author_id,
                row.commit_message,
                row.created_at,
            ],
        )
        .map_err(|err| EdgeError::MigrationFailed {
            version: 16,
            message: format!("failed to reinsert upgraded {table} row: {err}"),
        })?;
    }
    Ok(())
}

fn apply_migration_v16(
    conn: &mut Connection,
    migration: &Migration,
    now_unix_ms: i64,
) -> Result<(), EdgeError> {
    conn.execute_batch("PRAGMA foreign_keys = OFF;")
        .map_err(|err| EdgeError::MigrationFailed {
            version: migration.version,
            message: format!("failed to disable foreign_keys for v16 rebuild: {err}"),
        })?;

    let result = (|| -> Result<(), EdgeError> {
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: format!("failed to begin immediate transaction: {err}"),
            })?;

        let legacy_template_commits = read_legacy_commits(
            &tx,
            "SELECT id, template_id, parent_commit_id, ir_payload, author_id, commit_message, created_at
             FROM template_commits ORDER BY created_at ASC, id ASC",
        )?;
        let legacy_fragment_commits = read_legacy_commits(
            &tx,
            "SELECT id, fragment_id, parent_commit_id, ir_payload, author_id, commit_message, created_at
             FROM fragment_commits ORDER BY created_at ASC, id ASC",
        )?;

        tx.execute_batch(migration.sql)
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: err.to_string(),
            })?;

        reinsert_upgraded_commits(
            &tx,
            "template_commits",
            "template_id",
            legacy_template_commits,
        )?;
        reinsert_upgraded_commits(
            &tx,
            "fragment_commits",
            "fragment_id",
            legacy_fragment_commits,
        )?;

        let fk_violations: usize = tx
            .prepare("PRAGMA foreign_key_check")
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: format!("failed to prepare foreign_key_check: {err}"),
            })?
            .query_map([], |_| Ok(()))
            .map_err(|err| EdgeError::MigrationFailed {
                version: migration.version,
                message: format!("failed to run foreign_key_check: {err}"),
            })?
            .count();
        if fk_violations > 0 {
            return Err(EdgeError::MigrationFailed {
                version: migration.version,
                message: format!("foreign_key_check reported {fk_violations} violation(s)"),
            });
        }

        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            rusqlite::params![migration.version, migration.name, now_unix_ms],
        )
        .map_err(|err| EdgeError::MigrationFailed {
            version: migration.version,
            message: format!("failed to record applied migration: {err}"),
        })?;

        tx.commit().map_err(|err| EdgeError::MigrationFailed {
            version: migration.version,
            message: format!("failed to commit migration: {err}"),
        })?;
        Ok(())
    })();

    let reenable = conn.execute_batch("PRAGMA foreign_keys = ON;");
    result?;
    reenable.map_err(|err| EdgeError::MigrationFailed {
        version: migration.version,
        message: format!("failed to re-enable foreign_keys after v16: {err}"),
    })
}
