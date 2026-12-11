//! Bidirectional Hub-to-Edge gRPC sync over PQC mTLS 1.3 and CNSA 2.0 envelopes.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeSet, VecDeque};
use std::convert::Infallible;
use std::fmt::{Debug, Formatter};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use prost::Message as _;
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::ReceiverStream;
use tonic::body::Body as TonicBody;
use tonic::server::{Grpc, NamedService, StreamingService};
use tonic::transport::Server as TonicServer;
use tonic::transport::server::Connected;
use tonic::{Request, Response, Status, Streaming};
use tonic_prost::ProstCodec;
use zetik_crypto::{
    Domain, HybridDecapsulationKey, HybridEncapsulationKey, HybridEnvelope, SuiteId, compute_sha256,
};

use crate::error::HubError;
use crate::migrations::now_rfc3339;
use crate::pki::{
    RevocationAwareClientVerifier, extract_edge_node_id_from_cert_der, format_named_group,
};
use crate::serial_leases::{AllocateSerialLeaseRequest, MigrateStandalonePoolRequest};
use crate::store::{AuthenticatedPrincipal, HubStore, HubSyncEvent, encode_hex, map_pg_err};

/// Maximum accepted gRPC sync frame size in bytes (4 MiB).
pub const MAX_GRPC_SYNC_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Canonical gRPC full method path for bidirectional Hub-to-Edge synchronization.
pub const EDGE_SYNC_GRPC_PATH: &str = "/zetik.hub.sync.v1.EdgeSyncService/SyncStream";

/// Wire protocol version carried on every [`WireFrame`].
pub const GRPC_SYNC_WIRE_VERSION: u32 = 1;

/// Maximum TLS handshake duration before dropping a slow peer.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Channel capacity for accepted TLS streams handed to `tonic`.
const ACCEPT_CHANNEL_CAPACITY: usize = 64;

/// Channel capacity for outbound frames on one Edge gRPC sync stream.
const STREAM_OUTBOUND_CAPACITY: usize = 64;

/// Wire frame transmitted over the bidirectional gRPC sync stream.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct WireFrame {
    /// Protocol version (`1`).
    #[prost(uint32, tag = "1")]
    pub version: u32,
    /// Whether `payload` is wrapped in a CNSA 2.0 `HybridEnvelope`.
    #[prost(bool, tag = "2")]
    pub encrypted: bool,
    /// Per-direction monotonic frame sequence number bound into AEAD AAD.
    #[prost(uint64, tag = "3")]
    pub seq_no: u64,
    /// Raw encoded message bytes or serialized `HybridEnvelope` bytes.
    #[prost(bytes = "vec", tag = "4")]
    pub payload: Vec<u8>,
}

/// Top-level Edge-to-Hub gRPC sync message.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct SyncClientMessage {
    /// Concrete client message variant.
    #[prost(oneof = "ClientSyncPayload", tags = "1, 2, 3, 4, 5, 6, 7")]
    pub payload: Option<ClientSyncPayload>,
}

/// Client message variants sent from Edge to Hub.
#[derive(Clone, PartialEq, Eq, prost::Oneof)]
pub enum ClientSyncPayload {
    /// Initial handshake declaring node identity, cursors, and CNSA capability.
    #[prost(message, tag = "1")]
    ClientHello(ClientHelloMsg),
    /// Request for a new or standby offline Range Lease slice.
    #[prost(message, tag = "2")]
    RequestRangeLease(RequestRangeLeaseMsg),
    /// Explicit standalone-to-Hub serial pool migration handshake.
    #[prost(message, tag = "3")]
    MigrateStandalonePool(MigrateStandalonePoolMsg),
    /// Upload of a Zstd-compressed, PQC-sealed `Ledger Segment`.
    #[prost(message, tag = "4")]
    UploadLedgerSegment(UploadLedgerSegmentMsg),
    /// Request to renew the Edge mTLS leaf certificate.
    #[prost(message, tag = "5")]
    RenewCertificate(RenewCertificateMsg),
    /// Periodic Edge health heartbeat.
    #[prost(message, tag = "6")]
    Heartbeat(HeartbeatMsg),
    /// Explicit acknowledgement of processed downstream cursors.
    #[prost(message, tag = "7")]
    CursorAck(CursorAckMsg),
}

/// Initial handshake sent by an Edge node after mTLS 1.3 authentication.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct ClientHelloMsg {
    /// Edge node identifier matching the mTLS client certificate SAN URI.
    #[prost(string, tag = "1")]
    pub edge_node_id: String,
    /// Last applied monotonic `template_sync_log.sync_seq` on this Edge.
    #[prost(uint64, tag = "2")]
    pub template_cursor: u64,
    /// Last applied monotonic `lease_sync_log.sync_seq` on this Edge.
    #[prost(uint64, tag = "3")]
    pub lease_cursor: u64,
    /// Last Edge `print_ledger` sequence number acknowledged by Hub.
    #[prost(uint64, tag = "4")]
    pub ledger_last_seq_no: u64,
    /// Whether this Edge requests CNSA 2.0 `ML-KEM-1024` payload envelopes.
    #[prost(bool, tag = "5")]
    pub cnsa_mode: bool,
    /// Edge `X25519 + ML-KEM-1024` encapsulation key bytes when `cnsa_mode` is true.
    #[prost(bytes = "vec", tag = "6")]
    pub edge_kem_ek: Vec<u8>,
    /// Edge runtime version string.
    #[prost(string, tag = "7")]
    pub client_version: String,
}

/// Request from Edge for a new exclusive Range Lease slice.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct RequestRangeLeaseMsg {
    /// Target Hub serial pool identifier.
    #[prost(string, tag = "1")]
    pub pool_id: String,
    /// Optional requested slice size (0 uses pool default).
    #[prost(int64, tag = "2")]
    pub slice_size: i64,
    /// Human-readable trigger reason (e.g. `"watermark_prefetch"`).
    #[prost(string, tag = "3")]
    pub reason: String,
}

/// Request from Edge to migrate a pre-existing standalone local serial pool.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct MigrateStandalonePoolMsg {
    /// Target Hub serial pool identifier.
    #[prost(string, tag = "1")]
    pub pool_id: String,
    /// Highest serial already issued locally on the standalone Edge.
    #[prost(int64, tag = "2")]
    pub reported_high_water_mark: i64,
    /// Optional initial Hub-managed slice size (0 uses pool default).
    #[prost(int64, tag = "3")]
    pub slice_size: i64,
}

/// Upstream Zstd-compressed `Ledger Segment` payload.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct UploadLedgerSegmentMsg {
    /// First Edge ledger sequence number in the segment.
    #[prost(uint64, tag = "1")]
    pub first_seq_no: u64,
    /// Last Edge ledger sequence number in the segment.
    #[prost(uint64, tag = "2")]
    pub last_seq_no: u64,
    /// Zstd-compressed JSON `LedgerSegmentPayload` bytes.
    #[prost(bytes = "vec", tag = "3")]
    pub zstd_payload: Vec<u8>,
}

/// Request to renew the Edge mTLS leaf certificate over the authenticated channel.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct RenewCertificateMsg {
    /// Whether to force renewal outside the default renewal lead window.
    #[prost(bool, tag = "1")]
    pub force_renew: bool,
}

/// Edge health heartbeat message.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct HeartbeatMsg {
    /// Edge node identifier.
    #[prost(string, tag = "1")]
    pub edge_node_id: String,
    /// Number of locally queued print jobs.
    #[prost(uint32, tag = "2")]
    pub queued_jobs: u32,
    /// Number of active local serial leases.
    #[prost(uint32, tag = "3")]
    pub active_lease_count: u32,
    /// Serial pool IDs currently exhausted locally.
    #[prost(string, repeated, tag = "4")]
    pub exhausted_pools: Vec<String>,
    /// Edge UTC unix timestamp in seconds.
    #[prost(uint64, tag = "5")]
    pub timestamp_unix_secs: u64,
    /// Current Raft role (`STANDALONE`, `RAFT_LEADER`, `RAFT_FOLLOWER`, `RAFT_CANDIDATE`, `WITNESS`).
    #[prost(string, tag = "6")]
    pub raft_role: String,
    /// Current Raft election term (`0` for standalone nodes).
    #[prost(uint64, tag = "7")]
    pub raft_term: u64,
    /// Active Raft leader numeric node identifier (`0` if unknown or standalone).
    #[prost(uint64, tag = "8")]
    pub raft_leader_id: u64,
    /// Number of voting members in the Raft cluster (`1` for standalone).
    #[prost(uint32, tag = "9")]
    pub raft_voter_count: u32,
}

/// Explicit Edge acknowledgement of applied downstream sync cursors.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct CursorAckMsg {
    /// Monotonic `template_sync_log.sync_seq` applied by Edge.
    #[prost(uint64, tag = "1")]
    pub template_cursor: u64,
    /// Monotonic `lease_sync_log.sync_seq` applied by Edge.
    #[prost(uint64, tag = "2")]
    pub lease_cursor: u64,
    /// Monotonic Edge ledger sequence number known to Edge.
    #[prost(uint64, tag = "3")]
    pub ledger_last_seq_no: u64,
}

/// Top-level Hub-to-Edge gRPC sync message.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct SyncServerMessage {
    /// Concrete server message variant.
    #[prost(oneof = "ServerSyncPayload", tags = "1, 2, 3, 4, 5, 6, 7, 8")]
    pub payload: Option<ServerSyncPayload>,
}

