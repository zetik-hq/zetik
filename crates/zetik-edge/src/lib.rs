//! Autonomous factory edge printing daemon with SQLite WAL and watched folders.

// Rust guideline compliant 2026-12-13

pub mod assist;
pub mod auth;
pub mod auto_print;
pub mod cbor;
pub mod clock;
pub mod cloud_tunnel;
pub mod entitlement;
pub mod erp;
mod erp_routes;
mod erp_store;
pub mod error;
pub mod events;
pub mod flight_recorder;
pub mod ledger;
pub mod legacy_batch;
pub mod legacy_import;
pub mod license;
mod license_routes;
pub mod match_verify;
mod match_verify_routes;
mod migrate_routes;
pub mod migrations;
pub mod models;
pub mod mqtt;
pub mod ot;
mod ot_routes;
mod ot_store;
pub mod pairing;
pub mod ports;
pub mod print_pipeline;
pub mod render_pipeline;
pub mod rfid;
mod rfid_decision_routes;
mod rfid_dispatch;
pub mod rfid_lock;
pub mod rfid_reconcile;
mod rfid_store;
pub mod scale;
pub mod server;
pub mod shadow;
mod shadow_campaign;
mod shadow_certificate;
mod shadow_certificate_pdf;
mod shadow_routes;
mod shadow_sink;
mod shadow_store;
pub mod sscc;
pub mod station;
pub mod station_reprint;
mod station_routes;
mod station_store;
pub mod store;
mod store_ops;
mod system_routes;
mod ui_assets;
pub mod watched_folder;
pub mod webhook;
mod zdiag_routes;
pub mod zfix;
mod zfix_routes;

