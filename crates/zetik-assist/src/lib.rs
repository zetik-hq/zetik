//! Zero-SSH HTTPS 443 post-quantum support tunnel and Air-Gap diagnostics.

// Rust guideline compliant 2026-12-08

pub mod error;
pub mod proxy;
pub mod rpc;
pub mod scrub;
pub mod session;
pub mod transport;
pub mod zfix;

#[doc(inline)]
pub use error::AssistError;
#[doc(inline)]
pub use proxy::HttpProxyConfig;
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
pub use zfix::{VerifiedZfix, ZfixError, ZfixOperation, ZfixPatch, seal_zfix, verify_zfix};
