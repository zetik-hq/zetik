//! Opt-in CNSA 2.0 `ML-KEM-1024 + AES-256-GCM` gRPC payload envelope codec.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::sync::Arc;

use zetik_crypto::{HybridDecapsulationKey, HybridEncapsulationKey, SuiteId};
use zetik_hub::{WireFrame, unwrap_cnsa_wire_frame, wrap_cnsa_wire_frame};

use crate::error::EdgeEnterpriseError;

/// Edge-side CNSA 2.0 (`X25519 + ML-KEM-1024 + AES-256-GCM`) payload envelope codec.
#[derive(Clone)]
pub struct CnsaEnvelopeCodec {
    edge_node_id: String,
    edge_dk: Arc<HybridDecapsulationKey>,
    hub_ek: HybridEncapsulationKey,
}

impl Debug for CnsaEnvelopeCodec {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CnsaEnvelopeCodec")
            .field("edge_node_id", &self.edge_node_id)
            .field("suite", &SuiteId::X25519MlKem1024Aes256Gcm)
            .field("edge_dk", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl CnsaEnvelopeCodec {
    /// Generates an ephemeral Edge `ML-KEM-1024` keypair bound to `hub_kem_ek_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::Crypto`] if `hub_kem_ek_bytes` is malformed or not
    /// `X25519MlKem1024Aes256Gcm`, or if key generation fails.
    pub fn generate(
        edge_node_id: impl Into<String>,
        hub_kem_ek_bytes: &[u8],
    ) -> Result<Self, EdgeEnterpriseError> {
        let edge_dk = HybridDecapsulationKey::generate(SuiteId::X25519MlKem1024Aes256Gcm)
            .map_err(|err| EdgeEnterpriseError::Crypto(format!("generate Edge CNSA key: {err}")))?;
        Self::from_key(edge_node_id, Arc::new(edge_dk), hub_kem_ek_bytes)
    }

    /// Creates a codec from a caller-provided [`HybridDecapsulationKey`] and Hub public key bytes.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::Crypto`] if either key is not `X25519MlKem1024Aes256Gcm`.
    pub fn from_key(
        edge_node_id: impl Into<String>,
        edge_dk: Arc<HybridDecapsulationKey>,
        hub_kem_ek_bytes: &[u8],
    ) -> Result<Self, EdgeEnterpriseError> {
        if edge_dk.suite() != SuiteId::X25519MlKem1024Aes256Gcm {
            return Err(EdgeEnterpriseError::Crypto(format!(
                "Edge CNSA key must use X25519+ML-KEM-1024, got {}",
                edge_dk.suite()
            )));
        }
        let hub_ek = HybridEncapsulationKey::from_bytes(hub_kem_ek_bytes)
            .map_err(|err| EdgeEnterpriseError::Crypto(format!("parse Hub CNSA key: {err}")))?;
        if hub_ek.suite() != SuiteId::X25519MlKem1024Aes256Gcm {
            return Err(EdgeEnterpriseError::Crypto(format!(
                "Hub CNSA key must use X25519+ML-KEM-1024, got {}",
                hub_ek.suite()
            )));
        }
        Ok(Self {
            edge_node_id: edge_node_id.into(),
            edge_dk,
            hub_ek,
        })
    }

    /// Returns the Edge's public `X25519 + ML-KEM-1024` encapsulation key bytes for `ClientHello`.
    #[must_use]
    pub fn edge_kem_ek_bytes(&self) -> Vec<u8> {
        self.edge_dk.encapsulation_key().to_bytes()
    }

    /// Seals an outgoing Edge-to-Hub protobuf payload in a CNSA 2.0 [`WireFrame`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::Crypto`] if hybrid encapsulation fails.
    pub fn seal_outbound(
        &self,
        seq_no: u64,
        plaintext: &[u8],
    ) -> Result<WireFrame, EdgeEnterpriseError> {
        wrap_cnsa_wire_frame(
            &self.hub_ek,
            &self.edge_node_id,
            "edge->hub",
            seq_no,
            plaintext,
        )
        .map_err(|err| EdgeEnterpriseError::Crypto(err.to_string()))
    }

    /// Opens an incoming Hub-to-Edge CNSA 2.0 [`WireFrame`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::Crypto`] if the frame is unencrypted, tampered, or
    /// fails `ML-KEM-1024` + `AES-256-GCM` authentication.
    pub fn open_inbound(&self, frame: &WireFrame) -> Result<Vec<u8>, EdgeEnterpriseError> {
        unwrap_cnsa_wire_frame(&self.edge_dk, &self.edge_node_id, "hub->edge", frame)
            .map_err(|err| EdgeEnterpriseError::Crypto(err.to_string()))
    }
}