#[doc(inline)]
pub use assist::{
    AssistExtendRequest, AssistExtendResponse, AssistKillRequest, AssistKillResponse,
    AssistStartRequest, AssistStartResponse, AssistStatusResponse,
    DEFAULT_ASSIST_SESSION_DURATION_MS, EdgeAssistRuntimeConfig,
};
#[doc(inline)]
pub use auth::{
    ADMIN_SESSION_COOKIE_NAME, API_KEY_PREFIX, ApiKeyCache, ApiKeyScope, AuthPrincipal,
    CachedApiKey, DEFAULT_ADMIN_SESSION_TTL_MS, DEFAULT_STATION_SESSION_TTL_MS,
    STATION_SESSION_COOKIE_NAME,
};
#[doc(inline)]
pub use auto_print::{
    AutoPrintAction, AutoPrintConfig, AutoPrintPhase, AutoPrintStateMachine, AutoPrintStep,
    DEFAULT_AUTO_PRINT_DEBOUNCE_MS, DEFAULT_AUTO_PRINT_MIN_WEIGHT_MG,
    DEFAULT_AUTO_PRINT_ZERO_RETURN_MG, DEFAULT_GS1_310N_DECIMALS, Gs1Weight310n,
    MAX_GS1_310N_DECIMALS, WeightToleranceBounds, format_gs1_310n, format_mg_as_grams,
    format_mg_as_kg, inject_scale_weight_variables,
};
#[doc(inline)]
pub use cbor::{
    CborValue, cbor_from_json, cbor_to_json, decode_deterministic_cbor, encode_deterministic_cbor,
};
#[doc(inline)]
pub use clock::{Clock, ManualClock, SystemClock, format_unix_ms_rfc3339};
#[doc(inline)]
pub use cloud_tunnel::{
    CloudTunnelConfig, CloudTunnelStatus, CloudTunnelTlsConfig,
    DEFAULT_CLOUD_TUNNEL_INITIAL_BACKOFF, DEFAULT_CLOUD_TUNNEL_MAX_BACKOFF,
};
#[doc(inline)]
pub use entitlement::{
    CommunityEntitlementProvider, EdgeCapability, EntitlementProvider, require_capability,
};
#[doc(inline)]
pub use erp::{
    DisabledErpBridgePort, ErpBridgePort, ErpBridgeStatus, ErpConnectorHealth, ErpConnectorKind,
    ErpConnectorProfileInput, ErpConnectorProfileRecord, ErpConnectorStatus, ErpDedupRecord,
    ErpDedupReservation, ErpFieldMappingInput, ErpFieldMappingRecord, ErpFieldMappingRule,
    ErpInboundKind, ErpInboundRequest, ErpInboundResponse, ErpSubscriptionRenewalStatus,
    ErpSubscriptionStateInput, ErpSubscriptionStateRecord, ErpTestConnectionResult,
    ErpTransportMode, MAX_ERP_ADMIN_BODY_BYTES, MAX_ERP_DEDUP_KEY_LEN, MAX_ERP_DOCUMENT_TYPE_LEN,
    MAX_ERP_INBOUND_BODY_BYTES, MAX_ERP_NAME_LEN, MAX_ERP_OPTIONS_JSON_BYTES,
    MAX_ERP_RULES_JSON_BYTES, MAX_ERP_SECRET_REF_LEN, MAX_ERP_URL_LEN,
};
#[doc(inline)]
pub use error::EdgeError;
#[doc(inline)]
pub use events::{
    AutoPrintTriggeredEvent, EdgeEvent, EdgeEventSubscription, EdgeSubscriptionError,
    OdometerEvent, PoolStateEvent,
};
#[doc(inline)]
pub use flight_recorder::{
    FLIGHT_RECORDER_MAX_BYTES, FLIGHT_RECORDER_MAX_FRAMES, FlightRecorderUsage,
};
#[doc(inline)]
pub use ledger::{
    CODER_DISPATCHED_EVENT_TYPE, DEFAULT_SEAL_EVERY_ENTRIES, DEFAULT_SEAL_INTERVAL_MS,
    ERP_CALLBACK_FAILED_EVENT_TYPE, ERP_CALLBACK_SENT_EVENT_TYPE, ERP_JOB_RECEIVED_EVENT_TYPE,
    LABEL_REPRINTED_EVENT_TYPE, LICENSE_EVENT_TYPE, LedgerEntry, LedgerEventInput, LedgerSeal,
    LedgerVerificationReport, PLC_LINE_STOP_EVENT_TYPE, PRINT_PAUSED_EVENT_TYPE,
    PRINT_RESUMED_EVENT_TYPE, RFID_RECONCILIATION_DECIDED_EVENT_TYPE,
    RFID_RECONCILIATION_REQUIRED_EVENT_TYPE, SEAL_CHECKPOINT_EVENT_TYPE,
    SUPPORT_ASSIST_ACTION_EVENT_TYPE, SYSTEM_UPDATE_BLESSED_EVENT_TYPE,
    SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE, SealReason, VISION_GRADED_EVENT_TYPE,
    VISION_REJECTED_EVENT_TYPE, VOID_RFID_EVENT_TYPE,
};
#[doc(inline)]
pub use legacy_batch::{
    LegacyBatchFailure, LegacyBatchGroupOutcome, LegacyBatchImportOutcome,
    LegacyBatchImportRequest, import_legacy_folder,
};
#[doc(inline)]
pub use legacy_import::{LegacyImportOutcome, LegacyImportRequest, import_legacy_file};
#[doc(inline)]
pub use license::{
    FountainIngest, FountainReception, GraceReason, LicenseAdminError, LicenseAuditEvent,
    LicenseDetails, LicensePort, LicenseStatus, NoopCommunityLicensePort,
};
#[doc(inline)]
pub use match_verify::{
    MATCH_VERIFY_FAILED_EVENT_TYPE, MATCH_VERIFY_UNLOCKED_EVENT_TYPE, MatchVerifyClearedEvent,
    MatchVerifyConfig, MatchVerifyLockInfo, MatchVerifyLockedEvent, MatchVerifyPhase,
    MatchVerifyScanRequest, MatchVerifyScanResponse, MatchVerifyStatus, MatchVerifyUnlockRequest,
    MatchVerifyUnlockResponse, evaluate_match_verify_scan, format_expected_payload,
};
#[doc(inline)]
pub use migrations::{MIGRATIONS, Migration, check_pg17_ddl_parity, expected_schema_tables};
#[doc(inline)]
pub use models::{
    AdminSessionRecord, AdminUserRecord, ApiKeyRecord, CreatePrinterEndpointInput,
    CreatePrinterPoolInput, CreateTemplateCommitInput, CreateTemplateInput,
    CreateWatchedFolderRuleInput, DEFAULT_EVENTS_TOPIC_TEMPLATE, DEFAULT_MQTT_QOS,
    DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE, DEFAULT_TELEMETRY_TOPIC_TEMPLATE, FieldMappingConfig,
    FixedWidthColumn, FragmentRecord, IdempotencyReservation, IssuedAdminSession, IssuedApiKey,
    LifecycleState, MqttConfigRecord, PrintJobRecord, PrinterEndpointRecord, PrinterPoolRecord,
    PrinterRfidCalibration, PrinterVoidLogEntry, ReservePrintJobInput, SerialLeaseRecord,
    TemplateCommitRecord, TemplateRecord, UpdateWatchedFolderRuleInput, UpsertMqttConfigInput,
    WatchedFileFormat, WatchedFolderRuleRecord,
};
#[doc(inline)]
pub use mqtt::{
    DEFAULT_MQTT_KEEP_ALIVE, DEFAULT_RECONNECT_INITIAL_BACKOFF, DEFAULT_RECONNECT_MAX_BACKOFF,
    MqttBridgeConfig, MqttBridgeHandle, MqttBridgeMetrics, MqttPoolEventPayload, MqttPoolTelemetry,
    MqttPrintRequest, MqttPrinterWearSnapshot, extract_pool_from_topic, resolve_topic_template,
    subscription_filter_from_template,
};
#[doc(inline)]
pub use ot::{
    CODER_PROTOCOL_PREFIX, CreateOtVisionCameraInput, DEFAULT_FAILOVER_AFTER_CONSECUTIVE_FAILURES,
    DisabledOtBridgePort, GradeCAction, ISO_GRADE_MAX_TENTHS, IsoGrade, IsoStandard, IsoSubGrades,
    MAX_LINE_ID_LEN, MAX_OT_ENDPOINT_LEN, MAX_OT_IDEMPOTENCY_OUTCOME_BYTES, MAX_OT_NAME_LEN,
    MAX_PLC_ADDRESS_LEN, OtBridgePort, OtBridgeStatus, OtCoderState, OtCoderStatus,
    OtEscalationPolicyRecord, OtHandshakeEvent, OtHandshakePhase, OtIdempotencyStateRecord,
    OtLineStatus, OtPlcProfileInput, OtPlcProfileRecord, OtVisionCameraRecord, PlcHandshakeProfile,
    PlcLabelVariable, PlcProtocol, UpsertOtIdempotencyStateInput, VisionCameraVendor,
    VisionEscalationPolicy, VisionGradeReport, is_coder_protocol,
};
#[doc(inline)]
pub use pairing::{
    DEFAULT_PAIRING_KEY_TTL_MS, IssuedPairingKey, MAX_PAIRING_KEY_TTL_MS, PAIRING_KEY_PREFIX,
    PairExchangeResponse, PairingPayload, WEBHOOK_SECRET_PREFIX, decode_pairing_key,
    encode_pairing_key,
};
#[doc(inline)]
pub use ports::{
    DomainMutation, DomainMutationHook, EdgeWriteFuture, EdgeWritePort, LeadershipGate,
    LeadershipState, LedgerWriteReceipt, LocalSerialPoolPolicy, LocalWritePort,
    NoopDomainMutationHook, NoopSyncInstallPort, SerialPoolMode, SerialPoolPolicy,
    StandaloneLeadershipGate, SyncInstallPort, SyncedFragmentInstall, SyncedRangeLeaseInstall,
    SyncedTemplateInstall,
};
#[doc(inline)]
pub use print_pipeline::{
    DEFAULT_LABEL_GAP_UM, DEFAULT_LABEL_HEIGHT_UM, EdgePrintPipeline, EdgePrintPipelineConfig,
    EdgePrintRequest, FailoverTrigger, MAX_PRINT_QUANTITY, PrintAuditMetadata, PrintBatchItem,
    PrintInput, PrintJobResponse, PrintRequest, PrintScaleMetadata,
};
#[doc(inline)]
pub use render_pipeline::{
    PreviewDiagnostic, PreviewResponse, SUPPORTED_THERMAL_DPI, TemplateCanvasSchema,
    TemplateSchemaResponse, TemplateVariableSchema, decode_label_document,
};
#[doc(inline)]
pub use rfid::{
    MAX_CONSECUTIVE_VOIDS, PausedRfidJobSummary, RfidReadBackStatus, RfidTagRecord, RfidVoidReason,
};
#[doc(inline)]
pub use rfid_lock::{RFID_LOCK_SECRET_LEN, RfidLockSecret, default_rfid_lock_key_path};
#[doc(inline)]
pub use rfid_reconcile::{
    MAX_RFID_CONTINUATION_BYTES, RfidCounterBaselineRecord, RfidDecision, RfidDecisionStatus,
    RfidPendingDecision, RfidPendingDecisionRecord,
};
#[doc(inline)]
pub use scale::{
    CreateScaleInput, DEFAULT_SCALE_BAUD_RATE, DEFAULT_SCALE_DATA_BITS,
    DEFAULT_SCALE_POLL_INTERVAL_MS, DEFAULT_SCALE_STOP_BITS, EdgeScaleRecord, ParsedScaleFrame,
    SCALE_WEIGHT_UNIT, ScaleCommand, ScaleHealthDiagnostic, ScaleProtocol, ScaleStatus,
    ScaleTransportType, ScaleWeightSnapshot, ScaleWithHealth, SerialParity, UpdateScaleInput,
    VirtualScaleReading, encode_poll_command, encode_scale_command, parse_decimal_to_mg,
    parse_scale_frame, read_virtual_scale_weight, validate_scale_id,
};
#[doc(inline)]
pub use server::{
    AuthStatusResponse, EdgeServer, EdgeServerConfig, EdgeServerHandle, LedgerEntryView,
    LedgerVerifyResponse, PoolOverview,
};
#[doc(inline)]
pub use shadow::{
    CreateShadowCampaignInput, CreateShadowSinkInput, DEFAULT_SHADOW_MAINTENANCE_INTERVAL,
    DEFAULT_SHADOW_PURGE_DELAY, DEFAULT_SHADOW_SINK_DPI, DEFAULT_SHADOW_SINK_IDLE_TIMEOUT,
    DEFAULT_SHADOW_SINK_MAX_SESSIONS, DEFAULT_SHADOW_SIZE_CAP_BYTES, NewShadowCapture,
    SetShadowWatchedFolderInput, ShadowCampaignRecord, ShadowCampaignStatus, ShadowCaptureOutcome,
    ShadowCaptureRecord, ShadowComparisonSummary, ShadowLanguage, ShadowPurgeReport,
    ShadowReplyMode, ShadowSinkRecord, ShadowVerdict,
};
#[doc(inline)]
pub use shadow_certificate::ShadowSampleImage;
#[doc(inline)]
pub use sscc::{
    DEFAULT_SSCC_COMPANY_PREFIX, DEFAULT_SSCC_LEASE_BLOCK_SIZE, DEFAULT_SSCC_POOL_ID,
    MAX_SSCC_ALLOCATE_QUANTITY, SsccAllocateRequest, SsccAllocateResponse, validate_caller_sscc,
};
#[doc(inline)]
pub use station::{
    CreateStationOperatorInput, DEFAULT_REPRINT_REASONS, MAX_STATION_PHOTO_BYTES,
    StationKioskSummary, StationOperatorPublic, StationOperatorRecord, StationOperatorRole,
    StationPhotoAsset, StationProductRecord, StationProfileRecord, StationStateSnapshot,
    StationWorkOrderRecord, StationWorkOrderStatus, StationWorkOrderView,
    UpdateStationOperatorInput, UpsertStationProductInput, UpsertStationProfileInput,
    UpsertStationWorkOrderInput,
};
#[doc(inline)]
pub use station_reprint::{
    ControlledReprintRequest, ControlledReprintResponse, StationPrintJobRecord,
    StationPrintJobSummary,
};
#[doc(inline)]
pub use store::{EdgeStore, EdgeStoreConfig};
#[doc(inline)]
pub use watched_folder::{
    DEFAULT_FALLBACK_SCAN_INTERVAL, DEFAULT_STABILITY_WINDOW, SamplePreviewRequest,
    SamplePreviewResult, WatchedFolderConfig, WatchedFolderErrorSidecar, WatchedFolderHandle,
    derive_row_idempotency_key, preview_sample_file,
};
#[doc(inline)]
pub use webhook::{
    DEFAULT_WEBHOOK_MAX_ATTEMPTS, DEFAULT_WEBHOOK_RETRY_BACKOFF, DEFAULT_WEBHOOK_TIMEOUT,
    OdooWebhookConfigResponse, OdooWebhookPayload, UpsertOdooWebhookRequest,
    WEBHOOK_DELIVERY_HEADER, WEBHOOK_EVENT_HEADER, WEBHOOK_SIGNATURE_HEADER,
    WEBHOOK_SUBSCRIBED_EVENTS, WEBHOOK_TIMESTAMP_HEADER, sign_webhook_payload,
};
#[doc(inline)]
pub use zdiag_routes::{
    ZDIAG_MEDIA_TYPE, ZDIAG_OPERATOR_RECIPIENT_ENV, parse_zdiag_recipient_spec,
};
#[doc(no_inline)]
pub use zetik_assist::ZdiagRecipient;
#[doc(inline)]
pub use zfix::{ZFIX_APPLY_ACTION, ZfixApplyReport, ZfixChange, ZfixImportedCommit};
