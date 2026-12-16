//! Integration tests for ZPL II RFID encoding with read-after-write commands.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_backends::{
    BackendError, BackendTarget, PrintJobConfig, RfidAccessPassword, RfidEncodeJob, compile,
};
use zetik_expr::EvalContext;
use zetik_ir::{Canvas, DocumentId, IrVersion, LabelDocument, MediaType, Orientation};
use zetik_render::{EmptyAssetResolver, QuantizedLabel, ThermalHeadProfile, prepare_label};

/// Official GS1 TDS 2.3 SSCC-96 vector `urn:epc:tag:sscc-96:3.0614141.1234567890`.
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";

/// Golden ZPL II stream shared with the `zetik-spool` virtual printer tests.
const SSCC96_GOLDEN: &str = include_str!("golden/rfid/sscc96_zpl2.zpl");

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<RfidEncodeJob>();
const _: () = assert_send_sync::<RfidAccessPassword>();

fn blank_label() -> Vec<QuantizedLabel> {
    let doc = LabelDocument {
        ir_version: IrVersion::default(),
        id: DocumentId::from_bytes([7u8; 16]),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 50_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: Vec::new(),
    };
    prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare blank label")
}

fn rfid_config(job: RfidEncodeJob) -> PrintJobConfig {
    PrintJobConfig {
        rfid: Some(job),
        ..PrintJobConfig::default()
    }
}

#[test]
fn sscc96_label_matches_golden_zpl_stream() {
    let config = rfid_config(RfidEncodeJob::new(SSCC96_EPC_HEX));
    let bytes = compile(&blank_label(), BackendTarget::Zpl2, &config).expect("compile RFID ZPL");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert_eq!(zpl, SSCC96_GOLDEN);
}

/// Official GS1 TDS 2.3 SGTIN-96 vector `urn:epc:tag:sgtin-96:3.0614141.812345.6789`.
const SGTIN96_EPC_HEX: &str = "3074257BF7194E4000001A85";

/// Golden SGTIN-96 ZPL II stream shared with the `zetik-spool` defective-antenna corpus.
const SGTIN96_GOLDEN: &str = include_str!("golden/rfid/sgtin96_zpl2.zpl");

#[test]
fn sgtin96_label_matches_golden_zpl_stream() {
    let config = rfid_config(RfidEncodeJob::new(SGTIN96_EPC_HEX));
    let bytes = compile(&blank_label(), BackendTarget::Zpl2, &config).expect("compile RFID ZPL");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert_eq!(zpl, SGTIN96_GOLDEN);
}

/// Golden ZPL II stream for a printer with a calibrated RFID profile.
const SSCC96_CALIBRATED_GOLDEN: &str = include_str!("golden/rfid/sscc96_calibrated_zpl2.zpl");

#[test]
fn calibrated_rfid_job_matches_golden_zpl_stream() {
    let job = RfidEncodeJob {
        max_attempts: 5,
        void_length_dots: Some(120),
        write_power: Some(25),
        encode_position: Some("B30".to_owned()),
        ..RfidEncodeJob::new(SSCC96_EPC_HEX)
    };
    let bytes = compile(&blank_label(), BackendTarget::Zpl2, &rfid_config(job)).expect("compile");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert_eq!(zpl, SSCC96_CALIBRATED_GOLDEN);
}

