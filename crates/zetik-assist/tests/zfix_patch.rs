//! Integration tests for `.zfix` configuration patch parsing and Cold Root verification.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "tests fail loudly on fixture setup errors"
)]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use zetik_assist::zfix::{
    DraftImport, MAX_ZFIX_BYTES, PoolFailoverTuning, PrinterEndpointTuning, VerifiedZfix,
    ZFIX_MAGIC, ZfixError, ZfixOperation, ZfixPatch, ZfixTarget, seal_zfix, seal_zfix_payload,
    verify_zfix,
};
use zetik_crypto::cbor::{CborValue, encode_canonical};
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId};

const NOW_MS: i64 = 1_800_000_000_000;
const NODE: &str = "edge-node-01";

fn assert_send_sync<T: Send + Sync>() {}

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root keygen")
    })
}

fn root_vk() -> CompositeVerifyingKey {
    cold_root().verifying_key()
}

fn sample_patch() -> ZfixPatch {
    ZfixPatch {
        patch_id: "zfix-0001".to_owned(),
        target: ZfixTarget::Node(NODE.to_owned()),
        issued_at_unix_ms: NOW_MS - 60_000,
        expires_at_unix_ms: NOW_MS + 3_600_000,
        summary: "Raise DPI on line 3 printer".to_owned(),
        operations: vec![
            ZfixOperation::PrinterEndpointTuning(PrinterEndpointTuning {
                printer_id: "prn-1".to_owned(),
                dpi: Some(300),
                offset_x_um: Some(-250),
                offset_y_um: Some(125),
                protocol: Some("ZPL".to_owned()),
            }),
            ZfixOperation::PoolFailoverTuning(PoolFailoverTuning {
                pool_id: "pool-1".to_owned(),
                failover_policy: Some("LOAD_BALANCED".to_owned()),
                max_in_flight: Some(4),
            }),
            ZfixOperation::TemplateImportDraft(DraftImport {
                tenant_id: "tenant-a".to_owned(),
                slug: "pallet-label".to_owned(),
                name: "Pallet label".to_owned(),
                description: Some("Imported by support".to_owned()),
                ir_payload: vec![0xA0],
            }),
        ],
    }
}

fn sealed_sample() -> &'static [u8] {
    static SEALED: OnceLock<Vec<u8>> = OnceLock::new();
    SEALED.get_or_init(|| seal_zfix(&sample_patch(), cold_root()).expect("seal sample"))
}

/// Splits a sealed file into `(payload_cbor, signature)`.
fn split(sealed: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let len_bytes: [u8; 4] = sealed[9..13].try_into().expect("length prefix");
    let len = usize::try_from(u32::from_be_bytes(len_bytes)).expect("fits usize");
    (sealed[13..13 + len].to_vec(), sealed[13 + len..].to_vec())
}

fn frame(payload: &[u8], signature: &[u8]) -> Vec<u8> {
    let mut out = ZFIX_MAGIC.to_vec();
    out.push(SuiteId::Ed25519SlhDsaSha2_256s.as_byte());
    let len = u32::try_from(payload.len()).expect("payload fits u32");
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    out.extend_from_slice(signature);
    out
}

fn signed_message(payload: &[u8]) -> Vec<u8> {
    let mut msg = ZFIX_MAGIC.to_vec();
    msg.push(SuiteId::Ed25519SlhDsaSha2_256s.as_byte());
    msg.extend_from_slice(payload);
    msg
}

fn verify(bytes: &[u8]) -> Result<VerifiedZfix, ZfixError> {
    verify_zfix(bytes, &root_vk(), NOW_MS, NODE)
}

fn payload_with_operation(op: CborValue) -> Vec<u8> {
    let (payload, _) = split(sealed_sample());
    let mut value =
        zetik_crypto::cbor::decode(&payload, &zetik_crypto::cbor::DecodeLimits::DEFAULT)
            .expect("decode sample payload");
    if let CborValue::Map(map) = &mut value {
        map.insert("operations".to_owned(), CborValue::Array(vec![op]));
    }
    encode_canonical(&value)
}

fn op_map(entries: &[(&str, CborValue)]) -> CborValue {
    CborValue::Map(
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
    )
}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<ZfixPatch>();
    assert_send_sync::<ZfixTarget>();
    assert_send_sync::<ZfixOperation>();
    assert_send_sync::<PrinterEndpointTuning>();
    assert_send_sync::<PoolFailoverTuning>();
    assert_send_sync::<zetik_assist::zfix::WatchedFolderTuning>();
    assert_send_sync::<zetik_assist::zfix::MqttTuning>();
    assert_send_sync::<DraftImport>();
    assert_send_sync::<VerifiedZfix>();
    assert_send_sync::<ZfixError>();
}