/// Server message variants sent from Hub to Edge.
#[derive(Clone, PartialEq, Eq, prost::Oneof)]
pub enum ServerSyncPayload {
    /// Handshake response with negotiated TLS group and CNSA key.
    #[prost(message, tag = "1")]
    ServerHello(ServerHelloMsg),
    /// Downstream push of a signed `APPROVED_PROD` template and transitive fragments.
    #[prost(message, tag = "2")]
    PushTemplateBundle(PushTemplateBundleMsg),
    /// Downstream push of an exclusive offline Range Lease.
    #[prost(message, tag = "3")]
    PushRangeLease(PushRangeLeaseMsg),
    /// Confirmation of standalone serial pool migration with initial Hub lease.
    #[prost(message, tag = "4")]
    MigrationAck(MigrationAckMsg),
    /// Confirmation of verified and queued `Ledger Segment` ingestion.
    #[prost(message, tag = "5")]
    LedgerSegmentAck(LedgerSegmentAckMsg),
    /// Renewed Ed25519 mTLS client certificate and private key bundle.
    #[prost(message, tag = "6")]
    RenewedCertificate(RenewedCertificateMsg),
    /// Heartbeat acknowledgement with server time.
    #[prost(message, tag = "7")]
    HeartbeatAck(HeartbeatAckMsg),
    /// Non-fatal sync error reported for a specific client request.
    #[prost(message, tag = "8")]
    SyncError(SyncErrorMsg),
}

/// Hub handshake response.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct ServerHelloMsg {
    /// Hub server version string.
    #[prost(string, tag = "1")]
    pub hub_version: String,
    /// Negotiated TLS 1.3 key-exchange group (e.g. `"X25519MLKEM768"`).
    #[prost(string, tag = "2")]
    pub negotiated_kx_group: String,
    /// Whether CNSA 2.0 `ML-KEM-1024` payload envelopes are active on this stream.
    #[prost(bool, tag = "3")]
    pub cnsa_mode: bool,
    /// Hub `X25519 + ML-KEM-1024` encapsulation key bytes when `cnsa_mode` is true.
    #[prost(bytes = "vec", tag = "4")]
    pub hub_kem_ek: Vec<u8>,
    /// Highest verified Edge ledger sequence number stored on Hub.
    #[prost(uint64, tag = "5")]
    pub server_ledger_seq_no: u64,
    /// Persisted template sync cursor on Hub for this Edge node.
    #[prost(uint64, tag = "6")]
    pub server_template_cursor: u64,
    /// Persisted lease sync cursor on Hub for this Edge node.
    #[prost(uint64, tag = "7")]
    pub server_lease_cursor: u64,
}

/// Transitive fragment dependency bundled inside [`PushTemplateBundleMsg`].
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct FragmentBundleMsg {
    /// Fragment identifier.
    #[prost(string, tag = "1")]
    pub fragment_id: String,
    /// Owning tenant identifier.
    #[prost(string, tag = "2")]
    pub tenant_id: String,
    /// Unique fragment slug.
    #[prost(string, tag = "3")]
    pub slug: String,
    /// Human-readable fragment name.
    #[prost(string, tag = "4")]
    pub name: String,
    /// Lifecycle state string (e.g. `"APPROVED_PROD"`).
    #[prost(string, tag = "5")]
    pub lifecycle_state: String,
    /// Fragment commit identifier.
    #[prost(string, tag = "6")]
    pub commit_id: String,
    /// Optional parent commit identifier.
    #[prost(string, tag = "7")]
    pub parent_commit_id: String,
    /// 64-byte `SHA-512` digest of `ir_payload`.
    #[prost(bytes = "vec", tag = "8")]
    pub content_hash: Vec<u8>,
    /// Canonical fragment IR bytes.
    #[prost(bytes = "vec", tag = "9")]
    pub ir_payload: Vec<u8>,
    /// Author user identifier.
    #[prost(string, tag = "10")]
    pub author_id: String,
    /// Commit message.
    #[prost(string, tag = "11")]
    pub commit_message: String,
    /// Canonical `ApprovalManifest` bytes of the latest `APPROVED` decision, empty when none.
    #[prost(bytes = "vec", tag = "12")]
    pub approval_manifest: Vec<u8>,
    /// Composite PQC suite identifier of the Hub Compliance PQC Authority Key.
    #[prost(uint32, tag = "13")]
    pub approval_suite_id: u32,
    /// Composite PQC signature over `approval_manifest` (`Domain::TemplateApproval`).
    #[prost(bytes = "vec", tag = "14")]
    pub approval_signature: Vec<u8>,
    /// Composite verifying key of the Hub Compliance PQC Authority Key that signed the manifest.
    #[prost(bytes = "vec", tag = "15")]
    pub approval_verifying_key: Vec<u8>,
}

/// Downstream push of an `APPROVED_PROD` template commit and all transitive fragments.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct PushTemplateBundleMsg {
    /// Monotonic `template_sync_log.sync_seq` cursor.
    #[prost(uint64, tag = "1")]
    pub sync_seq: u64,
    /// Template identifier.
    #[prost(string, tag = "2")]
    pub template_id: String,
    /// Owning tenant identifier.
    #[prost(string, tag = "3")]
    pub tenant_id: String,
    /// Unique template slug.
    #[prost(string, tag = "4")]
    pub slug: String,
    /// Human-readable template name.
    #[prost(string, tag = "5")]
    pub name: String,
    /// Template description.
    #[prost(string, tag = "6")]
    pub description: String,
    /// Lifecycle state string (`"APPROVED_PROD"`).
    #[prost(string, tag = "7")]
    pub lifecycle_state: String,
    /// Template commit identifier.
    #[prost(string, tag = "8")]
    pub commit_id: String,
    /// Optional parent commit identifier.
    #[prost(string, tag = "9")]
    pub parent_commit_id: String,
    /// 64-byte `SHA-512` digest of `ir_payload`.
    #[prost(bytes = "vec", tag = "10")]
    pub content_hash: Vec<u8>,
    /// Canonical template IR bytes.
    #[prost(bytes = "vec", tag = "11")]
    pub ir_payload: Vec<u8>,
    /// Author user identifier.
    #[prost(string, tag = "12")]
    pub author_id: String,
    /// Commit message.
    #[prost(string, tag = "13")]
    pub commit_message: String,
    /// All transitive fragment dependencies in topological order (children before parents).
    #[prost(message, repeated, tag = "14")]
    pub fragments: Vec<FragmentBundleMsg>,
    /// Composite PQC suite identifier of the Hub Compliance PQC Authority Key.
    #[prost(uint32, tag = "15")]
    pub approval_suite_id: u32,
    /// Composite PQC signature over `approval_manifest` (`Domain::TemplateApproval`).
    #[prost(bytes = "vec", tag = "16")]
    pub approval_signature: Vec<u8>,
    /// Composite verifying key of the Hub Compliance PQC Authority Key that signed the manifest.
    #[prost(bytes = "vec", tag = "17")]
    pub approval_verifying_key: Vec<u8>,
    /// Canonical `ApprovalManifest` bytes of the latest `APPROVED` decision, empty when none.
    #[prost(bytes = "vec", tag = "18")]
    pub approval_manifest: Vec<u8>,
}

/// Downstream push of an exclusive offline Range Lease.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct PushRangeLeaseMsg {
    /// Monotonic `lease_sync_log.sync_seq` cursor.
    #[prost(uint64, tag = "1")]
    pub sync_seq: u64,
    /// Stable Range Lease identifier.
    #[prost(string, tag = "2")]
    pub lease_id: String,
    /// Owning serial pool identifier.
    #[prost(string, tag = "3")]
    pub pool_id: String,
    /// Owning tenant identifier.
    #[prost(string, tag = "4")]
    pub tenant_id: String,
    /// Human-readable pool name.
    #[prost(string, tag = "5")]
    pub pool_name: String,
    /// Serial scheme (`SSCC_18`, `SGTIN_96`, `GENERIC_NUMERIC`, `DPP_NUMERIC`).
    #[prost(string, tag = "6")]
    pub scheme: String,
    /// Serial prefix (e.g. GS1 company prefix).
    #[prost(string, tag = "7")]
    pub prefix: String,
    /// Pool maximum value.
    #[prost(int64, tag = "8")]
    pub max_value: i64,
    /// Target Edge node identifier.
    #[prost(string, tag = "9")]
    pub edge_node_id: String,
    /// Inclusive lower bound of the leased slice.
    #[prost(int64, tag = "10")]
    pub range_start: i64,
    /// Inclusive upper bound of the leased slice.
    #[prost(int64, tag = "11")]
    pub range_end: i64,
    /// Advisory RFC 3339 expiration timestamp.
    #[prost(string, tag = "12")]
    pub expires_at: String,
    /// Standby pre-fetch watermark percentage (`1..=99`).
    #[prost(uint32, tag = "13")]
    pub watermark_pct: u32,
    /// Pool default slice size.
    #[prost(int64, tag = "14")]
    pub default_slice_size: i64,
}

/// Acknowledgement of standalone serial pool migration.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct MigrationAckMsg {
    /// Migrated serial pool identifier.
    #[prost(string, tag = "1")]
    pub pool_id: String,
    /// Hub pool `next_value` before migration.
    #[prost(int64, tag = "2")]
    pub pool_next_value_before: i64,
    /// Hub pool `next_value` after migration.
    #[prost(int64, tag = "3")]
    pub pool_next_value_after: i64,
    /// Initial Hub-managed Range Lease starting strictly above high-water mark.
    #[prost(message, optional, tag = "4")]
    pub initial_lease: Option<PushRangeLeaseMsg>,
}

