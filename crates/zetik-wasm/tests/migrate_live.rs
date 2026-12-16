//! Native integration tests for `migrate_legacy_stream_inner` (ZPL, PRN, TSPL, diagnostics, cap).

// Rust guideline compliant 2026-10-09

use std::error::Error;

use zetik_ir::LabelDocument;
use zetik_migrate::{Equivalence, LegacyLanguage};
use zetik_wasm::{
    MAX_LEGACY_STREAM_BYTES, MigrationReport, WasmError, migrate_legacy_stream_inner,
};

fn parse_report(json: &str) -> Result<MigrationReport, Box<dyn Error>> {
    Ok(serde_json::from_str(json)?)
}

#[test]
fn zpl_stream_decompiles_with_optical_equivalence_and_rgba_frames() -> Result<(), Box<dyn Error>> {
    let zpl = b"^XA\n^PW400\n^LL240\n^FO20,20^GB360,200,4^FS\n^FO40,50^A0N,30,30^FDLOT 2026-A^FS\n^BY2\n^FO40,100^BCN,70,N,N,N^FD12345678^FS\n^XZ\n";
    let frame = migrate_legacy_stream_inner(zpl, "{}")?;

    let report = parse_report(frame.report_json_str())?;
    assert_eq!(report.detected_language, LegacyLanguage::Zpl);
    assert_eq!(report.dpi, 203);
    assert_eq!(report.width_dots, 400);
    assert_eq!(report.height_dots, 240);
    assert!(
        report.skipped_commands.is_empty(),
        "unexpected skipped commands: {:?}",
        report.skipped_commands
    );
    assert!(!report.incomplete);

    let doc = LabelDocument::from_json(&report.document_json)?;
    assert!(doc.layers.len() >= 3);

    let verdict = report.verdict.ok_or("verdict must be present")?;
    assert_eq!(verdict.outcome, Equivalence::Equivalent);
    assert!(report.total_layers >= 3);
    assert_eq!(report.matched_layers, report.total_layers);
    assert!(report.pixel_match_bps >= 9_000);

    assert_eq!(frame.reference_width_dots(), 400);
    assert_eq!(frame.reference_height_dots(), 240);
    assert_eq!(frame.reconstructed_width_dots(), 400);
    assert_eq!(frame.reconstructed_height_dots(), 240);
    assert_eq!(frame.reference_rgba_bytes().len(), 400 * 240 * 4);
    assert_eq!(frame.reconstructed_rgba_bytes().len(), 400 * 240 * 4);
    assert!(
        frame
            .reference_rgba_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 128),
        "reference frame must contain inked thermal dots"
    );
    assert!(
        frame
            .reconstructed_rgba_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 128),
        "reconstructed frame must contain inked thermal dots"
    );
    Ok(())
}

#[test]
fn prn_spool_captures_auto_detect_zpl_and_tspl() -> Result<(), Box<dyn Error>> {
    // Windows printer spool `.prn` files often carry PJL / whitespace headers before ^XA.
    let zpl_prn = b"\x1b%-12345X@PJL COMMENT SPOOL\r\n^XA^PW200^LL120^FO10,10^GB40,20,4^FS^XZ\r\n";
    let zpl_frame = migrate_legacy_stream_inner(zpl_prn, "")?;
    let zpl_report = parse_report(zpl_frame.report_json_str())?;
    assert_eq!(zpl_report.detected_language, LegacyLanguage::Zpl);
    assert_eq!(
        zpl_report.verdict.as_ref().map(|v| v.outcome),
        Some(Equivalence::Equivalent)
    );

    let tspl_prn = b"SIZE 50 mm,30 mm\r\nGAP 3 mm,0 mm\r\nCLS\r\nBAR 20,20,120,40\r\nPRINT 1,1\r\n";
    let tspl_frame = migrate_legacy_stream_inner(tspl_prn, "{}")?;
    let tspl_report = parse_report(tspl_frame.report_json_str())?;
    assert_eq!(tspl_report.detected_language, LegacyLanguage::Tspl);
    assert_eq!(
        tspl_report.verdict.as_ref().map(|v| v.outcome),
        Some(Equivalence::Equivalent)
    );
    Ok(())
}

