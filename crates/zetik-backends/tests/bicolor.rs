//! Integration tests for spot-red handling: thermal fail-closed, dual-head and
//! preprinted-stock modes, and the bicolor `PDF/A-2b` proof.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use std::collections::BTreeMap;

use miniz_oxide::inflate::decompress_to_vec_zlib;
use zetik_backends::{
    BackendError, BackendTarget, BicolorMode, PreprintedSlot, PrintJobConfig, compile,
};
use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, InkChannel, IrVersion, LabelDocument, Layer, MediaType, Orientation,
    PolygonLayer, ShapeBoxLayer,
};
use zetik_render::{EmptyAssetResolver, QuantizedLabel, ThermalHeadProfile, prepare_label};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<BicolorMode>();
const _: () = assert_send_sync::<PreprintedSlot>();

const THERMAL_TARGETS: [BackendTarget; 4] = [
    BackendTarget::Zpl2,
    BackendTarget::Tspl2,
    BackendTarget::Sbpl,
    BackendTarget::Dpl,
];

/// The slot the GHS diamond of [`ghs_document`] is drawn in.
const DIAMOND_SLOT: PreprintedSlot = PreprintedSlot {
    x_um: 10_000,
    y_um: 10_000,
    width_um: 30_000,
    height_um: 30_000,
};

fn frame() -> Layer {
    Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "frame".to_owned(),
        x_um: 1_000,
        y_um: 1_000,
        width_um: 48_000,
        height_um: 48_000,
        stroke_um: 500,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    })
}

fn diamond(ink: InkChannel) -> Layer {
    Layer::Polygon(PolygonLayer::diamond(
        "ghs_diamond",
        DIAMOND_SLOT.x_um,
        DIAMOND_SLOT.y_um,
        DIAMOND_SLOT.width_um,
        DIAMOND_SLOT.height_um,
        1_000,
        ink,
    ))
}

/// 50 x 50 mm label built from `layers`.
fn document(orientation: Orientation, layers: Vec<Layer>) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_1,
        id: DocumentId::from_bytes([7u8; 16]),
        canvas: Canvas {
            width_um: 50_000,
            height_um: 50_000,
            corner_radius_um: 0,
            gap_um: 2_000,
            media_type: MediaType::DirectThermal,
            orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    }
}

/// A black frame and a spot-red GHS diamond.
fn ghs_document(orientation: Orientation) -> LabelDocument {
    document(orientation, vec![frame(), diamond(InkChannel::SpotRed)])
}

