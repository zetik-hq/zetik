//! Compile-time `Send + Sync`, redacted `Debug`, and CNSA 2.0 negative security tests.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use zetik_crypto::{HybridDecapsulationKey, SuiteId};
use zetik_edge::{EdgeCapability, EntitlementProvider};
use zetik_edge_enterprise::{
    CnsaEnvelopeCodec, CursorStore, EdgeCredentials, EdgeEnterpriseError,
    EdgeStoreSyncInstallAdapter, EnrollOptions, EnterpriseEntitlementProvider,
    EnterpriseMutationHook, EnterpriseSerialPoolPolicy, HaEnterpriseConfig, HaEnterpriseHandle,
    HaEnterpriseMutationHook, HaEnterpriseNode, HubSyncConfig, HubSyncHandle, HubSyncSession,
    OperatorAlert, SyncCursorState, SyncSessionState, SyncStatusSnapshot,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<CnsaEnvelopeCodec>();
    assert_send_sync::<CursorStore>();
    assert_send_sync::<EdgeCredentials>();
    assert_send_sync::<EdgeEnterpriseError>();
    assert_send_sync::<EdgeStoreSyncInstallAdapter>();
    assert_send_sync::<EnrollOptions>();
    assert_send_sync::<EnterpriseEntitlementProvider>();
    assert_send_sync::<EnterpriseMutationHook>();
    assert_send_sync::<EnterpriseSerialPoolPolicy>();
    assert_send_sync::<HaEnterpriseConfig>();
    assert_send_sync::<HaEnterpriseHandle>();
    assert_send_sync::<HaEnterpriseMutationHook>();
    assert_send_sync::<HaEnterpriseNode>();
    assert_send_sync::<HubSyncConfig>();
    assert_send_sync::<HubSyncHandle>();
    assert_send_sync::<HubSyncSession>();
    assert_send_sync::<OperatorAlert>();
    assert_send_sync::<SyncCursorState>();
    assert_send_sync::<SyncSessionState>();
    assert_send_sync::<SyncStatusSnapshot>();
}

#[test]
fn secret_types_redact_debug_output() {
    let creds = EdgeCredentials {
        edge_node_id: "edg_1".to_owned(),
        tenant_id: "ten_1".to_owned(),
        site_id: "sit_1".to_owned(),
        line_id: None,
        ca_cert_pem: "ca-pem".to_owned(),
        client_cert_pem: "cert-pem".to_owned(),
        client_key_pem: "super-secret-edge-private-key-material".to_owned(),
        not_after: "2027-03-10T00:00:00Z".to_owned(),
        not_after_unix: 1_804_636_800,
    };
    let creds_dbg = format!("{creds:?}");
    assert!(!creds_dbg.contains("super-secret-edge-private-key-material"));
    assert!(creds_dbg.contains("[REDACTED]"));

    let opts = EnrollOptions {
        hub_http_url: "http://127.0.0.1:4180".to_owned(),
        enrollment_token: "zenr_super_secret_one_time_token".to_owned(),
        hostname: "edge-01".to_owned(),
        display_name: "Edge 01".to_owned(),
    };
    let opts_dbg = format!("{opts:?}");
    assert!(!opts_dbg.contains("zenr_super_secret_one_time_token"));
    assert!(opts_dbg.contains("[REDACTED]"));

    let Ok(hub_dk) = HybridDecapsulationKey::generate(SuiteId::X25519MlKem1024Aes256Gcm) else {
        panic!("generate Hub ML-KEM-1024 key");
    };
    let Ok(codec) = CnsaEnvelopeCodec::generate("edg_1", &hub_dk.encapsulation_key().to_bytes())
    else {
        panic!("generate Edge CNSA codec");
    };
    let codec_dbg = format!("{codec:?}");
    assert!(codec_dbg.contains("[REDACTED]"));

    let cfg = HubSyncConfig::new(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4181),
        PathBuf::from("/tmp/root"),
        PathBuf::from("creds.json"),
        PathBuf::from("cursors.json"),
    );
    let cfg_dbg = format!("{cfg:?}");
    assert!(cfg_dbg.contains("HubSyncConfig"));
}

#[test]
fn enterprise_entitlement_enables_hub_sync() {
    let provider = EnterpriseEntitlementProvider;
    assert_eq!(provider.edition_label(), "enterprise");
    assert!(provider.is_enabled(EdgeCapability::HubSync));
    assert!(provider.is_enabled(EdgeCapability::EdgePrint));
    assert!(provider.is_enabled(EdgeCapability::ShadowCampaigns));
}

#[test]
fn cnsa_envelope_rejects_tamper_wrong_node_and_wrong_direction() {
    let Ok(hub_dk) = HybridDecapsulationKey::generate(SuiteId::X25519MlKem1024Aes256Gcm) else {
        panic!("generate Hub ML-KEM-1024 key");
    };
    let hub_public_bytes = hub_dk.encapsulation_key().to_bytes();
    let Ok(codec) = CnsaEnvelopeCodec::generate("edg_42", &hub_public_bytes) else {
        panic!("generate Edge CNSA codec");
    };

    let Ok(mut frame) = codec.seal_outbound(7, b"top-secret-sync-payload") else {
        panic!("seal CNSA outbound frame");
    };
    assert!(frame.encrypted);

    // Valid open on Hub side succeeds.
    let Ok(plain) = zetik_hub::unwrap_cnsa_wire_frame(&hub_dk, "edg_42", "edge->hub", &frame)
    else {
        panic!("Hub should open valid CNSA frame");
    };
    assert_eq!(plain, b"top-secret-sync-payload");

    // Wrong node ID fails AAD authentication.
    assert!(zetik_hub::unwrap_cnsa_wire_frame(&hub_dk, "edg_99", "edge->hub", &frame).is_err());

    // Wrong direction fails AAD authentication.
    assert!(zetik_hub::unwrap_cnsa_wire_frame(&hub_dk, "edg_42", "hub->edge", &frame).is_err());

    // 1-bit tamper on ciphertext fails AEAD authentication.
    if let Some(last) = frame.payload.last_mut() {
        *last ^= 0x01;
    }
    assert!(zetik_hub::unwrap_cnsa_wire_frame(&hub_dk, "edg_42", "edge->hub", &frame).is_err());

    // Unencrypted frame is rejected when opening via CNSA codec.
    let unencrypted = zetik_hub::WireFrame {
        version: 1,
        encrypted: false,
        seq_no: 1,
        payload: b"plaintext".to_vec(),
    };
    assert!(codec.open_inbound(&unencrypted).is_err());
}