#[test]
fn sealed_patch_verifies_and_round_trips() {
    let verified = verify(sealed_sample()).expect("valid patch verifies");
    assert_eq!(verified.patch(), &sample_patch());
    assert_eq!(&sealed_sample()[..8], b"ZTK\x01FIX\x00");
    assert_eq!(sealed_sample()[8], 0x03);
    assert_eq!(verified.digest_hex().len(), 128);
    assert_eq!(
        verified.digest(),
        zetik_crypto::compute_content_hash(sealed_sample()).as_bytes()
    );
}

#[test]
fn wildcard_target_matches_any_node() {
    let mut patch = sample_patch();
    patch.target = ZfixTarget::AnyNode;
    let sealed = seal_zfix(&patch, cold_root()).expect("seal");
    let verified = verify_zfix(&sealed, &root_vk(), NOW_MS, "another-node").expect("wildcard");
    assert_eq!(verified.patch().target, ZfixTarget::AnyNode);
}

#[test]
fn rejects_patch_for_another_node() {
    let err =
        verify_zfix(sealed_sample(), &root_vk(), NOW_MS, "edge-node-02").expect_err("wrong node");
    assert!(matches!(err, ZfixError::WrongTarget { .. }), "{err:?}");
}

#[test]
fn rejects_bad_magic() {
    let mut bytes = sealed_sample().to_vec();
    bytes[3] = 0x02;
    assert_eq!(verify(&bytes).expect_err("magic"), ZfixError::BadMagic);
}

#[test]
fn rejects_non_cold_suite_byte() {
    let mut bytes = sealed_sample().to_vec();
    bytes[8] = 0x01;
    assert_eq!(
        verify(&bytes).expect_err("suite"),
        ZfixError::UnsupportedSuite(0x01)
    );
}

#[test]
fn rejects_root_key_of_another_suite() {
    let ml_dsa = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x11; 64])
        .expect("keygen")
        .verifying_key();
    let err = verify_zfix(sealed_sample(), &ml_dsa, NOW_MS, NODE).expect_err("root suite");
    assert!(matches!(err, ZfixError::RootKeySuite { .. }), "{err:?}");
}

#[test]
fn rejects_input_one_byte_over_cap_before_parsing() {
    let mut bytes = vec![0_u8; MAX_ZFIX_BYTES + 1];
    bytes[..8].copy_from_slice(&ZFIX_MAGIC);
    assert_eq!(
        verify(&bytes).expect_err("cap"),
        ZfixError::TooLarge {
            len: MAX_ZFIX_BYTES + 1,
            max: MAX_ZFIX_BYTES,
        }
    );
}

#[test]
fn rejects_truncated_file() {
    let bytes = &sealed_sample()[..20];
    assert!(matches!(
        verify(bytes).expect_err("truncated"),
        ZfixError::Truncated
    ));
}

#[test]
fn rejects_one_bit_tamper_in_ed25519_half() {
    let (payload, mut sig) = split(sealed_sample());
    sig[1] ^= 0x01;
    assert_eq!(
        verify(&frame(&payload, &sig)).expect_err("ed tamper"),
        ZfixError::SignatureInvalid
    );
}

#[test]
fn rejects_one_bit_tamper_in_slh_dsa_half() {
    let (payload, mut sig) = split(sealed_sample());
    sig[1 + 64 + 32] ^= 0x04;
    assert_eq!(
        verify(&frame(&payload, &sig)).expect_err("pq tamper"),
        ZfixError::SignatureInvalid
    );
}

#[test]
fn rejects_one_bit_tamper_in_payload() {
    let mut bytes = sealed_sample().to_vec();
    let last_payload_byte = bytes.len() - split(sealed_sample()).1.len() - 1;
    bytes[last_payload_byte] ^= 0x01;
    assert!(verify(&bytes).is_err());
}

#[test]
fn rejects_signature_under_another_domain() {
    let (payload, _) = split(sealed_sample());
    let sig = cold_root()
        .sign(Domain::License, signed_message(&payload))
        .expect("sign");
    assert_eq!(
        verify(&frame(&payload, &sig.to_bytes())).expect_err("domain"),
        ZfixError::SignatureInvalid
    );
}

