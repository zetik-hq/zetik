//! `.zdiag` Air-Gap Diagnostic Bundle wire format, sealing, and opening (issue #145).

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;

use zetik_assist::{
    FlightRecorderFrame, MAX_ZDIAG_BUNDLE_BYTES, MAX_ZDIAG_FRAMES, PrinterProfile,
    PrinterStatusSnapshot, ZDIAG_MAGIC, ZDIAG_SCHEMA_VERSION, ZETIK_SUPPORT_ZDIAG_KEY_ID,
    ZdiagContents, ZdiagError, ZdiagHeader, ZdiagRecipient, open_zdiag, read_zdiag_header,
    seal_zdiag,
};
use zetik_crypto::{HybridDecapsulationKey, SuiteId, compute_content_hash};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn zdiag_types_are_send_and_sync() {
    assert_send_sync::<FlightRecorderFrame>();
    assert_send_sync::<PrinterProfile>();
    assert_send_sync::<PrinterStatusSnapshot>();
    assert_send_sync::<ZdiagRecipient>();
    assert_send_sync::<ZdiagHeader>();
    assert_send_sync::<ZdiagContents>();
    assert_send_sync::<ZdiagError>();
}

const CREATED_AT: &str = "2026-12-11T10:00:00.000Z";

/// Offset of the CBOR header: magic (8 bytes), suite (1 byte), header length (4 bytes).
const HEADER_OFFSET: usize = 8 + 1 + 4;

fn decapsulation_key(seed: u8) -> HybridDecapsulationKey {
    HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem1024Aes256Gcm, &[seed; 64])
        .expect("decapsulation key")
}

fn recipient(key_id: &str, key: &HybridDecapsulationKey) -> ZdiagRecipient {
    ZdiagRecipient::new(key_id, key.encapsulation_key()).expect("recipient")
}