/// Acknowledgement of verified `Ledger Segment` ingestion.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct LedgerSegmentAckMsg {
    /// Stored Hub segment identifier.
    #[prost(string, tag = "1")]
    pub segment_id: String,
    /// First ingested sequence number.
    #[prost(uint64, tag = "2")]
    pub first_seq_no: u64,
    /// Last ingested sequence number.
    #[prost(uint64, tag = "3")]
    pub last_seq_no: u64,
    /// Queued S3 WORM archive object key.
    #[prost(string, tag = "4")]
    pub s3_object_key: String,
    /// Whether this exact segment was already ingested (idempotent replay).
    #[prost(bool, tag = "5")]
    pub already_ingested: bool,
}

/// Renewed Ed25519 mTLS client certificate bundle with redacted `Debug` output.
#[derive(Clone, PartialEq, Eq, prost::Message)]
#[prost(skip_debug)]
pub struct RenewedCertificateMsg {
    /// Newly issued PEM-encoded client leaf certificate.
    #[prost(string, tag = "1")]
    pub cert_pem: String,
    /// Newly issued PEM-encoded PKCS#8 private key (redacted in `Debug` output).
    #[prost(string, tag = "2")]
    pub private_key_pem: String,
    /// Hub internal CA root certificate PEM.
    #[prost(string, tag = "3")]
    pub ca_cert_pem: String,
    /// RFC 3339 validity end timestamp.
    #[prost(string, tag = "4")]
    pub not_after: String,
}

impl Debug for RenewedCertificateMsg {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenewedCertificateMsg")
            .field("cert_pem_len", &self.cert_pem.len())
            .field("private_key_pem", &"[REDACTED]")
            .field("ca_cert_pem_len", &self.ca_cert_pem.len())
            .field("not_after", &self.not_after)
            .finish()
    }
}

/// Heartbeat acknowledgement from Hub.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct HeartbeatAckMsg {
    /// Hub UTC unix timestamp in seconds.
    #[prost(uint64, tag = "1")]
    pub server_time_unix_secs: u64,
}

/// Non-fatal sync error reported on the stream.
#[derive(Clone, PartialEq, Eq, prost::Message)]
pub struct SyncErrorMsg {
    /// Machine-readable error code (e.g. `"CONFLICT"`, `"INVALID_INPUT"`).
    #[prost(string, tag = "1")]
    pub code: String,
    /// Human-readable error detail.
    #[prost(string, tag = "2")]
    pub message: String,
}

/// Persisted Hub-side sync cursor snapshot for one Edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeSyncCursorRecord {
    /// Edge node identifier.
    pub edge_node_id: String,
    /// Last acknowledged template sync cursor.
    pub last_template_cursor: u64,
    /// Last acknowledged lease sync cursor.
    pub last_lease_cursor: u64,
    /// Last verified Edge ledger sequence number.
    pub last_ledger_seq_no: u64,
    /// Whether the node negotiated CNSA 2.0 `ML-KEM-1024` payload envelopes.
    pub cnsa_mode: bool,
    /// RFC 3339 timestamp of the last received heartbeat.
    pub last_heartbeat_at: Option<String>,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
    /// Latest reported Raft role (`STANDALONE`, `RAFT_LEADER`, `RAFT_FOLLOWER`, etc.).
    pub raft_role: String,
    /// Latest reported Raft election term (`0` for standalone).
    pub raft_term: u64,
    /// Latest reported Raft leader numeric node identifier, if known.
    pub raft_leader_id: Option<u64>,
    /// Latest reported Raft voter count (`1` for standalone).
    pub raft_voter_count: u32,
    /// Latest reported locally queued print job count.
    pub queued_jobs: u32,
    /// Latest reported active local serial lease count.
    pub active_lease_count: u32,
}

/// Configuration for [`HubGrpcSyncServer`].
#[derive(Clone)]
pub struct HubGrpcSyncConfig {
    /// When `true`, reject any Edge stream that does not enable CNSA 2.0 `ML-KEM-1024` envelopes.
    pub cnsa_mode_required: bool,
    /// Optional Hub `X25519 + ML-KEM-1024` decapsulation key for CNSA 2.0 mode.
    pub cnsa_decapsulation_key: Option<Arc<HybridDecapsulationKey>>,
    /// Maximum gRPC message size in bytes (clamped to [`MAX_GRPC_SYNC_MESSAGE_BYTES`]).
    pub max_message_bytes: usize,
}

impl Default for HubGrpcSyncConfig {
    fn default() -> Self {
        Self {
            cnsa_mode_required: false,
            cnsa_decapsulation_key: None,
            max_message_bytes: MAX_GRPC_SYNC_MESSAGE_BYTES,
        }
    }
}

impl Debug for HubGrpcSyncConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubGrpcSyncConfig")
            .field("cnsa_mode_required", &self.cnsa_mode_required)
            .field(
                "has_cnsa_decapsulation_key",
                &self.cnsa_decapsulation_key.is_some(),
            )
            .field("max_message_bytes", &self.max_message_bytes)
            .finish()
    }
}

/// Wraps plaintext protobuf bytes in a CNSA 2.0 `HybridEnvelope` [`WireFrame`].
///
/// # Errors
///
/// Returns [`HubError::InvalidInput`] if `recipient_ek` is not `X25519MlKem1024Aes256Gcm`
/// or [`HubError::Internal`] if hybrid encapsulation fails.
pub fn wrap_cnsa_wire_frame(
    recipient_ek: &HybridEncapsulationKey,
    edge_node_id: &str,
    direction: &str,
    seq_no: u64,
    plaintext: &[u8],
) -> Result<WireFrame, HubError> {
    if recipient_ek.suite() != SuiteId::X25519MlKem1024Aes256Gcm {
        return Err(HubError::InvalidInput(format!(
            "CNSA 2.0 mode requires X25519+ML-KEM-1024 key, got {}",
            recipient_ek.suite()
        )));
    }
    let aad = build_cnsa_aad(edge_node_id, direction, seq_no);
    let envelope = recipient_ek
        .seal(Domain::Envelope, aad, plaintext)
        .map_err(|err| HubError::Internal(format!("seal CNSA 2.0 sync envelope: {err}")))?;
    Ok(WireFrame {
        version: GRPC_SYNC_WIRE_VERSION,
        encrypted: true,
        seq_no,
        payload: envelope.to_bytes(),
    })
}

/// Opens a CNSA 2.0 `HybridEnvelope` [`WireFrame`] and returns plaintext protobuf bytes.
///
/// # Errors
///
/// Returns [`HubError::InvalidInput`] if the frame is unencrypted or malformed, or
/// [`HubError::Unauthorized`] if decapsulation or AEAD authentication fails.
pub fn unwrap_cnsa_wire_frame(
    decapsulation_key: &HybridDecapsulationKey,
    edge_node_id: &str,
    direction: &str,
    frame: &WireFrame,
) -> Result<Vec<u8>, HubError> {
    if !frame.encrypted {
        return Err(HubError::InvalidInput(
            "expected encrypted CNSA 2.0 WireFrame".to_owned(),
        ));
    }
    let envelope = HybridEnvelope::from_bytes(&frame.payload)
        .map_err(|err| HubError::InvalidInput(format!("malformed CNSA 2.0 envelope: {err}")))?;
    if envelope.suite() != SuiteId::X25519MlKem1024Aes256Gcm {
        return Err(HubError::InvalidInput(format!(
            "CNSA 2.0 frame must use X25519+ML-KEM-1024, got {}",
            envelope.suite()
        )));
    }
    let aad = build_cnsa_aad(edge_node_id, direction, frame.seq_no);
    decapsulation_key
        .open(Domain::Envelope, aad, &envelope)
        .map_err(|err| {
            HubError::Unauthorized(format!("CNSA 2.0 envelope verification failed: {err}"))
        })
}

fn build_cnsa_aad(edge_node_id: &str, direction: &str, seq_no: u64) -> Vec<u8> {
    format!("zetik.sync.v1:{edge_node_id}:{direction}:{seq_no}").into_bytes()
}

/// Pure-Rust `rustls-pure` TLS 1.3 mTLS bidirectional gRPC sync listener for `zetik-hub`.
#[derive(Debug, Clone, Copy)]
pub struct HubGrpcSyncServer;

/// Running handle for [`HubGrpcSyncServer`].
pub struct HubGrpcSyncHandle {
    local_addr: SocketAddr,
    hub_kem_ek_bytes: Vec<u8>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for HubGrpcSyncHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubGrpcSyncHandle")
            .field("local_addr", &self.local_addr)
            .field("hub_kem_ek_len", &self.hub_kem_ek_bytes.len())
            .finish_non_exhaustive()
    }
}

impl HubGrpcSyncHandle {
    /// Returns the actual bound socket address of the gRPC sync listener.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the Hub's `X25519 + ML-KEM-1024` public encapsulation key bytes for CNSA 2.0 mode.
    #[must_use]
    pub fn hub_kem_ek_bytes(&self) -> &[u8] {
        &self.hub_kem_ek_bytes
    }

    /// Gracefully shuts down the gRPC sync server and waits for its task to exit.
    pub async fn shutdown(self) {
        let tx = self.shutdown_tx.lock().ok().and_then(|mut g| g.take());
        if let Some(sender) = tx {
            let _ = sender.send(());
        }
        let handle = self.task.lock().ok().and_then(|mut g| g.take());
        if let Some(join_handle) = handle {
            let _ = join_handle.await;
        }
    }
}

/// Per-connection authenticated mTLS identity attached by [`TonicTlsStream`].
#[derive(Debug, Clone)]
struct EdgeSyncConnectInfo {
    edge_node_id: String,
    cert_fingerprint_sha256: String,
    negotiated_kx_group: String,
}

/// Adapter implementing `tonic`'s `Connected` trait over a `tokio_rustls` TLS 1.3 stream.
struct TonicTlsStream {
    inner: TlsStream<TcpStream>,
    connect_info: EdgeSyncConnectInfo,
}

