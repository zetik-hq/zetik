//! Zero-SSH HTTPS 443 post-quantum support tunnel and Air-Gap diagnostics.

// Rust guideline compliant 2026-12-12

pub mod appliance;
pub mod error;
pub mod proxy;
pub mod replay;
pub mod rpc;
pub mod scrub;
pub mod session;
pub mod transport;
pub mod zdiag;
pub mod zfix;

#[doc(inline)]
pub use appliance::{
    AbRollbackReport, ApplianceMaintenance, DiskUsage, DrStatusReport, HostDiagnosticsReport,
    Level3ActionRecord, LogByteLimit, LogLineLimit, MAX_UNIT_LOG_BYTES, MAX_UNIT_LOG_LINES,
    MAX_UNIT_NAME_LEN, MountStatus, NetworkInterfaceStatus, NtpStatus, RESTARTABLE_ZETIK_UNITS,
    ServiceRestartReport, SlotEntryStatus, SlotStatusReport, UnitLogReport, ZetikUnitName,
    clamp_unit_log_lines,
};
#[doc(inline)]
pub use error::AssistError;
#[doc(inline)]
pub use proxy::HttpProxyConfig;
#[doc(inline)]
pub use replay::{
    FrameReplay, REPLAY_CLI_USAGE, REPLAY_SUMMARY_FILE, ReplayCliArgs, ReplayError, ReplaySummary,
    ZDIAG_KEY_SEED_LEN, load_zdiag_key, load_zdiag_key_file, read_zdiag_file, replay_zdiag,
};
#[doc(inline)]
pub use rpc::{
    AssistLevel, AssistRpcFuture, AssistRpcHandler, AssistRpcRequest, AssistRpcResponse,
    DEFAULT_PRINTER_PORT, authorize_rpc,
};
#[doc(inline)]
pub use scrub::{MAX_SCRUB_INPUT_BYTES, PiiScrubber, ScrubError};
#[doc(inline)]
pub use session::{
    AssistSessionSummary, EdgeAssistConfig, EdgeAssistSessionHandle, EncryptedPortForwardStream,
    SupportAssistClient, TerminationReason, start_edge_assist_session,
};
#[doc(inline)]
pub use transport::{AssistTlsConfig, RelayEndpoint};
#[doc(inline)]
pub use zdiag::{
    FlightRecorderFrame, MAX_ZDIAG_BUNDLE_BYTES, MAX_ZDIAG_FRAMES, MAX_ZDIAG_HEADER_BYTES,
    MAX_ZDIAG_PAYLOAD_BYTES, PrinterProfile, PrinterStatusSnapshot, ZDIAG_MAGIC,
    ZDIAG_SCHEMA_VERSION, ZDIAG_SUITE, ZETIK_SUPPORT_ZDIAG_KEY_ID, ZdiagContents, ZdiagError,
    ZdiagHeader, ZdiagRecipient, open_zdiag, read_zdiag_header, seal_zdiag,
};
#[doc(inline)]
pub use zfix::{
    MAX_ZFIX_BYTES, VerifiedZfix, ZFIX_MAGIC, ZFIX_SUITE, ZfixError, ZfixOperation, ZfixPatch,
    ZfixTarget, seal_zfix, verify_zfix, verify_zfix_untargeted,
};