#[test]
fn rejects_expired_patch() {
    let err = verify_zfix(
        sealed_sample(),
        &root_vk(),
        sample_patch().expires_at_unix_ms,
        NODE,
    )
    .expect_err("expired");
    assert!(matches!(err, ZfixError::Expired { .. }), "{err:?}");
}

#[test]
fn rejects_patch_issued_in_the_future() {
    let mut patch = sample_patch();
    patch.issued_at_unix_ms = NOW_MS + 3_600_000;
    patch.expires_at_unix_ms = NOW_MS + 7_200_000;
    let sealed = seal_zfix(&patch, cold_root()).expect("seal");
    let err = verify(&sealed).expect_err("not yet valid");
    assert!(matches!(err, ZfixError::NotYetValid { .. }), "{err:?}");
}

#[test]
fn rejects_unknown_operation_even_when_signed() {
    let payload = payload_with_operation(op_map(&[
        ("op", CborValue::Text("shell_exec".to_owned())),
        ("cmd", CborValue::Text("rm".to_owned())),
    ]));
    let sealed = seal_zfix_payload(&payload, cold_root()).expect("seal raw");
    assert_eq!(
        verify(&sealed).expect_err("unknown op"),
        ZfixError::UnknownOperation("shell_exec".to_owned())
    );
}

#[test]
fn rejects_unknown_field_on_allowlisted_operation() {
    let payload = payload_with_operation(op_map(&[
        ("op", CborValue::Text("watched_folder_tuning".to_owned())),
        ("rule_id", CborValue::Text("rule-1".to_owned())),
        ("directory_path", CborValue::Text("/etc".to_owned())),
    ]));
    let sealed = seal_zfix_payload(&payload, cold_root()).expect("seal raw");
    let err = verify(&sealed).expect_err("unknown field");
    assert!(matches!(err, ZfixError::UnknownField { .. }), "{err:?}");
}

#[test]
fn rejects_template_import_targeting_approved_prod() {
    let payload = payload_with_operation(op_map(&[
        ("op", CborValue::Text("template_import_draft".to_owned())),
        ("tenant_id", CborValue::Text("tenant-a".to_owned())),
        ("slug", CborValue::Text("pallet".to_owned())),
        ("name", CborValue::Text("Pallet".to_owned())),
        ("ir_payload", CborValue::Bytes(vec![0xA0])),
        (
            "lifecycle_state",
            CborValue::Text("APPROVED_PROD".to_owned()),
        ),
    ]));
    let sealed = seal_zfix_payload(&payload, cold_root()).expect("seal raw");
    assert_eq!(
        verify(&sealed).expect_err("approved prod"),
        ZfixError::ForbiddenTargetState("APPROVED_PROD".to_owned())
    );
}

#[test]
fn rejects_out_of_range_tuning_values() {
    let payload = payload_with_operation(op_map(&[
        ("op", CborValue::Text("mqtt_tuning".to_owned())),
        ("config_id", CborValue::Text("mqtt-1".to_owned())),
        ("qos", CborValue::Unsigned(3)),
    ]));
    let sealed = seal_zfix_payload(&payload, cold_root()).expect("seal raw");
    let err = verify(&sealed).expect_err("qos 3");
    assert!(matches!(err, ZfixError::InvalidValue { .. }), "{err:?}");
}

#[test]
fn rejects_operation_without_any_change() {
    let payload = payload_with_operation(op_map(&[
        ("op", CborValue::Text("pool_failover_tuning".to_owned())),
        ("pool_id", CborValue::Text("pool-1".to_owned())),
    ]));
    let sealed = seal_zfix_payload(&payload, cold_root()).expect("seal raw");
    let err = verify(&sealed).expect_err("empty change");
    assert!(matches!(err, ZfixError::InvalidValue { .. }), "{err:?}");
}

#[test]
fn seal_refuses_patch_that_would_not_verify() {
    let mut patch = sample_patch();
    patch.operations.clear();
    assert!(seal_zfix(&patch, cold_root()).is_err());
}

#[test]
fn untargeted_verification_accepts_node_targeted_patch_and_still_checks_expiry() {
    let verified = zetik_assist::verify_zfix_untargeted(sealed_sample(), &root_vk(), NOW_MS)
        .expect("untargeted verify");
    assert_eq!(verified.patch().target, ZfixTarget::Node(NODE.to_owned()));

    let err = zetik_assist::verify_zfix_untargeted(sealed_sample(), &root_vk(), NOW_MS + 3_600_000)
        .expect_err("expired");
    assert!(matches!(err, ZfixError::Expired { .. }), "{err:?}");
}
