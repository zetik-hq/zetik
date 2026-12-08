//! Stateless blind HTTPS 443 relay for Zetik remote support tunnels.

// Rust guideline compliant 2026-12-08

pub mod clock;
pub mod code;
pub mod error;
pub mod node_tunnel;
pub mod registry;
pub mod server;

#[doc(inline)]
pub use clock::{ManualRelayClock, RelayClock, SystemRelayClock};
#[doc(inline)]
pub use code::RendezvousCode;
#[doc(inline)]
pub use error::RelayError;
#[doc(inline)]
pub use node_tunnel::{DEFAULT_NODE_PROXY_TIMEOUT_MS, NODE_TUNNEL_TOKEN_HEADER, validate_node_id};
#[doc(inline)]
pub use registry::{
    DEFAULT_MAX_SESSION_DURATION_MS, HostRegistration, MAX_ATTEMPTS_PER_IP_PER_MINUTE,
    MAX_FAILED_ATTEMPTS_BEFORE_REVOCATION, PAIRING_TTL_MS, PairedSessionTicket,
    RATE_LIMIT_WINDOW_MS, RelayConfig, RelayRegistry,
};
#[doc(inline)]
pub use server::{EXTEND_TOKEN_HEADER, RelayServer, RelayServerHandle, RelayTlsConfig};