#[test]
fn tspl_stream_decompiles_with_text_and_barcode() -> Result<(), Box<dyn Error>> {
    let tspl = b"SIZE 60 mm,40 mm\r\nCLS\r\nBAR 16,16,200,8\r\nTEXT 16,40,\"3\",0,1,1,\"ZETIK TSPL\"\r\nBARCODE 16,90,\"128\",60,1,0,2,2,\"LOT42\"\r\nPRINT 1\r\n";
    let frame = migrate_legacy_stream_inner(tspl, r#"{"dpi":203}"#)?;
    let report = parse_report(frame.report_json_str())?;
    assert_eq!(report.detected_language, LegacyLanguage::Tspl);
    assert!(!report.incomplete);
    assert_eq!(
        report.verdict.as_ref().map(|v| v.outcome),
        Some(Equivalence::Equivalent)
    );
    assert!(frame.reference_width_dots() > 0);
    assert!(frame.reconstructed_width_dots() > 0);
    Ok(())
}

#[test]
fn extracts_variables_and_reports_skipped_commands_and_raster_fallbacks()
-> Result<(), Box<dyn Error>> {
    // ^FN1 extracts a dynamic variable; ^XX1 is an unknown command -> skipped;
    // ^GB extending past the label width triggers a clipped raster fallback.
    let zpl = b"^XA^PW120^LL80^FO10,10^A0N,20,20^FN1^FDLOT-001^FS^FO90,40^GB60,20,20^FS^XX1^XZ";
    let frame = migrate_legacy_stream_inner(zpl, "{}")?;
    let report = parse_report(frame.report_json_str())?;

    assert!(report.incomplete);
    assert_eq!(
        report.verdict.as_ref().map(|v| v.outcome),
        Some(Equivalence::Incomplete)
    );
    assert!(
        !report.variables.is_empty(),
        "expected ^FN1 variable to be extracted"
    );
    assert!(
        report.skipped_commands.iter().any(|cmd| cmd.name == "^XX"),
        "expected unknown ^XX command in skipped_commands, got: {:?}",
        report.skipped_commands
    );
    assert!(
        !report.raster_fallbacks.is_empty(),
        "expected clipped ^GB element to trigger a raster fallback"
    );
    Ok(())
}

#[test]
fn rejects_oversized_stream_at_cap_plus_one_byte_and_accepts_exact_cap()
-> Result<(), Box<dyn Error>> {
    let oversized = vec![b' '; MAX_LEGACY_STREAM_BYTES + 1];
    let Err(err) = migrate_legacy_stream_inner(&oversized, "{}") else {
        return Err("input at cap + 1 byte must be rejected before parsing".into());
    };
    assert!(
        matches!(
            err,
            WasmError::InputTooLarge {
                max_bytes,
                actual_bytes,
            } if max_bytes == MAX_LEGACY_STREAM_BYTES && actual_bytes == MAX_LEGACY_STREAM_BYTES + 1
        ),
        "unexpected error variant: {err:?}"
    );

    // Exact 512 KiB stream (padded with harmless leading spaces before ^XA) is accepted.
    let payload = b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ";
    let mut exact = vec![b' '; MAX_LEGACY_STREAM_BYTES - payload.len()];
    exact.extend_from_slice(payload);
    assert_eq!(exact.len(), MAX_LEGACY_STREAM_BYTES);

    let frame = migrate_legacy_stream_inner(&exact, "{}")?;
    let report = parse_report(frame.report_json_str())?;
    assert_eq!(report.detected_language, LegacyLanguage::Zpl);
    Ok(())
}