impl Connected for TonicTlsStream {
    type ConnectInfo = EdgeSyncConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.connect_info.clone()
    }
}

impl AsyncRead for TonicTlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for TonicTlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[derive(Clone)]
struct EdgeSyncServiceState {
    store: HubStore,
    cnsa_mode_required: bool,
    cnsa_dk: Arc<HybridDecapsulationKey>,
    hub_kem_ek_bytes: Vec<u8>,
    max_message_bytes: usize,
    stream_shutdown_rx: watch::Receiver<bool>,
}

#[derive(Clone)]
struct EdgeSyncGrpcService {
    state: Arc<EdgeSyncServiceState>,
}

impl NamedService for EdgeSyncGrpcService {
    const NAME: &'static str = "zetik.hub.sync.v1.EdgeSyncService";
}

impl tower::Service<http::Request<TonicBody>> for EdgeSyncGrpcService {
    type Response = http::Response<TonicBody>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<TonicBody>) -> Self::Future {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            if req.uri().path() == EDGE_SYNC_GRPC_PATH {
                let codec = ProstCodec::<WireFrame, WireFrame>::default();
                let mut grpc = Grpc::new(codec)
                    .max_decoding_message_size(state.max_message_bytes)
                    .max_encoding_message_size(state.max_message_bytes);
                let svc = EdgeSyncStreamHandler { state };
                Ok(grpc.streaming(svc, req).await)
            } else {
                let status = Status::unimplemented(format!(
                    "unknown gRPC sync method: {}",
                    req.uri().path()
                ));
                Ok(status.into_http())
            }
        })
    }
}

struct EdgeSyncStreamHandler {
    state: Arc<EdgeSyncServiceState>,
}

type SyncResponseStream =
    Pin<Box<dyn tokio_stream::Stream<Item = Result<WireFrame, Status>> + Send + 'static>>;

impl StreamingService<WireFrame> for EdgeSyncStreamHandler {
    type Response = WireFrame;
    type ResponseStream = SyncResponseStream;
    type Future =
        Pin<Box<dyn Future<Output = Result<Response<Self::ResponseStream>, Status>> + Send>>;

    fn call(&mut self, request: Request<Streaming<WireFrame>>) -> Self::Future {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let connect_info = request
                .extensions()
                .get::<EdgeSyncConnectInfo>()
                .cloned()
                .ok_or_else(|| {
                    Status::unauthenticated("missing mTLS 1.3 client certificate identity")
                })?;

            if state.store.is_edge_node_revoked(&connect_info.edge_node_id) {
                return Err(Status::permission_denied(
                    "edge node certificate has been revoked",
                ));
            }

            let inbound = request.into_inner();
            let (tx, rx) = mpsc::channel::<Result<WireFrame, Status>>(STREAM_OUTBOUND_CAPACITY);

            tokio::spawn(async move {
                run_edge_sync_stream(state, connect_info, inbound, tx).await;
            });

            let stream: SyncResponseStream = Box::pin(ReceiverStream::new(rx));
            Ok(Response::new(stream))
        })
    }
}

impl HubGrpcSyncServer {
    /// Binds `bind_addr` and serves bidirectional PQC mTLS 1.3 gRPC sync streams.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Tls`] if the `rustls-pure` TLS 1.3 server configuration fails,
    /// [`HubError::Internal`] if CNSA key generation fails, or [`HubError::Io`] on bind error.
    #[expect(
        clippy::too_many_lines,
        reason = "TLS 1.3 mTLS setup, accept loop, and tonic server wiring stay cohesive in bind"
    )]
    pub async fn bind(
        bind_addr: SocketAddr,
        store: HubStore,
        config: HubGrpcSyncConfig,
    ) -> Result<HubGrpcSyncHandle, HubError> {
        let (server_cert_der, server_key_der) = store.server_tls_identity()?;
        let verifier = Arc::new(RevocationAwareClientVerifier {
            pki_state: store.pki_runtime_state(),
        });

        let provider = Arc::new(rustls_pure::provider());
        let key_der = PrivateKeyDer::try_from(server_key_der)
            .map_err(|err| HubError::Tls(format!("invalid Hub gRPC server key DER: {err}")))?;
        let mut server_config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| HubError::Tls(format!("configure TLS 1.3 for gRPC: {err}")))?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![CertificateDer::from(server_cert_der)], key_der)
            .map_err(|err| HubError::Tls(format!("configure Hub gRPC server cert: {err}")))?;
        server_config.alpn_protocols = vec![b"h2".to_vec()];
        // Disable TLS 1.3 tickets so every new mTLS handshake checks the live revocation denylist.
        server_config.send_tls13_tickets = 0;
        server_config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});

        let cnsa_dk = match config.cnsa_decapsulation_key {
            Some(dk) => {
                if dk.suite() != SuiteId::X25519MlKem1024Aes256Gcm {
                    return Err(HubError::InvalidInput(format!(
                        "Hub CNSA decapsulation key must use X25519+ML-KEM-1024, got {}",
                        dk.suite()
                    )));
                }
                dk
            }
            None => Arc::new(
                HybridDecapsulationKey::generate(SuiteId::X25519MlKem1024Aes256Gcm)
                    .map_err(|err| HubError::Internal(format!("generate Hub CNSA key: {err}")))?,
            ),
        };
        let hub_kem_ek_bytes = cnsa_dk.encapsulation_key().to_bytes();

        let acceptor = TlsAcceptor::from(Arc::new(server_config));
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|err| HubError::Io(format!("bind gRPC sync {bind_addr}: {err}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| HubError::Io(format!("resolve gRPC sync local_addr: {err}")))?;

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let (accept_shutdown_tx, mut accept_shutdown_rx) = oneshot::channel::<()>();
        let (stream_shutdown_tx, stream_shutdown_rx) = watch::channel(false);
        let (conn_tx, conn_rx) =
            mpsc::channel::<Result<TonicTlsStream, std::io::Error>>(ACCEPT_CHANNEL_CAPACITY);

        let accept_store = store.clone();
        let accept_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut accept_shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((tcp, _peer)) = accept_res else {
                            continue;
                        };
                        let acceptor_clone = acceptor.clone();
                        let tx_clone = conn_tx.clone();
                        let store_clone = accept_store.clone();
                        tokio::spawn(async move {
                            let Ok(Ok(tls_stream)) = tokio::time::timeout(
                                TLS_HANDSHAKE_TIMEOUT,
                                acceptor_clone.accept(tcp),
                            )
                            .await
                            else {
                                return;
                            };
                            let Some(info) = extract_connect_info(&tls_stream) else {
                                return;
                            };
                            if store_clone.is_edge_node_revoked(&info.edge_node_id) {
                                return;
                            }
                            let _ = tx_clone
                                .send(Ok(TonicTlsStream {
                                    inner: tls_stream,
                                    connect_info: info,
                                }))
                                .await;
                        });
                    }
                }
            }
        });

        let max_message_bytes = config
            .max_message_bytes
            .clamp(1024, MAX_GRPC_SYNC_MESSAGE_BYTES);
        let svc_state = Arc::new(EdgeSyncServiceState {
            store,
            cnsa_mode_required: config.cnsa_mode_required,
            cnsa_dk,
            hub_kem_ek_bytes: hub_kem_ek_bytes.clone(),
            max_message_bytes,
            stream_shutdown_rx,
        });
        let service = EdgeSyncGrpcService { state: svc_state };

        let task = tokio::spawn(async move {
            let incoming = ReceiverStream::new(conn_rx);
            let _ = TonicServer::builder()
                .add_service(service)
                .serve_with_incoming_shutdown(incoming, async move {
                    let _ = shutdown_rx.await;
                    let _ = stream_shutdown_tx.send(true);
                    let _ = accept_shutdown_tx.send(());
                })
                .await;
            let _ = accept_task.await;
        });

        Ok(HubGrpcSyncHandle {
            local_addr,
            hub_kem_ek_bytes,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            task: Mutex::new(Some(task)),
        })
    }
}

fn extract_connect_info(tls_stream: &TlsStream<TcpStream>) -> Option<EdgeSyncConnectInfo> {
    let (_, conn) = tls_stream.get_ref();
    let certs = conn.peer_certificates()?;
    let leaf = certs.first()?;
    let edge_node_id = extract_edge_node_id_from_cert_der(leaf.as_ref()).ok()?;
    let cert_fingerprint_sha256 = encode_hex(&compute_sha256(leaf.as_ref()));
    let negotiated_kx_group = conn
        .negotiated_key_exchange_group()
        .map_or_else(|| "UNKNOWN".to_owned(), |g| format_named_group(g.name()));
    Some(EdgeSyncConnectInfo {
        edge_node_id,
        cert_fingerprint_sha256,
        negotiated_kx_group,
    })
}

struct StreamCryptoState {
    edge_node_id: String,
    cnsa_enabled: bool,
    hub_dk: Arc<HybridDecapsulationKey>,
    edge_ek: Option<HybridEncapsulationKey>,
    outbound_seq: u64,
}

impl StreamCryptoState {
    fn encode_server_msg(&mut self, msg: &SyncServerMessage) -> Result<WireFrame, Status> {
        let mut raw = Vec::with_capacity(msg.encoded_len());
        msg.encode(&mut raw)
            .map_err(|err| Status::internal(format!("encode server sync message: {err}")))?;
        self.outbound_seq = self.outbound_seq.saturating_add(1);
        let seq_no = self.outbound_seq;

        if self.cnsa_enabled {
            let edge_ek = self.edge_ek.as_ref().ok_or_else(|| {
                Status::failed_precondition("CNSA 2.0 mode missing edge encapsulation key")
            })?;
            wrap_cnsa_wire_frame(edge_ek, &self.edge_node_id, "hub->edge", seq_no, &raw)
                .map_err(|err| Status::internal(err.to_string()))
        } else {
            Ok(WireFrame {
                version: GRPC_SYNC_WIRE_VERSION,
                encrypted: false,
                seq_no,
                payload: raw,
            })
        }
    }