fn sample_frame() -> FlightRecorderFrame {
    let mut fault_metadata = BTreeMap::new();
    fault_metadata.insert("operator".to_owned(), "Jean Dupont".to_owned());
    fault_metadata.insert("printer_ip".to_owned(), "10.42.7.19".to_owned());
    FlightRecorderFrame {
        recorded_at_utc: "2026-12-11T09:59:58.120Z".to_owned(),
        job_id: Some("job_0001".to_owned()),
        template_commit_id: Some("c0ffee".to_owned()),
        template_ir_json: Some(r#"{"schema":"label"}"#.to_owned()),
        variables_json: Some(r#"{"customer":"ACME Pharma","lot":"LOT42"}"#.to_owned()),
        printer: PrinterProfile {
            printer_id: "Line4Lyon".to_owned(),
            host: Some("prn-lyon.acme.local".to_owned()),
            protocol: "ZPL2".to_owned(),
            dpi: 300,
        },
        payload: b"^XA^FO20,20^FDACME Pharma^FS^XZ".to_vec(),
        status: Some(PrinterStatusSnapshot {
            paper_out: false,
            paused: true,
            head_open: false,
            ribbon_out: true,
            buffer_full: false,
            labels_remaining_in_batch: 12,
            formats_in_receive_buffer: 1,
        }),
        fault_kind: Some("ribbon_out".to_owned()),
        fault_metadata,
    }
}

fn seal_sample(key: &HybridDecapsulationKey) -> Vec<u8> {
    seal_zdiag(
        &[sample_frame()],
        &recipient("customer-ciso-1", key),
        CREATED_AT,
    )
    .expect("seal")
}

#[test]
fn bundle_starts_with_magic_then_suite_then_cleartext_header() {
    let key = decapsulation_key(7);
    let bundle = seal_sample(&key);

    assert_eq!(&bundle[..8], b"ZTK\x01DIAG");
    assert_eq!(ZDIAG_MAGIC, *b"ZTK\x01DIAG");
    assert_eq!(bundle[8], 0x12);

    let header = read_zdiag_header(&bundle).expect("header");
    assert_eq!(header.schema_version, ZDIAG_SCHEMA_VERSION);
    assert_eq!(header.recipient_key_id, "customer-ciso-1");
    assert_eq!(header.created_at_utc, CREATED_AT);
    assert_eq!(header.frame_count, 1);
    assert!(header.scrubbed);
}

#[test]
fn opened_bundle_returns_scrubbed_frames_and_a_matching_payload_hash() {
    let key = decapsulation_key(7);
    let bundle = seal_sample(&key);

    let contents = open_zdiag(&bundle, &key).expect("open");
    assert_eq!(contents.header.frame_count, 1);
    assert_eq!(
        contents.header.payload_sha512,
        *compute_content_hash(&contents.payload).as_bytes()
    );

    let frame = contents.frames.first().expect("one frame");
    assert_eq!(
        frame.variables_json.as_deref(),
        Some(r#"{"customer":"XXXX Xxxxxx","lot":"XXX99"}"#)
    );
    assert_eq!(frame.payload, b"^XA^FO20,20^FDXXXX Xxxxxx^FS^XZ".to_vec());
    assert_eq!(frame.printer.printer_id, "Xxxx9Xxxx");
    assert_eq!(frame.printer.host.as_deref(), Some("xxx-xxxx.xxxx.xxxxx"));
    assert_eq!(frame.fault_metadata["operator"], "Xxxx Xxxxxx");
    assert_eq!(frame.fault_metadata["printer_ip"], "99.99.9.99");
}

#[test]
fn diagnostic_structure_survives_scrubbing() {
    let key = decapsulation_key(7);
    let contents = open_zdiag(&seal_sample(&key), &key).expect("open");
    let frame = contents.frames.first().expect("one frame");
    let original = sample_frame();

    assert_eq!(frame.recorded_at_utc, original.recorded_at_utc);
    assert_eq!(frame.job_id, original.job_id);
    assert_eq!(frame.template_commit_id, original.template_commit_id);
    assert_eq!(frame.template_ir_json, original.template_ir_json);
    assert_eq!(frame.printer.protocol, "ZPL2");
    assert_eq!(frame.printer.dpi, 300);
    assert_eq!(frame.status, original.status);
    assert_eq!(frame.fault_kind.as_deref(), Some("ribbon_out"));
}

#[test]
fn free_text_in_vocabulary_fields_is_scrubbed() {
    let key = decapsulation_key(7);
    let mut frame = sample_frame();
    frame.printer.protocol = "Jean".to_owned();
    frame.fault_kind = Some("Call Marie".to_owned());
    let bundle = seal_zdiag(&[frame], &recipient("k", &key), CREATED_AT).expect("seal");

    let contents = open_zdiag(&bundle, &key).expect("open");
    let frame = contents.frames.first().expect("one frame");
    assert_eq!(frame.printer.protocol, "Xxxx");
    assert_eq!(frame.fault_kind.as_deref(), Some("Xxxx Xxxxx"));
}

#[test]
fn a_different_key_cannot_open_the_bundle() {
    let bundle = seal_sample(&decapsulation_key(7));
    assert!(open_zdiag(&bundle, &decapsulation_key(8)).is_err());
}

fn assert_every_bit_flip_in_range_fails(range: std::ops::Range<usize>, what: &str) {
    let key = decapsulation_key(7);
    let bundle = seal_sample(&key);
    for index in range.clone().step_by(range.len().div_ceil(48).max(1)) {
        let mut tampered = bundle.clone();
        tampered[index] ^= 0x01;
        assert!(
            open_zdiag(&tampered, &key).is_err(),
            "1-bit tamper at byte {index} of the {what} was accepted"
        );
    }
}

fn layout(bundle: &[u8]) -> (usize, usize) {
    let header_len = usize::try_from(u32::from_be_bytes(
        bundle[9..HEADER_OFFSET].try_into().expect("length"),
    ))
    .expect("usize");
    let envelope_start = HEADER_OFFSET + header_len;
    (header_len, envelope_start)
}

#[test]
fn one_bit_tamper_on_the_cleartext_header_fails() {
    let bundle = seal_sample(&decapsulation_key(7));
    let (header_len, _) = layout(&bundle);
    assert_every_bit_flip_in_range_fails(0..HEADER_OFFSET + header_len, "framing and header");
}

#[test]
fn one_bit_tamper_on_the_kem_fields_fails() {
    let bundle = seal_sample(&decapsulation_key(7));
    let (_, envelope_start) = layout(&bundle);
    // Envelope: suite (1), X25519 ephemeral key (32), ML-KEM-1024 ciphertext (1568).
    assert_every_bit_flip_in_range_fails(envelope_start..envelope_start + 1 + 32 + 1568, "KEM");
}

#[test]
fn one_bit_tamper_on_the_ciphertext_fails() {
    let bundle = seal_sample(&decapsulation_key(7));
    let (_, envelope_start) = layout(&bundle);
    let aead_start = envelope_start + 1 + 32 + 1568;
    assert_every_bit_flip_in_range_fails(aead_start..bundle.len(), "nonce and AEAD ciphertext");
}

#[test]
fn bundle_above_the_cap_is_rejected_before_parsing() {
    let key = decapsulation_key(7);
    let oversized = vec![0_u8; MAX_ZDIAG_BUNDLE_BYTES + 1];
    let err = open_zdiag(&oversized, &key).expect_err("oversized bundle");
    assert!(
        matches!(err, ZdiagError::BundleTooLarge { actual, max }
            if actual == MAX_ZDIAG_BUNDLE_BYTES + 1 && max == MAX_ZDIAG_BUNDLE_BYTES),
        "unexpected error: {err:?}"
    );
    assert!(matches!(
        read_zdiag_header(&oversized),
        Err(ZdiagError::BundleTooLarge { .. })
    ));
}

#[test]
fn header_length_above_its_cap_is_rejected_before_decoding() {
    let key = decapsulation_key(7);
    let mut bundle = seal_sample(&key);
    bundle[9..HEADER_OFFSET].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        open_zdiag(&bundle, &key),
        Err(ZdiagError::HeaderTooLarge { .. })
    ));
}

#[test]
fn more_frames_than_the_flight_recorder_holds_are_refused() {
    let key = decapsulation_key(7);
    let frames = vec![sample_frame(); MAX_ZDIAG_FRAMES + 1];
    assert!(matches!(
        seal_zdiag(&frames, &recipient("k", &key), CREATED_AT),
        Err(ZdiagError::TooManyFrames { .. })
    ));
}

#[test]
fn recipient_requires_the_ml_kem_1024_suite_and_a_key_id() {
    let kem768 =
        HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem768Aes256Gcm, &[1; 64]).expect("key");
    assert!(ZdiagRecipient::new("k", kem768.encapsulation_key()).is_err());
    assert!(ZdiagRecipient::new("", decapsulation_key(1).encapsulation_key()).is_err());
}

#[test]
fn pinned_support_recipient_is_versioned_and_uses_suite_0x12() {
    let support = ZdiagRecipient::zetik_support();
    assert_eq!(support.key_id(), ZETIK_SUPPORT_ZDIAG_KEY_ID);
    assert_eq!(
        support.encapsulation_key().suite(),
        SuiteId::X25519MlKem1024Aes256Gcm
    );

    let bundle = seal_zdiag(&[sample_frame()], &support, CREATED_AT).expect("seal");
    let header = read_zdiag_header(&bundle).expect("header");
    assert_eq!(header.recipient_key_id, ZETIK_SUPPORT_ZDIAG_KEY_ID);
}

#[test]
fn frame_round_trips_through_its_canonical_cbor_form() {
    let frame = sample_frame();
    let bytes = frame.to_cbor_bytes();
    assert_eq!(
        FlightRecorderFrame::from_cbor_bytes(&bytes).expect("decode"),
        frame
    );
    assert!(FlightRecorderFrame::from_cbor_bytes(&bytes[..bytes.len() - 1]).is_err());
}
