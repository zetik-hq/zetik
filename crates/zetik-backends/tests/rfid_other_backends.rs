//! Integration tests for RFID write and native VOID on TSPL2, SBPL, DPL and the PDF warning.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::fmt::Write as _;

use zetik_backends::{
    BackendError, BackendTarget, BackendWarning, CompiledStream, PrintJobConfig, RfidEncodeJob,
    compile, compile_with_warnings,
};
use zetik_expr::EvalContext;
use zetik_ir::{Canvas, DocumentId, IrVersion, LabelDocument, MediaType, Orientation};
use zetik_render::{EmptyAssetResolver, QuantizedLabel, ThermalHeadProfile, prepare_label};

/// Official GS1 TDS 2.3 SSCC-96 vector `urn:epc:tag:sscc-96:3.0614141.1234567890`.
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";

/// Official GS1 TDS 2.3 SGTIN-96 vector `urn:epc:tag:sgtin-96:3.0614141.812345.6789`.
const SGTIN96_EPC_HEX: &str = "3074257BF7194E4000001A85";

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<CompiledStream>();
const _: () = assert_send_sync::<BackendWarning>();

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

/// SSCC-96 write-only job with the printer's default retries and VOID length.
fn sscc96_write_only() -> RfidEncodeJob {
    RfidEncodeJob {
        read_back: false,
        ..RfidEncodeJob::new(SSCC96_EPC_HEX)
    }
}

/// SGTIN-96 write-only job with explicit retries and VOID length.
fn sgtin96_write_only() -> RfidEncodeJob {
    RfidEncodeJob {
        read_back: false,
        max_attempts: 5,
        void_length_dots: Some(120),
        ..RfidEncodeJob::new(SGTIN96_EPC_HEX)
    }
}

/// Renders a printer stream as readable golden text.
///
/// `ESC` and `STX` become `<ESC>` and `<STX>` and start a new line, CR and LF become
/// `<CR>` and `<LF>` followed by a newline, and any other control byte becomes `<0xNN>`.
fn golden_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        match byte {
            0x1B | 0x02 => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(if byte == 0x1B { "<ESC>" } else { "<STX>" });
            }
            b'\r' => out.push_str("<CR>\n"),
            b'\n' => {
                if out.ends_with("<CR>\n") {
                    out.truncate(out.len().saturating_sub(1));
                }
                out.push_str("<LF>\n");
            }
            0x20..=0x7E => out.push(char::from(byte)),
            other => {
                let _ = write!(out, "<0x{other:02X}>");
            }
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn assert_golden(target: BackendTarget, job: RfidEncodeJob, golden: &str) {
    let bytes = compile(&blank_label(), target, &rfid_config(job)).expect("compile RFID stream");
    assert_eq!(
        golden_text(&bytes),
        golden,
        "golden mismatch for {target:?}"
    );
}

#[test]
fn tspl2_writes_sscc96_with_native_void() {
    assert_golden(
        BackendTarget::Tspl2,
        sscc96_write_only(),
        include_str!("golden/rfid/sscc96_tspl2.txt"),
    );
}

#[test]
fn tspl2_writes_sgtin96_with_native_void() {
    assert_golden(
        BackendTarget::Tspl2,
        sgtin96_write_only(),
        include_str!("golden/rfid/sgtin96_tspl2.txt"),
    );
}

#[test]
fn sbpl_writes_sscc96_with_native_void() {
    assert_golden(
        BackendTarget::Sbpl,
        sscc96_write_only(),
        include_str!("golden/rfid/sscc96_sbpl.txt"),
    );
}

#[test]
fn sbpl_writes_sgtin96_with_native_void() {
    assert_golden(
        BackendTarget::Sbpl,
        sgtin96_write_only(),
        include_str!("golden/rfid/sgtin96_sbpl.txt"),
    );
}

#[test]
fn dpl_writes_sscc96_with_native_void() {
    assert_golden(
        BackendTarget::Dpl,
        sscc96_write_only(),
        include_str!("golden/rfid/sscc96_dpl.txt"),
    );
}