    fn decode_client_frame(&self, frame: &WireFrame) -> Result<SyncClientMessage, Status> {
        let raw = if self.cnsa_enabled {
            unwrap_cnsa_wire_frame(&self.hub_dk, &self.edge_node_id, "edge->hub", frame)
                .map_err(|err| Status::permission_denied(err.to_string()))?
        } else if frame.encrypted {
            return Err(Status::invalid_argument(
                "unexpected encrypted frame on non-CNSA stream",
            ));
        } else {
            frame.payload.clone()
        };

        SyncClientMessage::decode(raw.as_slice())
            .map_err(|err| Status::invalid_argument(format!("decode client sync message: {err}")))
    }
}

async fn send_frame(
    tx: &mpsc::Sender<Result<WireFrame, Status>>,
    frame: Result<WireFrame, Status>,
) -> bool {
    tx.send(frame).await.is_ok()
}

#[expect(
    clippy::too_many_lines,
    reason = "bidirectional stream handshake, replay, and select loop share stream state"
)]
async fn run_edge_sync_stream(
    state: Arc<EdgeSyncServiceState>,
    connect_info: EdgeSyncConnectInfo,
    mut inbound: Streaming<WireFrame>,
    tx: mpsc::Sender<Result<WireFrame, Status>>,
) {
    let edge_node_id = connect_info.edge_node_id.clone();

    // Subscribe to Hub broadcast events before initial cursor replay to avoid missing concurrent mutations.
    let mut events_rx = state.store.sync_events.subscribe();

    // 1. Read initial ClientHello frame (plaintext or CNSA-wrapped to Hub's KEM public key).
    let first_frame = match inbound.next().await {
        Some(Ok(frame)) => frame,
        Some(Err(status)) => {
            let _ = send_frame(&tx, Err(status)).await;
            return;
        }
        None => return,
    };

    if state.store.is_edge_node_revoked(&edge_node_id) {
        let _ = send_frame(
            &tx,
            Err(Status::permission_denied(
                "edge node certificate has been revoked",
            )),
        )
        .await;
        return;
    }

    let hello_raw = if first_frame.encrypted {
        match unwrap_cnsa_wire_frame(&state.cnsa_dk, &edge_node_id, "edge->hub", &first_frame) {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = send_frame(&tx, Err(Status::permission_denied(err.to_string()))).await;
                return;
            }
        }
    } else if state.cnsa_mode_required {
        let _ = send_frame(
            &tx,
            Err(Status::failed_precondition(
                "Hub requires CNSA 2.0 ML-KEM-1024 payload envelopes",
            )),
        )
        .await;
        return;
    } else {
        first_frame.payload.clone()
    };

    let Ok(SyncClientMessage {
        payload: Some(ClientSyncPayload::ClientHello(hello_msg)),
    }) = SyncClientMessage::decode(hello_raw.as_slice())
    else {
        let _ = send_frame(
            &tx,
            Err(Status::invalid_argument(
                "first gRPC sync frame must be ClientHello",
            )),
        )
        .await;
        return;
    };

    if hello_msg.edge_node_id != edge_node_id {
        let _ = send_frame(
            &tx,
            Err(Status::permission_denied(
                "ClientHello edge_node_id does not match mTLS certificate identity",
            )),
        )
        .await;
        return;
    }

    if state.cnsa_mode_required && !hello_msg.cnsa_mode {
        let _ = send_frame(
            &tx,
            Err(Status::failed_precondition(
                "Hub requires CNSA 2.0 ML-KEM-1024 mode",
            )),
        )
        .await;
        return;
    }

    let edge_ek = if hello_msg.cnsa_mode {
        match HybridEncapsulationKey::from_bytes(&hello_msg.edge_kem_ek) {
            Ok(ek) if ek.suite() == SuiteId::X25519MlKem1024Aes256Gcm => Some(ek),
            Ok(other) => {
                let _ = send_frame(
                    &tx,
                    Err(Status::invalid_argument(format!(
                        "CNSA 2.0 requires X25519+ML-KEM-1024 key, got {}",
                        other.suite()
                    ))),
                )
                .await;
                return;
            }
            Err(err) => {
                let _ = send_frame(
                    &tx,
                    Err(Status::invalid_argument(format!(
                        "invalid edge_kem_ek: {err}"
                    ))),
                )
                .await;
                return;
            }
        }
    } else {
        None
    };

    let edge_node = match state.store.get_edge_node(&edge_node_id).await {
        Ok(node) => node,
        Err(err) => {
            let _ = send_frame(&tx, Err(Status::not_found(err.to_string()))).await;
            return;
        }
    };

    let mut crypto = StreamCryptoState {
        edge_node_id: edge_node_id.clone(),
        cnsa_enabled: hello_msg.cnsa_mode,
        hub_dk: Arc::clone(&state.cnsa_dk),
        edge_ek,
        outbound_seq: 0,
    };

    // Persist/update cursor row and read Hub's last verified ledger seq_no.
    let server_cursor = match state
        .store
        .upsert_edge_sync_hello(
            &edge_node_id,
            hello_msg.template_cursor,
            hello_msg.lease_cursor,
            hello_msg.cnsa_mode,
            if hello_msg.edge_kem_ek.is_empty() {
                None
            } else {
                Some(hello_msg.edge_kem_ek.as_slice())
            },
        )
        .await
    {
        Ok(c) => c,
        Err(err) => {
            let _ = send_frame(&tx, Err(Status::internal(err.to_string()))).await;
            return;
        }
    };

    // Send ServerHello (encrypted under Edge's ML-KEM-1024 key if CNSA mode is active).
    let server_hello = SyncServerMessage {
        payload: Some(ServerSyncPayload::ServerHello(ServerHelloMsg {
            hub_version: env!("CARGO_PKG_VERSION").to_owned(),
            negotiated_kx_group: connect_info.negotiated_kx_group.clone(),
            cnsa_mode: crypto.cnsa_enabled,
            hub_kem_ek: if crypto.cnsa_enabled {
                state.hub_kem_ek_bytes.clone()
            } else {
                Vec::new()
            },
            server_ledger_seq_no: server_cursor.last_ledger_seq_no,
            server_template_cursor: server_cursor.last_template_cursor,
            server_lease_cursor: server_cursor.last_lease_cursor,
        })),
    };
    let hello_out = match crypto.encode_server_msg(&server_hello) {
        Ok(frame) => frame,
        Err(status) => {
            let _ = send_frame(&tx, Err(status)).await;
            return;
        }
    };
    if !send_frame(&tx, Ok(hello_out)).await {
        return;
    }

    let mut last_pushed_template_seq = hello_msg.template_cursor;
    let mut last_pushed_lease_seq = hello_msg.lease_cursor;

    // 2. Initial catch-up replay for templates and leases missed while offline.
    if !replay_pending_templates(
        &state.store,
        &edge_node.tenant_id,
        &edge_node.site_id,
        edge_node.line_id.as_deref(),
        &mut last_pushed_template_seq,
        &mut crypto,
        &tx,
    )
    .await
    {
        return;
    }

    if !replay_pending_leases(
        &state.store,
        &edge_node_id,
        &mut last_pushed_lease_seq,
        &mut crypto,
        &tx,
    )
    .await
    {
        return;
    }

    let edge_actor = AuthenticatedPrincipal {
        user_id: format!("edge:{edge_node_id}"),
        username: edge_node_id.clone(),
        session_id: format!(
            "grpc:{edge_node_id}:{}",
            connect_info.cert_fingerprint_sha256
        ),
        is_break_glass: false,
        assignments: Vec::new(),
    };

    // 3. Steady-state bidirectional loop.
    let mut stream_shutdown_rx = state.stream_shutdown_rx.clone();
    loop {
        if *stream_shutdown_rx.borrow() {
            let _ = send_frame(
                &tx,
                Err(Status::unavailable("Hub gRPC server shutting down")),
            )
            .await;
            break;
        }
        tokio::select! {
            biased;
            _ = stream_shutdown_rx.changed() => {
                let _ = send_frame(&tx, Err(Status::unavailable("Hub gRPC server shutting down"))).await;
                break;
            }
            event = events_rx.recv() => {
                match event {
                    Ok(HubSyncEvent::NodeRevoked { edge_node_id: revoked_id })
                        if revoked_id == edge_node_id =>
                    {
                        let _ = send_frame(
                            &tx,
                            Err(Status::permission_denied(
                                "edge node revoked on Hub; terminating sync stream",
                            )),
                        )
                        .await;
                        break;
                    }
                    Ok(HubSyncEvent::TemplateApproved { tenant_id, .. })
                        if tenant_id == edge_node.tenant_id =>
                    {
                        if state.store.is_edge_node_revoked(&edge_node_id) {
                            let _ = send_frame(
                                &tx,
                                Err(Status::permission_denied("edge node revoked")),
                            )
                            .await;
                            break;
                        }
                        if !replay_pending_templates(
                            &state.store,
                            &edge_node.tenant_id,
                            &edge_node.site_id,
                            edge_node.line_id.as_deref(),
                            &mut last_pushed_template_seq,
                            &mut crypto,
                            &tx,
                        )
                        .await
                        {
                            break;
                        }
                    }
                    Ok(HubSyncEvent::LeaseAllocated { edge_node_id: target_id, .. })
                        if target_id == edge_node_id =>
                    {
                        if !replay_pending_leases(
                            &state.store,
                            &edge_node_id,
                            &mut last_pushed_lease_seq,
                            &mut crypto,
                            &tx,
                        )
                        .await
                        {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if state.store.is_edge_node_revoked(&edge_node_id) {
                            let _ = send_frame(
                                &tx,
                                Err(Status::permission_denied("edge node revoked")),
                            )
                            .await;
                            break;
                        }
                        let _ = replay_pending_templates(
                            &state.store,
                            &edge_node.tenant_id,
                            &edge_node.site_id,
                            edge_node.line_id.as_deref(),
                            &mut last_pushed_template_seq,
                            &mut crypto,
                            &tx,
                        )
                        .await;
                        let _ = replay_pending_leases(
                            &state.store,
                            &edge_node_id,
                            &mut last_pushed_lease_seq,
                            &mut crypto,
                            &tx,
                        )
                        .await;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            next_in = inbound.next() => {
                let Some(Ok(frame)) = next_in else {
                    break;
                };

                if state.store.is_edge_node_revoked(&edge_node_id) {
                    let _ = send_frame(
                        &tx,
                        Err(Status::permission_denied(
                            "edge node certificate has been revoked",
                        )),
                    )
                    .await;
                    break;
                }

                let msg = match crypto.decode_client_frame(&frame) {
                    Ok(m) => m,
                    Err(status) => {
                        let _ = send_frame(&tx, Err(status)).await;
                        break;
                    }
                };

                if !handle_client_message(
                    &state.store,
                    &edge_actor,
                    &edge_node_id,
                    msg,
                    &mut last_pushed_lease_seq,
                    &mut crypto,
                    &tx,
                )
                .await
                {
                    break;
                }
            }
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "single exhaustive dispatch over all ClientSyncPayload variants"
)]
async fn handle_client_message(
    store: &HubStore,
    edge_actor: &AuthenticatedPrincipal,
    edge_node_id: &str,
    msg: SyncClientMessage,
    last_pushed_lease_seq: &mut u64,
    crypto: &mut StreamCryptoState,
    tx: &mpsc::Sender<Result<WireFrame, Status>>,
) -> bool {
    let Some(payload) = msg.payload else {
        return true;
    };

    let response: Option<SyncServerMessage> = match payload {
        ClientSyncPayload::ClientHello(_) => Some(sync_error_msg(
            "PROTOCOL_ERROR",
            "duplicate ClientHello on active stream",
        )),
        ClientSyncPayload::RequestRangeLease(req) => {
            let slice_size = (req.slice_size > 0).then_some(req.slice_size);
            let alloc_req = AllocateSerialLeaseRequest {
                edge_node_id: edge_node_id.to_owned(),
                slice_size,
                advisory_ttl_secs: None,
            };
            match store
                .allocate_serial_lease(edge_actor, &req.pool_id, &alloc_req)
                .await
            {
                Ok(lease) => match store.build_push_range_lease_msg(&lease.id).await {
                    Ok(push) => {
                        if push.sync_seq > *last_pushed_lease_seq {
                            *last_pushed_lease_seq = push.sync_seq;
                        }
                        Some(SyncServerMessage {
                            payload: Some(ServerSyncPayload::PushRangeLease(push)),
                        })
                    }
                    Err(err) => Some(sync_error_msg("INTERNAL", &err.to_string())),
                },
                Err(err) => Some(sync_error_msg(hub_error_code(&err), &err.to_string())),
            }
        }
        ClientSyncPayload::MigrateStandalonePool(req) => {
            let slice_size = (req.slice_size > 0).then_some(req.slice_size);
            let mig_req = MigrateStandalonePoolRequest {
                edge_node_id: edge_node_id.to_owned(),
                high_water_mark: req.reported_high_water_mark,
                initial_slice_size: slice_size,
                advisory_ttl_secs: None,
            };
            match store
                .migrate_standalone_pool(edge_actor, &req.pool_id, &mig_req)
                .await
            {
                Ok(res) => match store
                    .build_push_range_lease_msg(&res.initial_lease.id)
                    .await
                {
                    Ok(push) => {
                        if push.sync_seq > *last_pushed_lease_seq {
                            *last_pushed_lease_seq = push.sync_seq;
                        }
                        Some(SyncServerMessage {
                            payload: Some(ServerSyncPayload::MigrationAck(MigrationAckMsg {
                                pool_id: req.pool_id,
                                pool_next_value_before: res.migration.pool_next_value_before,
                                pool_next_value_after: res.migration.pool_next_value_after,
                                initial_lease: Some(push),
                            })),
                        })
                    }
                    Err(err) => Some(sync_error_msg("INTERNAL", &err.to_string())),
                },
                Err(err) => Some(sync_error_msg(hub_error_code(&err), &err.to_string())),
            }
        }
        ClientSyncPayload::UploadLedgerSegment(req) => {
            match store
                .ingest_ledger_segment(edge_node_id, &req.zstd_payload)
                .await
            {
                Ok(res) => {
                    let _ = store
                        .update_edge_ledger_cursor(edge_node_id, res.last_seq_no)
                        .await;
                    Some(SyncServerMessage {
                        payload: Some(ServerSyncPayload::LedgerSegmentAck(LedgerSegmentAckMsg {
                            segment_id: res.segment_id,
                            first_seq_no: res.first_seq_no,
                            last_seq_no: res.last_seq_no,
                            s3_object_key: res.s3_object_key,
                            already_ingested: res.already_ingested,
                        })),
                    })
                }
                Err(err) => Some(sync_error_msg(hub_error_code(&err), &err.to_string())),
            }
        }
        ClientSyncPayload::RenewCertificate(req) => {
            match store
                .renew_edge_certificate(edge_node_id, req.force_renew)
                .await
            {
                Ok(renewed) => Some(SyncServerMessage {
                    payload: Some(ServerSyncPayload::RenewedCertificate(
                        RenewedCertificateMsg {
                            cert_pem: renewed.cert_pem,
                            private_key_pem: renewed.private_key_pem,
                            ca_cert_pem: renewed.ca_cert_pem,
                            not_after: renewed.not_after,
                        },
                    )),
                }),
                Err(err) => Some(sync_error_msg(hub_error_code(&err), &err.to_string())),
            }
        }
        ClientSyncPayload::Heartbeat(hb) => {
            let _ = store.record_edge_heartbeat(edge_node_id, &hb).await;
            let now_unix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0_u64, |d| d.as_secs());
            Some(SyncServerMessage {
                payload: Some(ServerSyncPayload::HeartbeatAck(HeartbeatAckMsg {
                    server_time_unix_secs: now_unix,
                })),
            })
        }
        ClientSyncPayload::CursorAck(ack) => {
            let _ = store
                .update_edge_sync_cursors(
                    edge_node_id,
                    ack.template_cursor,
                    ack.lease_cursor,
                    ack.ledger_last_seq_no,
                )
                .await;
            None
        }
    };

    if let Some(resp_msg) = response {
        match crypto.encode_server_msg(&resp_msg) {
            Ok(frame) => return send_frame(tx, Ok(frame)).await,
            Err(status) => {
                let _ = send_frame(tx, Err(status)).await;
                return false;
            }
        }
    }
    true
}

fn sync_error_msg(code: &str, message: &str) -> SyncServerMessage {
    SyncServerMessage {
        payload: Some(ServerSyncPayload::SyncError(SyncErrorMsg {
            code: code.to_owned(),
            message: message.to_owned(),
        })),
    }
}

const fn hub_error_code(err: &HubError) -> &'static str {
    match err {
        HubError::InvalidInput(_) => "INVALID_INPUT",
        HubError::NotFound(_) => "NOT_FOUND",
        HubError::Conflict(_) => "CONFLICT",
        HubError::Unauthorized(_) => "UNAUTHORIZED",
        HubError::Forbidden(_) => "FORBIDDEN",
        HubError::TooManyAttempts(_) => "TOO_MANY_ATTEMPTS",
        HubError::Database(_) => "DATABASE",
        HubError::Tls(_) => "TLS",
        HubError::Io(_) => "IO",
        HubError::Internal(_) => "INTERNAL",
    }
}

async fn replay_pending_templates(
    store: &HubStore,
    tenant_id: &str,
    site_id: &str,
    line_id: Option<&str>,
    last_pushed_seq: &mut u64,
    crypto: &mut StreamCryptoState,
    tx: &mpsc::Sender<Result<WireFrame, Status>>,
) -> bool {
    let bundles = match store
        .fetch_pending_template_bundles(tenant_id, site_id, line_id, *last_pushed_seq)
        .await
    {
        Ok(b) => b,
        Err(err) => {
            let _ = send_frame(tx, Err(Status::internal(err.to_string()))).await;
            return false;
        }
    };

    for bundle in bundles {
        let seq = bundle.sync_seq;
        let msg = SyncServerMessage {
            payload: Some(ServerSyncPayload::PushTemplateBundle(bundle)),
        };
        let frame = match crypto.encode_server_msg(&msg) {
            Ok(f) => f,
            Err(status) => {
                let _ = send_frame(tx, Err(status)).await;
                return false;
            }
        };
        if !send_frame(tx, Ok(frame)).await {
            return false;
        }
        *last_pushed_seq = seq;
    }
    true
}

async fn replay_pending_leases(
    store: &HubStore,
    edge_node_id: &str,
    last_pushed_seq: &mut u64,
    crypto: &mut StreamCryptoState,
    tx: &mpsc::Sender<Result<WireFrame, Status>>,
) -> bool {
    let leases = match store
        .fetch_pending_lease_pushes(edge_node_id, *last_pushed_seq)
        .await
    {
        Ok(l) => l,
        Err(err) => {
            let _ = send_frame(tx, Err(Status::internal(err.to_string()))).await;
            return false;
        }
    };

    for lease in leases {
        let seq = lease.sync_seq;
        let msg = SyncServerMessage {
            payload: Some(ServerSyncPayload::PushRangeLease(lease)),
        };
        let frame = match crypto.encode_server_msg(&msg) {
            Ok(f) => f,
            Err(status) => {
                let _ = send_frame(tx, Err(status)).await;
                return false;
            }
        };
        if !send_frame(tx, Ok(frame)).await {
            return false;
        }
        *last_pushed_seq = seq;
    }
    true
}

/// Signed `ApprovalManifest` columns streamed next to a template or fragment commit.
struct SignedApprovalColumns {
    suite_id: u32,
    signature: Vec<u8>,
    verifying_key: Vec<u8>,
    manifest: Vec<u8>,
}

impl SignedApprovalColumns {
    /// Reads `suite_id, manifest_signature, verifying_key, manifest_bytes` starting at `first`.
    fn from_row(row: &tokio_postgres::Row, first: usize) -> Self {
        Self {
            suite_id: row
                .get::<_, Option<i32>>(first)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0),
            signature: row.get::<_, Option<Vec<u8>>>(first + 1).unwrap_or_default(),
            verifying_key: row.get::<_, Option<Vec<u8>>>(first + 2).unwrap_or_default(),
            manifest: row.get::<_, Option<Vec<u8>>>(first + 3).unwrap_or_default(),
        }
    }
}

impl HubStore {
    /// Returns the persisted Hub-side sync cursor record for `edge_node_id`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_edge_sync_cursor(
        &self,
        edge_node_id: &str,
    ) -> Result<Option<EdgeSyncCursorRecord>, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT edge_node_id, last_template_cursor, last_lease_cursor, last_ledger_seq_no,
                        cnsa_mode, last_heartbeat_at, updated_at, raft_role, raft_term,
                        raft_leader_id, raft_voter_count, queued_jobs, active_lease_count
                 FROM edge_sync_cursors
                 WHERE edge_node_id = $1",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(row.map(|r| row_to_edge_sync_cursor(&r)))
    }

    /// Lists persisted sync cursors and Raft health for all Edge nodes under `site_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_site_edge_sync_status(
        &self,
        site_id: &str,
    ) -> Result<Vec<EdgeSyncCursorRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT c.edge_node_id, c.last_template_cursor, c.last_lease_cursor,
                        c.last_ledger_seq_no, c.cnsa_mode, c.last_heartbeat_at, c.updated_at,
                        c.raft_role, c.raft_term, c.raft_leader_id, c.raft_voter_count,
                        c.queued_jobs, c.active_lease_count
                 FROM edge_sync_cursors c
                 JOIN edge_nodes e ON e.id = c.edge_node_id
                 WHERE e.site_id = $1
                 ORDER BY e.created_at, e.id",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows.iter().map(row_to_edge_sync_cursor).collect())
    }

    pub(crate) async fn upsert_edge_sync_hello(
        &self,
        edge_node_id: &str,
        template_cursor: u64,
        lease_cursor: u64,
        cnsa_mode: bool,
        edge_kem_ek: Option<&[u8]>,
    ) -> Result<EdgeSyncCursorRecord, HubError> {
        let client = self.get_client().await?;
        let now = now_rfc3339();
        let tpl_i64 = i64::try_from(template_cursor).unwrap_or(i64::MAX);
        let lease_i64 = i64::try_from(lease_cursor).unwrap_or(i64::MAX);

        let max_ledger_row = client
            .query_one(
                "SELECT COALESCE(MAX(seq_no), 0) FROM edge_ledger_entries WHERE edge_node_id = $1",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?;
        let hub_ledger_seq: i64 = max_ledger_row.get(0);

        let row = client
            .query_one(
                "INSERT INTO edge_sync_cursors (
                    edge_node_id, last_template_cursor, last_lease_cursor, last_ledger_seq_no,
                    cnsa_mode, edge_kem_ek, last_heartbeat_at, updated_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $7)
                 ON CONFLICT (edge_node_id) DO UPDATE SET
                    last_template_cursor = GREATEST(edge_sync_cursors.last_template_cursor, EXCLUDED.last_template_cursor),
                    last_lease_cursor = GREATEST(edge_sync_cursors.last_lease_cursor, EXCLUDED.last_lease_cursor),
                    last_ledger_seq_no = GREATEST(edge_sync_cursors.last_ledger_seq_no, EXCLUDED.last_ledger_seq_no),
                    cnsa_mode = EXCLUDED.cnsa_mode,
                    edge_kem_ek = COALESCE(EXCLUDED.edge_kem_ek, edge_sync_cursors.edge_kem_ek),
                    last_heartbeat_at = EXCLUDED.last_heartbeat_at,
                    updated_at = EXCLUDED.updated_at
                 RETURNING edge_node_id, last_template_cursor, last_lease_cursor, last_ledger_seq_no,
                           cnsa_mode, last_heartbeat_at, updated_at, raft_role, raft_term,
                           raft_leader_id, raft_voter_count, queued_jobs, active_lease_count",
                &[
                    &edge_node_id,
                    &tpl_i64,
                    &lease_i64,
                    &hub_ledger_seq,
                    &cnsa_mode,
                    &edge_kem_ek,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        let _ = client
            .execute(
                "UPDATE edge_nodes SET last_seen_at = $2, updated_at = $2 WHERE id = $1",
                &[&edge_node_id, &now],
            )
            .await;

        Ok(row_to_edge_sync_cursor(&row))
    }

    pub(crate) async fn update_edge_sync_cursors(
        &self,
        edge_node_id: &str,
        template_cursor: u64,
        lease_cursor: u64,
        ledger_last_seq_no: u64,
    ) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let now = now_rfc3339();
        let tpl_i64 = i64::try_from(template_cursor).unwrap_or(i64::MAX);
        let lease_i64 = i64::try_from(lease_cursor).unwrap_or(i64::MAX);
        let ledger_i64 = i64::try_from(ledger_last_seq_no).unwrap_or(i64::MAX);
        client
            .execute(
                "UPDATE edge_sync_cursors
                 SET last_template_cursor = GREATEST(last_template_cursor, $2),
                     last_lease_cursor = GREATEST(last_lease_cursor, $3),
                     last_ledger_seq_no = GREATEST(last_ledger_seq_no, $4),
                     updated_at = $5
                 WHERE edge_node_id = $1",
                &[&edge_node_id, &tpl_i64, &lease_i64, &ledger_i64, &now],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    pub(crate) async fn update_edge_ledger_cursor(
        &self,
        edge_node_id: &str,
        last_seq_no: u64,
    ) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let now = now_rfc3339();
        let seq_i64 = i64::try_from(last_seq_no).unwrap_or(i64::MAX);
        client
            .execute(
                "UPDATE edge_sync_cursors
                 SET last_ledger_seq_no = GREATEST(last_ledger_seq_no, $2),
                     updated_at = $3
                 WHERE edge_node_id = $1",
                &[&edge_node_id, &seq_i64, &now],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    pub(crate) async fn record_edge_heartbeat(
        &self,
        edge_node_id: &str,
        hb: &HeartbeatMsg,
    ) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let now = now_rfc3339();
        let raft_role = if hb.raft_role.trim().is_empty() {
            "STANDALONE"
        } else {
            hb.raft_role.trim()
        };
        let raft_term_i64 = i64::try_from(hb.raft_term).unwrap_or(i64::MAX);
        let raft_leader_id_i64: Option<i64> = if hb.raft_leader_id == 0 {
            None
        } else {
            Some(i64::try_from(hb.raft_leader_id).unwrap_or(i64::MAX))
        };
        let raft_voter_count_i32 = i32::try_from(hb.raft_voter_count).unwrap_or(i32::MAX);
        let queued_jobs_i32 = i32::try_from(hb.queued_jobs).unwrap_or(i32::MAX);
        let active_lease_count_i32 = i32::try_from(hb.active_lease_count).unwrap_or(i32::MAX);

        client
            .execute(
                "UPDATE edge_sync_cursors
                 SET last_heartbeat_at = $2,
                     updated_at = $2,
                     raft_role = $3,
                     raft_term = $4,
                     raft_leader_id = $5,
                     raft_voter_count = $6,
                     queued_jobs = $7,
                     active_lease_count = $8
                 WHERE edge_node_id = $1",
                &[
                    &edge_node_id,
                    &now,
                    &raft_role,
                    &raft_term_i64,
                    &raft_leader_id_i64,
                    &raft_voter_count_i32,
                    &queued_jobs_i32,
                    &active_lease_count_i32,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        client
            .execute(
                "UPDATE edge_nodes SET last_seen_at = $2, updated_at = $2 WHERE id = $1",
                &[&edge_node_id, &now],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    pub(crate) async fn fetch_pending_template_bundles(
        &self,
        tenant_id: &str,
        site_id: &str,
        line_id: Option<&str>,
        after_sync_seq: u64,
    ) -> Result<Vec<PushTemplateBundleMsg>, HubError> {
        let client = self.get_client().await?;
        let after_i64 = i64::try_from(after_sync_seq).unwrap_or(i64::MAX);
        let rows = client
            .query(
                "SELECT l.sync_seq,
                        t.id, t.tenant_id, t.slug, t.name, t.description,
                        c.id, c.parent_commit_id, c.content_hash, c.ir_payload,
                        c.lifecycle_state, c.author_id, c.commit_message,
                        a.suite_id, a.manifest_signature, a.verifying_key, a.manifest_bytes
                 FROM template_sync_log l
                 JOIN templates t ON t.id = l.template_id
                 JOIN template_commits c ON c.id = l.template_commit_id
                 LEFT JOIN LATERAL (
                     SELECT k.suite_id, ca.manifest_signature, k.verifying_key, ca.manifest_bytes
                     FROM compliance_approvals ca
                     JOIN hub_compliance_keys k ON k.key_id = ca.key_id
                     WHERE ca.template_commit_id = c.id
                       AND ca.decision = 'APPROVED'
                       AND ca.manifest_bytes IS NOT NULL
                     ORDER BY ca.signed_at DESC, ca.id DESC
                     LIMIT 1
                 ) a ON TRUE
                 WHERE l.tenant_id = $1
                   AND l.sync_seq > $2
                   AND (l.site_id IS NULL OR l.site_id = $3)
                   AND (l.line_id IS NULL OR l.line_id = $4)
                   AND c.lifecycle_state = 'APPROVED_PROD'
                 ORDER BY l.sync_seq ASC",
                &[&tenant_id, &after_i64, &site_id, &line_id],
            )
            .await
            .map_err(map_pg_err)?;

        let mut bundles = Vec::with_capacity(rows.len());
        for row in rows {
            let sync_seq = u64::try_from(row.get::<_, i64>(0)).unwrap_or(0);
            let commit_id: String = row.get(6);
            let fragments = self.resolve_transitive_fragments(&commit_id).await?;
            let approval = SignedApprovalColumns::from_row(&row, 13);

            bundles.push(PushTemplateBundleMsg {
                sync_seq,
                template_id: row.get(1),
                tenant_id: row.get(2),
                slug: row.get(3),
                name: row.get(4),
                description: row.get(5),
                lifecycle_state: row.get(10),
                commit_id,
                parent_commit_id: row.get::<_, Option<String>>(7).unwrap_or_default(),
                content_hash: row.get(8),
                ir_payload: row.get(9),
                author_id: row.get(11),
                commit_message: row.get(12),
                fragments,
                approval_suite_id: approval.suite_id,
                approval_signature: approval.signature,
                approval_verifying_key: approval.verifying_key,
                approval_manifest: approval.manifest,
            });
        }
        Ok(bundles)
    }

    async fn resolve_transitive_fragments(
        &self,
        template_commit_id: &str,
    ) -> Result<Vec<FragmentBundleMsg>, HubError> {
        let client = self.get_client().await?;
        let direct_rows = client
            .query(
                "SELECT fragment_commit_id
                 FROM fragment_dependencies
                 WHERE template_commit_id = $1
                 ORDER BY alias ASC, fragment_commit_id ASC",
                &[&template_commit_id],
            )
            .await
            .map_err(map_pg_err)?;

        if direct_rows.is_empty() {
            return Ok(Vec::new());
        }

        // BFS to collect all reachable fragment_commit_ids and their dependency edges,
        // then emit in bottom-up topological order (children before parents).
        let mut queue: VecDeque<String> = direct_rows.into_iter().map(|r| r.get(0)).collect();
        let mut discovered: BTreeSet<String> = BTreeSet::new();
        let mut discovery_order: Vec<String> = Vec::new();

        while let Some(fcm_id) = queue.pop_front() {
            if !discovered.insert(fcm_id.clone()) {
                continue;
            }
            discovery_order.push(fcm_id.clone());

            let child_rows = client
                .query(
                    "SELECT child_fragment_commit_id
                     FROM fragment_fragment_dependencies
                     WHERE parent_fragment_commit_id = $1
                     ORDER BY alias ASC, child_fragment_commit_id ASC",
                    &[&fcm_id],
                )
                .await
                .map_err(map_pg_err)?;
            for row in child_rows {
                let child_id: String = row.get(0);
                if !discovered.contains(&child_id) {
                    queue.push_back(child_id);
                }
            }
        }

        // Reverse BFS discovery order puts deeper transitive children first.
        discovery_order.reverse();

        let mut out = Vec::with_capacity(discovery_order.len());
        for fcm_id in discovery_order {
            let row = client
                .query_one(
                    "SELECT f.id, f.tenant_id, f.slug, f.name, c.lifecycle_state,
                            c.id, c.parent_commit_id, c.content_hash, c.ir_payload,
                            c.author_id, c.commit_message,
                            a.suite_id, a.manifest_signature, a.verifying_key, a.manifest_bytes
                     FROM fragment_commits c
                     JOIN fragments f ON f.id = c.fragment_id
                     LEFT JOIN LATERAL (
                         SELECT k.suite_id, ca.manifest_signature, k.verifying_key,
                                ca.manifest_bytes
                         FROM compliance_approvals ca
                         JOIN hub_compliance_keys k ON k.key_id = ca.key_id
                         WHERE ca.fragment_commit_id = c.id
                           AND ca.decision = 'APPROVED'
                           AND ca.manifest_bytes IS NOT NULL
                         ORDER BY ca.signed_at DESC, ca.id DESC
                         LIMIT 1
                     ) a ON TRUE
                     WHERE c.id = $1",
                    &[&fcm_id],
                )
                .await
                .map_err(map_pg_err)?;
            let approval = SignedApprovalColumns::from_row(&row, 11);

            out.push(FragmentBundleMsg {
                fragment_id: row.get(0),
                tenant_id: row.get(1),
                slug: row.get(2),
                name: row.get(3),
                lifecycle_state: row.get(4),
                commit_id: row.get(5),
                parent_commit_id: row.get::<_, Option<String>>(6).unwrap_or_default(),
                content_hash: row.get(7),
                ir_payload: row.get(8),
                author_id: row.get(9),
                commit_message: row.get(10),
                approval_manifest: approval.manifest,
                approval_suite_id: approval.suite_id,
                approval_signature: approval.signature,
                approval_verifying_key: approval.verifying_key,
            });
        }
        Ok(out)
    }

    pub(crate) async fn fetch_pending_lease_pushes(
        &self,
        edge_node_id: &str,
        after_sync_seq: u64,
    ) -> Result<Vec<PushRangeLeaseMsg>, HubError> {
        let client = self.get_client().await?;
        let after_i64 = i64::try_from(after_sync_seq).unwrap_or(i64::MAX);
        let rows = client
            .query(
                "SELECT g.sync_seq,
                        l.id, l.pool_id, p.tenant_id, p.name, p.scheme, p.prefix,
                        p.max_value, l.edge_node_id, l.range_start, l.range_end,
                        l.expires_at, p.watermark_pct, p.default_slice_size
                 FROM lease_sync_log g
                 JOIN serial_leases l ON l.id = g.lease_id
                 JOIN serial_pools p ON p.id = l.pool_id
                 WHERE g.edge_node_id = $1
                   AND g.sync_seq > $2
                   AND l.status = 'ACTIVE'
                 ORDER BY g.sync_seq ASC",
                &[&edge_node_id, &after_i64],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(PushRangeLeaseMsg {
                sync_seq: u64::try_from(r.get::<_, i64>(0)).unwrap_or(0),
                lease_id: r.get(1),
                pool_id: r.get(2),
                tenant_id: r.get(3),
                pool_name: r.get(4),
                scheme: r.get(5),
                prefix: r.get(6),
                max_value: r.get(7),
                edge_node_id: r.get(8),
                range_start: r.get(9),
                range_end: r.get(10),
                expires_at: r.get(11),
                watermark_pct: u32::try_from(r.get::<_, i16>(12)).unwrap_or(70),
                default_slice_size: r.get(13),
            });
        }
        Ok(out)
    }

    pub(crate) async fn build_push_range_lease_msg(
        &self,
        lease_id: &str,
    ) -> Result<PushRangeLeaseMsg, HubError> {
        let client = self.get_client().await?;
        let r = client
            .query_one(
                "SELECT COALESCE((SELECT MAX(sync_seq) FROM lease_sync_log WHERE lease_id = l.id), 0),
                        l.id, l.pool_id, p.tenant_id, p.name, p.scheme, p.prefix,
                        p.max_value, l.edge_node_id, l.range_start, l.range_end,
                        l.expires_at, p.watermark_pct, p.default_slice_size
                 FROM serial_leases l
                 JOIN serial_pools p ON p.id = l.pool_id
                 WHERE l.id = $1",
                &[&lease_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(PushRangeLeaseMsg {
            sync_seq: u64::try_from(r.get::<_, i64>(0)).unwrap_or(0),
            lease_id: r.get(1),
            pool_id: r.get(2),
            tenant_id: r.get(3),
            pool_name: r.get(4),
            scheme: r.get(5),
            prefix: r.get(6),
            max_value: r.get(7),
            edge_node_id: r.get(8),
            range_start: r.get(9),
            range_end: r.get(10),
            expires_at: r.get(11),
            watermark_pct: u32::try_from(r.get::<_, i16>(12)).unwrap_or(70),
            default_slice_size: r.get(13),
        })
    }
}

fn row_to_edge_sync_cursor(r: &tokio_postgres::Row) -> EdgeSyncCursorRecord {
    EdgeSyncCursorRecord {
        edge_node_id: r.get(0),
        last_template_cursor: u64::try_from(r.get::<_, i64>(1)).unwrap_or(0),
        last_lease_cursor: u64::try_from(r.get::<_, i64>(2)).unwrap_or(0),
        last_ledger_seq_no: u64::try_from(r.get::<_, i64>(3)).unwrap_or(0),
        cnsa_mode: r.get(4),
        last_heartbeat_at: r.get(5),
        updated_at: r.get(6),
        raft_role: r.get(7),
        raft_term: u64::try_from(r.get::<_, i64>(8)).unwrap_or(0),
        raft_leader_id: r
            .get::<_, Option<i64>>(9)
            .and_then(|v| u64::try_from(v).ok()),
        raft_voter_count: u32::try_from(r.get::<_, i32>(10)).unwrap_or(0),
        queued_jobs: u32::try_from(r.get::<_, i32>(11)).unwrap_or(0),
        active_lease_count: u32::try_from(r.get::<_, i32>(12)).unwrap_or(0),
    }
}