#[test]
fn rfid_job_rejects_out_of_range_power_and_malformed_position() {
    for job in [
        RfidEncodeJob {
            write_power: Some(31),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            encode_position: Some("X10".to_owned()),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            encode_position: Some("F".to_owned()),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            encode_position: Some("F0^XZ".to_owned()),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            encode_position: Some("F99999".to_owned()),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
    ] {
        let err = compile(&blank_label(), BackendTarget::Zpl2, &rfid_config(job))
            .expect_err("out-of-range RFID calibration must be rejected");
        assert!(matches!(err, BackendError::InvalidJobConfig { .. }));
    }
}

#[test]
fn rfid_job_without_read_back_omits_host_verification() {
    let job = RfidEncodeJob {
        read_back: false,
        max_attempts: 5,
        void_length_dots: Some(120),
        ..RfidEncodeJob::new(SSCC96_EPC_HEX)
    };
    let bytes = compile(&blank_label(), BackendTarget::Zpl2, &rfid_config(job)).expect("compile");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert!(
        zpl.contains("^RS8,,120,5,N\n"),
        "expected ^RS with void length: {zpl}"
    );
    assert!(zpl.contains("^RFW,H,,,A^FD3174257BF4499602D2000000^FS\n"));
    assert!(!zpl.contains("^RFR"), "no read-back expected: {zpl}");
    assert!(!zpl.contains("^HV"), "no host verification expected: {zpl}");
}

#[test]
fn rfid_job_normalizes_lowercase_epc_hex() {
    let job = RfidEncodeJob::new("3174257bf4499602d2000000");
    let bytes = compile(&blank_label(), BackendTarget::Zpl2, &rfid_config(job)).expect("compile");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert_eq!(zpl, SSCC96_GOLDEN);
}

#[test]
fn rfid_job_rejects_malformed_epc_hex() {
    for bad in [
        "",
        "ABC",
        "3174257BF4499602D200000",
        "ZZ74257BF4499602D2000000",
        "^XZ^XA",
    ] {
        let err = compile(
            &blank_label(),
            BackendTarget::Zpl2,
            &rfid_config(RfidEncodeJob::new(bad)),
        )
        .expect_err("malformed EPC hex must be rejected");
        assert!(
            matches!(err, BackendError::InvalidJobConfig { .. }),
            "unexpected error for {bad:?}: {err}"
        );
    }
}

#[test]
fn rfid_job_rejects_out_of_range_attempts_and_void_length() {
    for job in [
        RfidEncodeJob {
            max_attempts: 0,
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            max_attempts: 11,
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
        RfidEncodeJob {
            void_length_dots: Some(0),
            ..RfidEncodeJob::new(SSCC96_EPC_HEX)
        },
    ] {
        let err = compile(&blank_label(), BackendTarget::Zpl2, &rfid_config(job))
            .expect_err("out-of-range RFID job must be rejected");
        assert!(matches!(err, BackendError::InvalidJobConfig { .. }));
    }
}

#[test]
fn rfid_job_rejects_multiple_copies_of_one_epc() {
    let config = PrintJobConfig {
        copies: 2,
        ..rfid_config(RfidEncodeJob::new(SSCC96_EPC_HEX))
    };
    let err = compile(&blank_label(), BackendTarget::Zpl2, &config)
        .expect_err("copies > 1 would write one serial to several tags");
    assert!(matches!(err, BackendError::InvalidJobConfig { .. }));
}

/// Fixture access password; real ones are derived per tag on the edge.
const FIXTURE_ACCESS_PASSWORD: u32 = 0x1A2B_3C4D;

fn locked_job() -> RfidEncodeJob {
    RfidEncodeJob {
        access_password: RfidAccessPassword::new(FIXTURE_ACCESS_PASSWORD),
        ..RfidEncodeJob::new(SSCC96_EPC_HEX)
    }
}

#[test]
fn locked_job_writes_access_password_then_locks_epc_bank_after_epc_write() {
    let bytes = compile(
        &blank_label(),
        BackendTarget::Zpl2,
        &rfid_config(locked_job()),
    )
    .expect("compile");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    let expected = "^RFW,H,,,A^FD3174257BF4499602D2000000^FS\n\
                    ^RFW,H,P^FD1A2B3C4D,00000000^FS\n\
                    ^RLM,L,L,L,U^FS\n";
    assert!(
        zpl.contains(expected),
        "expected EPC write, password write and lock in order: {zpl}"
    );
}

#[test]
fn unlocked_job_never_writes_passwords_or_locks() {
    let bytes = compile(
        &blank_label(),
        BackendTarget::Zpl2,
        &rfid_config(RfidEncodeJob::new(SSCC96_EPC_HEX)),
    )
    .expect("compile");
    let zpl = String::from_utf8(bytes).expect("ASCII ZPL");
    assert!(
        !zpl.contains("^RFW,H,P"),
        "no password write expected: {zpl}"
    );
    assert!(!zpl.contains("^RLM"), "no lock expected: {zpl}");
}

#[test]
fn zero_access_password_is_rejected_because_it_cannot_lock() {
    assert_eq!(RfidAccessPassword::new(0), None);
}

#[test]
fn access_password_never_appears_in_debug_or_json() {
    let job = locked_job();
    let debug = format!("{job:?}");
    let json = serde_json::to_string(&job).expect("serialize job");
    for rendered in [&debug, &json] {
        assert!(
            !rendered.to_ascii_uppercase().contains("1A2B3C4D"),
            "hex leak: {rendered}"
        );
        assert!(
            !rendered.contains(&FIXTURE_ACCESS_PASSWORD.to_string()),
            "decimal leak: {rendered}"
        );
    }
    assert!(
        debug.contains("REDACTED"),
        "debug must mark redaction: {debug}"
    );
}

#[test]
fn locked_job_is_refused_on_backends_without_an_epc_lock() {
    let config = rfid_config(locked_job());
    for target in [
        BackendTarget::Tspl2,
        BackendTarget::Sbpl,
        BackendTarget::Dpl,
    ] {
        let err = compile(&blank_label(), target, &config)
            .expect_err("an unlocked tag must not be printed silently");
        assert!(
            matches!(err, BackendError::UnsupportedFeature { .. }),
            "{target:?}: {err:?}"
        );
    }
}

#[test]
fn rfid_job_deserializes_with_defaults() {
    let job: RfidEncodeJob =
        serde_json::from_str(r#"{"epc_hex":"3174257BF4499602D2000000"}"#).expect("parse job");
    assert_eq!(job, RfidEncodeJob::new(SSCC96_EPC_HEX));
    let config: PrintJobConfig = serde_json::from_str(r#"{"copies":1}"#).expect("parse config");
    assert_eq!(config.rfid, None);
}
