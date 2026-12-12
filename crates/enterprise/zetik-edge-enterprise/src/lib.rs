//! Commercial Edge Enterprise runtime with PQC mTLS Hub gRPC sync.

// Rust guideline compliant 2026-10-09

mod cnsa;
mod credentials;
mod cursor_store;
mod entitlement;
mod error;
mod ha_runtime;
mod hub_sync;
mod lease_manager;
mod license_runtime;

#[doc(inline)]
pub use cnsa::CnsaEnvelopeCodec;
#[doc(inline)]
pub use credentials::{
    DEFAULT_RENEWAL_WINDOW_SECS, EdgeCredentials, EnrollOptions, MAX_CREDENTIALS_FILE_BYTES,
    MAX_ENROLL_RESPONSE_BYTES, enroll_edge_node, load_or_generate_signing_key,
    parse_rfc3339_unix_secs, persist_confined_secret_file,
};
#[doc(inline)]
pub use cursor_store::{CursorStore, MAX_CURSOR_FILE_BYTES, SyncCursorState};
#[doc(inline)]
pub use entitlement::EnterpriseEntitlementProvider;
#[doc(inline)]
pub use error::EdgeEnterpriseError;
#[doc(inline)]
pub use ha_runtime::{
    HaEnterpriseConfig, HaEnterpriseHandle, HaEnterpriseMutationHook, HaEnterpriseNode,
};
#[doc(inline)]
pub use hub_sync::{
    DEFAULT_SYNC_HEARTBEAT_INTERVAL, DEFAULT_SYNC_RECONNECT_INITIAL, DEFAULT_SYNC_RECONNECT_MAX,
    HubSyncConfig, HubSyncHandle, HubSyncSession, SyncSessionState, SyncStatusSnapshot,
};
#[doc(inline)]
pub use lease_manager::{
    EdgeStoreSyncInstallAdapter, EnterpriseMutationHook, EnterpriseSerialPoolPolicy, OperatorAlert,
    compute_standalone_high_water_mark,
};
#[doc(inline)]
pub use license_runtime::{
    EntitledService, HostSignalSource, LICENSE_SYSTEM_ACTOR, LicenseUpkeep, LicenseUpkeepHandle,
    ZlicLicenseConfig, ZlicLicensePort, newest_ledger_unix_ms, spawn_license_upkeep,
};