#[test]
fn dpl_writes_sgtin96_with_native_void() {
    assert_golden(
        BackendTarget::Dpl,
        sgtin96_write_only(),
        include_str!("golden/rfid/sgtin96_dpl.txt"),
    );
}

#[test]
fn rfid_write_normalizes_lowercase_epc_hex_outside_zpl() {
    let job = RfidEncodeJob {
        read_back: false,
        ..RfidEncodeJob::new(SSCC96_EPC_HEX.to_ascii_lowercase())
    };
    assert_golden(
        BackendTarget::Tspl2,
        job,
        include_str!("golden/rfid/sscc96_tspl2.txt"),
    );
}

#[test]
fn verify_after_write_is_unsupported_on_tspl_sbpl_and_dpl() {
    let config = rfid_config(RfidEncodeJob::new(SSCC96_EPC_HEX));
    for target in [
        BackendTarget::Tspl2,
        BackendTarget::Sbpl,
        BackendTarget::Dpl,
    ] {
        let err = compile(&blank_label(), target, &config)
            .expect_err("read-after-write must be rejected outside ZPL");
        assert!(
            matches!(
                err,
                BackendError::UnsupportedFeature { target: t, .. } if t == target
            ),
            "unexpected error for {target:?}: {err}"
        );
    }
}

#[test]
fn pdf_ignores_rfid_and_returns_a_warning() {
    for job in [RfidEncodeJob::new(SSCC96_EPC_HEX), sgtin96_write_only()] {
        let with_rfid =
            compile_with_warnings(&blank_label(), BackendTarget::PdfA2b, &rfid_config(job))
                .expect("PDF ignores RFID");
        let plain = compile(
            &blank_label(),
            BackendTarget::PdfA2b,
            &PrintJobConfig::default(),
        )
        .expect("plain PDF");
        assert_eq!(with_rfid.bytes, plain, "RFID must not change the PDF");
        assert_eq!(
            with_rfid.warnings,
            vec![BackendWarning::RfidIgnored {
                target: BackendTarget::PdfA2b
            }]
        );
    }
}

#[test]
fn compile_without_rfid_reports_no_warning() {
    for target in [
        BackendTarget::Zpl2,
        BackendTarget::Tspl2,
        BackendTarget::Sbpl,
        BackendTarget::Dpl,
        BackendTarget::PdfA2b,
    ] {
        let stream = compile_with_warnings(&blank_label(), target, &PrintJobConfig::default())
            .expect("compile");
        assert_eq!(stream.warnings, [] as [BackendWarning; 0], "{target:?}");
    }
}

#[test]
fn rfid_on_thermal_targets_reports_no_warning() {
    let zpl = compile_with_warnings(
        &blank_label(),
        BackendTarget::Zpl2,
        &rfid_config(RfidEncodeJob::new(SSCC96_EPC_HEX)),
    )
    .expect("ZPL RFID");
    assert_eq!(zpl.warnings, [] as [BackendWarning; 0]);
    for target in [
        BackendTarget::Tspl2,
        BackendTarget::Sbpl,
        BackendTarget::Dpl,
    ] {
        let stream =
            compile_with_warnings(&blank_label(), target, &rfid_config(sscc96_write_only()))
                .expect("write-only RFID");
        assert_eq!(stream.warnings, [] as [BackendWarning; 0], "{target:?}");
    }
}

#[test]
fn only_zpl_reads_back_and_locks_and_only_pdf_skips_the_encoder() {
    let capabilities = |target: BackendTarget| {
        (
            target.encodes_rfid(),
            target.supports_rfid_read_back(),
            target.supports_rfid_lock(),
        )
    };
    assert_eq!(capabilities(BackendTarget::Zpl2), (true, true, true));
    for target in [
        BackendTarget::Tspl2,
        BackendTarget::Sbpl,
        BackendTarget::Dpl,
    ] {
        assert_eq!(capabilities(target), (true, false, false), "{target:?}");
    }
    assert_eq!(capabilities(BackendTarget::PdfA2b), (false, false, false));
}

#[test]
fn rfid_ignored_warning_names_the_target() {
    let warning = BackendWarning::RfidIgnored {
        target: BackendTarget::PdfA2b,
    };
    assert!(warning.to_string().contains("PdfA2b"), "{warning}");
}
