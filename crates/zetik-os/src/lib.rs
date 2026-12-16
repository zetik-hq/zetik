//! Zetik OS Appliance runtime: A/B Root Slots, boot assessment, and host seam.
//!
//! Every side effect on the machine (slot partitions, the EFI System
//! Partition, `systemd-networkd`, power control) goes through the
//! [`ApplianceHost`] port. [`FileApplianceHost`] implements it over a
//! directory tree, including systemd-boot boot counting, so update, bless,
//! and rollback flows are testable without root or real disks.

// Rust guideline compliant 2026-12-12

#![forbid(unsafe_code)]

mod assess;
mod boot;
mod bundle;
mod console;
mod dr;
mod edge;
mod edge_db;
mod error;
mod file_host;
mod host;
mod journal;
mod network;
mod ova;
mod paths;
mod release;
mod slot;
mod status;
mod update;

pub use assess::{
    ASSESSMENT_WINDOW, AssessmentClock, AssessmentOutcome, AssessmentProbe, BootAssessor,
    BootPreparation, EDGE_HEALTHZ_PATH, EDGE_SELF_TEST_PATH, EDGE_UPDATE_EVENTS_PATH,
    EdgeHealthProbe, EdgeSelfTestProbe, EdgeUpdateLedger, PROBE_RETRY_INTERVAL,
    SystemAssessmentClock, UpdateEvent, UpdateEventKind, UpdateLedger, prepare_boot,
};
pub use boot::{
    ASSESSMENT_TRIES, BOOT_ENTRIES_DIR, BootCounter, BootEntry, MAX_BOOT_ENTRY_BYTES, UKI_DIR,
    boot_order, compare_versions,
};
pub use bundle::{
    BundleRejection, MAX_ZOS_BUNDLE_BYTES, MAX_ZOS_MANIFEST_BYTES, MAX_ZOS_SIGNATURE_BYTES,
    MAX_ZOS_UKI_BYTES, MAX_ZOS_WINDOW_BYTES, OsArch, OsEdition, OsUpdateManifest, VerifiedZos,
    ZOS_MAGIC, ZOS_PRODUCT, ZosLimits, ZosPayload, ZosPayloads, ZosVerifier, inspect_zos_manifest,
    reseal_zos_file, seal_zos,
};
pub use console::{CONSOLE_EDGE_TIMEOUT, Console, ConsoleConfig, ConsoleScreen, license_banner};
pub use dr::archive::{
    DrBundle, DrLimits, MAX_DR_PATH_COMPONENTS, MAX_ZDR_ARCHIVE_BYTES, MAX_ZDR_BUNDLE_BYTES,
    MAX_ZDR_HEADER_BYTES, MAX_ZDR_PAYLOAD_BYTES, ZDR_MAGIC, ZDR_SCHEMA_VERSION, ZdrContents,
    ZdrHeader, open_zdr, open_zdr_with_limits, read_zdr_file, read_zdr_header, seal_zdr,
    validate_bundle_path,
};
pub use dr::backup::{DrBackupReport, dr_backup};
pub use dr::error::DrError;
pub use dr::export::{
    DrExportLocation, DrExportReceipt, DrExportTarget, ZDR_EXTENSION, export_zdr,
    export_zdr_to_dir, zdr_archive_name,
};
pub use dr::key::{
    DR_PUBLIC_KEY_REL_PATH, DR_RECOVERY_SEED_LEN, DR_SUITE, DrKeygenOutcome, DrPublicKey,
    DrRecoveryKey, DrRecoveryKeyText, MAX_DR_PUBLIC_KEY_BYTES, MAX_DR_RECOVERY_KEY_EXPORT_BYTES,
    dr_keygen, load_dr_public_key, read_recovery_key_file, verify_recovery_key_export,
};
pub use dr::restore::{
    DrRestoreReport, LICENSE_NODE_SEED_LEN, PRE_RESTORE_SUFFIX, RESTORE_STAGING_SUFFIX,
    RestoreSwapFs, StdRestoreSwapFs, restore_zdr, restore_zdr_bytes, restore_zdr_bytes_with,
};
pub use dr::s3::{
    DEFAULT_S3_RETAIN_DAYS, DEFAULT_S3_TIMEOUT, MAX_S3_RESPONSE_BYTES, MAX_S3_RETAIN_DAYS,
    S3ObjectLockTarget, S3PutReceipt,
};
pub use dr::snapshot::{
    DR_SNAPSHOT_BUSY_TIMEOUT, DrLayout, DrSnapshotInfo, LICENSE_BINDING_REL_PATH,
    LICENSE_NODE_SEED_REL_PATH, MAX_DR_AUX_FILE_BYTES, MAX_DR_AUX_FILES, check_integrity,
    collect_dr_bundle, snapshot_database,
};
pub use dr::status::{
    DR_STATUS_REL_PATH, DrHealth, DrStatus, MAX_DR_STATUS_BYTES, MAX_DR_STATUS_ERROR_CHARS,
    load_dr_status, save_dr_status,
};
pub use edge::{
    DEFAULT_EDGE_PORT, EdgeClient, EdgeEndpoint, EdgeResponse, MAX_EDGE_RESPONSE_BYTES,
};
pub use error::OsError;
pub use file_host::{DEFAULT_FILE_SLOT_CAPACITY, FileApplianceHost, FileHostConfig};
pub use host::{
    ApplianceHost, MAX_NETWORK_DROPIN_BYTES, MAX_UNIT_DROPIN_BYTES, NETWORK_DROPIN_SUFFIXES,
    RebootReason, UNIT_DROPIN_SUFFIX, validate_zetik_unit,
};
pub use journal::{
    EDGE_DATABASE_FILE, EDGE_TOKEN_FILE, PendingUpdate, SNAPSHOT_DIR, UPDATE_JOURNAL_FILE,
};
pub use network::{
    Addressing, AddressingMode, HttpProxy, IpCidr, MAX_DNS_SERVERS, MAX_INTERFACE_NAME_BYTES,
    MAX_NETWORK_FIELD_BYTES, NetworkForm, NetworkSettings, PROXY_BYPASS, PROXY_DROPIN_NAME,
    PROXY_UNIT, apply_network_form, network_dropin_name,
};
pub use ova::{
    MIN_APPLIANCE_MEMORY_MIB, OVF_DISK_FORMAT, OvaReport, OvaSummary, OvfSpec, VmdkInfo,
    inspect_stream_optimized_vmdk, render_ova_manifest, verify_ova, write_ova,
};
pub use paths::{confine_path, read_bounded, validate_file_name, write_atomic};
pub use release::{
    COLD_ROOT_STANDARD_LABEL, COLD_ROOT_SUITE_LABEL, DEFAULT_COLD_ROOT_KEY_ID,
    MAX_RELEASE_CHECKSUMS_BYTES, MAX_RELEASE_FILES, MAX_RELEASE_KEY_BYTES,
    MAX_RELEASE_MANIFEST_BYTES, MAX_RELEASE_SBOM_BYTES, MAX_RELEASE_SIGNATURE_BYTES,
    RELEASE_MANIFEST_VERSION, ReleaseSealOptions, ReleaseSealReport, ReleaseVerifyOptions,
    ReleaseVerifyReport, SHA512SUMS_FILE, SHA512SUMS_SIG_FILE, format_size_label, parse_sha512sums,
    seal_release, verify_release,
};
pub use slot::{SlotId, SlotPartition};
pub use status::{SlotReport, SlotStatus};
pub use update::{OperatorRollback, OsUpdater, StagedUpdate, request_operator_rollback};