fn prepare(doc: &LabelDocument) -> Vec<QuantizedLabel> {
    prepare_label(
        doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare_label succeeds")
}

fn config(bicolor: BicolorMode) -> PrintJobConfig {
    PrintJobConfig {
        bicolor,
        ..PrintJobConfig::default()
    }
}

fn preprinted(slots: Vec<PreprintedSlot>) -> PrintJobConfig {
    config(BicolorMode::PreprintedStock { slots })
}

#[test]
fn thermal_targets_fail_closed_on_spot_red_by_default() {
    let labels = prepare(&ghs_document(Orientation::Deg0));
    for target in THERMAL_TARGETS {
        let err = compile(&labels, target, &PrintJobConfig::default())
            .expect_err("spot red must not silently print in black");
        assert!(
            matches!(
                err,
                BackendError::UnsupportedFeature { target: t, .. } if t == target
            ),
            "{target:?}: unexpected error {err:?}"
        );
    }
}

#[test]
fn thermal_targets_ignore_bicolor_mode_without_spot_red() {
    let labels = prepare(&document(Orientation::Deg0, vec![frame()]));
    for target in THERMAL_TARGETS {
        let mono = compile(&labels, target, &PrintJobConfig::default()).expect("monochrome");
        let dual = compile(&labels, target, &config(BicolorMode::DualHead)).expect("dual head");
        assert_eq!(
            mono, dual,
            "{target:?}: black-only labels compile unchanged"
        );
    }
}

#[test]
fn dual_head_emits_the_black_plane_then_the_red_plane() {
    for orientation in [Orientation::Deg0, Orientation::Deg90] {
        let labels = prepare(&ghs_document(orientation));
        let black_only = prepare(&document(orientation, vec![frame()]));
        let red_as_black = prepare(&document(orientation, vec![diamond(InkChannel::Black)]));
        for target in THERMAL_TARGETS {
            let out = compile(&labels, target, &config(BicolorMode::DualHead))
                .expect("dual head compiles spot red");
            let again = compile(&labels, target, &config(BicolorMode::DualHead))
                .expect("dual head compiles deterministically");
            assert_eq!(out, again, "{target:?}: dual-head output is deterministic");

            let mut expected =
                compile(&black_only, target, &PrintJobConfig::default()).expect("black plane");
            expected.extend(
                compile(&red_as_black, target, &PrintJobConfig::default()).expect("red plane"),
            );
            assert_eq!(
                out, expected,
                "{target:?} {orientation:?}: black plane followed by red plane"
            );
        }
    }
}

#[test]
fn preprinted_stock_prints_only_the_black_plane_when_red_matches_a_slot() {
    for orientation in [Orientation::Deg0, Orientation::Deg270] {
        let labels = prepare(&ghs_document(orientation));
        let black_only = prepare(&document(orientation, vec![frame()]));
        for target in THERMAL_TARGETS {
            let out = compile(&labels, target, &preprinted(vec![DIAMOND_SLOT]))
                .expect("aligned slot compiles");
            let expected =
                compile(&black_only, target, &PrintJobConfig::default()).expect("black plane");
            assert_eq!(
                out, expected,
                "{target:?} {orientation:?}: only the black plane is printed"
            );
        }
    }
}

#[test]
fn preprinted_stock_rejects_a_red_layer_off_every_slot() {
    let labels = prepare(&ghs_document(Orientation::Deg0));
    let shifted = PreprintedSlot {
        x_um: DIAMOND_SLOT.x_um + 5_000,
        ..DIAMOND_SLOT
    };
    for target in THERMAL_TARGETS {
        let err = compile(&labels, target, &preprinted(vec![shifted]))
            .expect_err("misaligned stock must fail closed");
        assert!(
            matches!(
                &err,
                BackendError::PreprintedStockMismatch { layer_id, .. } if layer_id == "ghs_diamond"
            ),
            "{target:?}: unexpected error {err:?}"
        );
    }
}

#[test]
fn preprinted_stock_without_slots_is_an_invalid_job_config() {
    let labels = prepare(&ghs_document(Orientation::Deg0));
    let err = compile(&labels, BackendTarget::Zpl2, &preprinted(Vec::new()))
        .expect_err("empty slot list is rejected");
    assert!(
        matches!(err, BackendError::InvalidJobConfig { .. }),
        "unexpected error {err:?}"
    );
}

#[test]
fn bicolor_mode_round_trips_through_json_and_defaults_to_monochrome() {
    assert_eq!(BicolorMode::default(), BicolorMode::Monochrome);
    let job = preprinted(vec![DIAMOND_SLOT]);
    let json = serde_json::to_string(&job).expect("serialize");
    assert!(json.contains(r#""mode":"preprinted_stock""#), "{json}");
    let back: PrintJobConfig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, job);

    let dual: BicolorMode = serde_json::from_str(r#"{"mode":"dual_head"}"#).expect("dual head");
    assert_eq!(dual, BicolorMode::DualHead);

    let default_json = serde_json::to_string(&PrintJobConfig::default()).expect("serialize");
    assert!(
        !default_json.contains("bicolor"),
        "monochrome jobs keep their existing JSON: {default_json}"
    );
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn inflated_streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    while let Some(rel_start) = find_subslice(&pdf[pos..], b"stream\n") {
        let data_start = pos + rel_start + b"stream\n".len();
        let Some(rel_end) = find_subslice(&pdf[data_start..], b"\nendstream") else {
            break;
        };
        if let Ok(data) = decompress_to_vec_zlib(&pdf[data_start..data_start + rel_end]) {
            out.push_str(&String::from_utf8_lossy(&data));
            out.push('\n');
        }
        pos = data_start + rel_end + b"\nendstream".len();
    }
    out
}

#[test]
fn pdf_a2b_paints_spot_red_as_d62828_and_black_as_000000() {
    let labels = prepare(&ghs_document(Orientation::Deg0));
    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("PDF/A-2b renders spot red");
    let again = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("PDF/A-2b renders deterministically");
    assert_eq!(pdf, again, "PDF/A-2b output is byte-deterministic");

    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("<pdfaid:part>2</pdfaid:part>"), "pdfaid part");
    assert!(
        text.contains("<pdfaid:conformance>B</pdfaid:conformance>"),
        "pdfaid conformance"
    );

    let content = inflated_streams(&pdf);
    // #D62828 is (214, 40, 40) / 255 = (0.839, 0.157, 0.157).
    assert!(
        content.contains("0.839 0.157 0.157 RG") || content.contains("0.839 0.157 0.157 rg"),
        "spot-red diamond is painted in #D62828: {content}"
    );
    assert!(
        content.contains("0 0 0 RG") || content.contains("0 0 0 rg"),
        "black frame is painted in #000000: {content}"
    );
}

#[test]
fn pdf_a2b_without_spot_red_paints_no_red() {
    let labels = prepare(&document(Orientation::Deg0, vec![frame()]));
    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("PDF/A-2b renders black only");
    let content = inflated_streams(&pdf);
    assert!(
        !content.contains("0.839 0.157 0.157"),
        "black-only labels carry no red operator"
    );
}
