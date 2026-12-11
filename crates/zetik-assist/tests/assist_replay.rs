//! `zetik assist replay` digital twin: decrypt a `.zdiag`, re-render, recompile, replay (issue #149).

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use zetik_assist::{
    FlightRecorderFrame, FrameReplay, PrinterProfile, PrinterStatusSnapshot, REPLAY_SUMMARY_FILE,
    ReplayCliArgs, ReplayError, ReplaySummary, ZDIAG_KEY_SEED_LEN, ZdiagError, ZdiagRecipient,
    load_zdiag_key, replay_zdiag, seal_zdiag,
};
use zetik_crypto::{HybridDecapsulationKey, SuiteId};
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DocumentId,
    Gs1Element as IrGs1Element, InkChannel, IrVersion, LabelDocument, Layer, MediaType,
    Orientation, RichTextLayer, TextAlign,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<FrameReplay>();
const _: () = assert_send_sync::<ReplayCliArgs>();
const _: () = assert_send_sync::<ReplayError>();
const _: () = assert_send_sync::<ReplaySummary>();

const CREATED_AT: &str = "2026-12-11T10:00:00.000Z";

/// Offset of the CBOR header: magic (8 bytes), suite (1 byte), header length (4 bytes).
const HEADER_OFFSET: usize = 8 + 1 + 4;

/// PNG file signature.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Values that exist only in the captured frames and must never reach the replay output.
const SENSITIVE: &[&str] = &[
    "09506000134352",
    "5901234123457",
    "10012345678902",
    "L2407",
    "SN0042",
    "PO-2024",
    "Mueller",
    "Müller",
    "Logistik",
    "Lyon",
    "ACME",
    "Jean Dupont",
    "10.42.7.19",
    "Line4",
];

const ORIGINAL_VARIABLES: &str = r#"{
    "gtin14": "09506000134352",
    "best_before": "270315",
    "lot": "L2407-Ab",
    "serial": "SN0042x",
    "itf": "10012345678902",
    "ean": "5901234123457",
    "order": "PO-2024/118 Mueller",
    "ship_to": "Müller GmbH Logistik, 8 Rue Émile Zola, 69003 Lyon Cedex"
}"#;

fn decapsulation_key(seed: u8) -> HybridDecapsulationKey {
    HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem1024Aes256Gcm, &[seed; 64])
        .expect("decapsulation key")
}

fn gs1_elements(pairs: &[(&str, &str)]) -> Vec<IrGs1Element> {
    pairs
        .iter()
        .map(|(ai, expr)| IrGs1Element {
            ai: (*ai).to_owned(),
            expr: (*expr).to_owned(),
        })
        .collect()
}

fn barcode_1d(
    layer_id: &str,
    y_um: i64,
    symbology: Barcode1dSymbology,
    target_module_um: i64,
    data_expr: Option<&str>,
    elements: &[(&str, &str)],
) -> Layer {
    Layer::Barcode1d(Barcode1dLayer {
        layer_id: layer_id.to_owned(),
        x_um: 2_000,
        y_um,
        width_um: 96_000,
        height_um: 16_000,
        symbology,
        target_module_um,
        quiet_zone_modules: 12,
        show_human_readable: true,
        data_expr: data_expr.map(str::to_owned),
        gs1_elements: gs1_elements(elements),
        rotation: Orientation::Deg0,
    })
}

fn erp_label() -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([9_u8; 16]),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 120_000,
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
        layers: vec![
            barcode_1d(
                "gs1_128",
                2_000,
                Barcode1dSymbology::Gs1128,
                250,
                None,
                &[("01", "gtin14"), ("17", "best_before"), ("10", "lot")],
            ),
            barcode_1d(
                "itf14",
                20_000,
                Barcode1dSymbology::Itf14,
                500,
                Some("itf"),
                &[],
            ),
            barcode_1d(
                "ean13",
                38_000,
                Barcode1dSymbology::Ean13,
                264,
                Some("ean"),
                &[],
            ),
            barcode_1d(
                "code128",
                56_000,
                Barcode1dSymbology::Code128Raw,
                250,
                Some("order"),
                &[],
            ),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "gs1_dm".to_owned(),
                x_um: 2_000,
                y_um: 74_000,
                width_um: 30_000,
                height_um: 30_000,
                symbology: Barcode2dSymbology::Gs1DataMatrix,
                target_module_um: 375,
                quiet_zone_modules: 4,
                digital_link_domain: None,
                data_expr: None,
                gs1_elements: gs1_elements(&[
                    ("01", "gtin14"),
                    ("17", "best_before"),
                    ("10", "lot"),
                    ("21", "serial"),
                ]),
                rotation: Orientation::Deg0,
            }),
            Layer::RichText(RichTextLayer {
                layer_id: "ship_to".to_owned(),
                x_um: 36_000,
                y_um: 106_000,
                width_um: 60_000,
                height_um: 10_000,
                font_family: "JetBrains Mono".to_owned(),
                font_size_um: 4_000,
                auto_shrink_min_um: Some(1_500),
                text_expr: "ship_to".to_owned(),
                align: TextAlign::Left,
                inco_formatter: None,
                rotation: Orientation::Deg0,
                reverse: false,
                ink_channel: InkChannel::Black,
            }),
        ],
    }
}

fn frame(index: u32, protocol: &str, dpi: u32, fault: Option<&str>) -> FlightRecorderFrame {
    let mut fault_metadata = BTreeMap::new();
    fault_metadata.insert("operator".to_owned(), "Jean Dupont".to_owned());
    fault_metadata.insert("printer_ip".to_owned(), "10.42.7.19".to_owned());
    FlightRecorderFrame {
        recorded_at_utc: format!("2026-12-11T09:59:5{index}.120Z"),
        job_id: Some(format!("job_000{index}")),
        template_commit_id: Some("c0ffee".to_owned()),
        template_ir_json: Some(serde_json::to_string(&erp_label()).expect("IR serializes")),
        variables_json: Some(ORIGINAL_VARIABLES.to_owned()),
        printer: PrinterProfile {
            printer_id: format!("Line4Lyon{index}"),
            host: Some("prn-lyon.acme.local".to_owned()),
            protocol: protocol.to_owned(),
            dpi,
        },
        payload: b"^XA^FO20,20^FDACME Pharma Mueller^FS^XZ".to_vec(),
        status: Some(PrinterStatusSnapshot {
            ribbon_out: fault == Some("ribbon_out"),
            ..PrinterStatusSnapshot::default()
        }),
        fault_kind: fault.map(str::to_owned),
        fault_metadata,
    }
}

/// A frame captured without its template: only the scrubbed payload can be replayed.
fn payload_only_frame() -> FlightRecorderFrame {
    FlightRecorderFrame {
        template_ir_json: None,
        variables_json: None,
        ..frame(4, "ZPL2", 203, Some("paper_out"))
    }
}

fn realistic_frames() -> Vec<FlightRecorderFrame> {
    vec![
        frame(1, "ZPL2", 203, None),
        frame(2, "ZPL2", 300, Some("ribbon_out")),
        frame(3, "TSPL2", 203, None),
        payload_only_frame(),
    ]
}

fn seal(frames: &[FlightRecorderFrame], key: &HybridDecapsulationKey) -> Vec<u8> {
    let recipient =
        ZdiagRecipient::new("support-test", key.encapsulation_key()).expect("recipient");
    seal_zdiag(frames, &recipient, CREATED_AT).expect("bundle seals")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "zetik-replay-{tag}-{}-{}",
            std::process::id(),
            rand_suffix()
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read out dir")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    files.sort();
    files
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replays_a_multi_frame_bundle_end_to_end_under_three_seconds() {
    let key = decapsulation_key(7);
    let bundle = seal(&realistic_frames(), &key);
    let tmp = TempDir::new("e2e");
    let out_dir = tmp.path().join("out");

    let started = Instant::now();
    let summary = replay_zdiag(&bundle, &key, &out_dir)
        .await
        .expect("bundle replays");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "replay took {elapsed:?}, budget is 3 s"
    );

    assert_eq!(summary.frame_count, 4);
    assert_eq!(summary.frames.len(), 4);
    assert!(summary.scrubbed);
    assert_eq!(summary.recipient_key_id, "support-test");
    assert!(summary.all_accepted(), "{}", summary.render_text());

    for (index, frame) in summary.frames.iter().enumerate() {
        assert_eq!(frame.index, index);
        assert!(frame.simulator_accepted, "frame {index} was not accepted");
        assert!(frame.simulator_labels >= 1, "frame {index} printed nothing");
        let payload_path = out_dir.join(&frame.payload_file);
        assert!(payload_path.is_file(), "{} missing", frame.payload_file);
    }

    let rendered: Vec<_> = summary.frames[..3].iter().collect();
    for frame in &rendered {
        assert_eq!(frame.payload_source, "recompiled");
        assert!(
            !frame.png_files.is_empty(),
            "frame {} has no PNG",
            frame.index
        );
        for png in &frame.png_files {
            let bytes = std::fs::read(out_dir.join(png)).expect("PNG is written");
            assert!(bytes.starts_with(PNG_SIGNATURE), "{png} is not a PNG");
        }
    }
    assert_eq!(summary.frames[0].protocol, "ZPL2");
    assert_eq!(summary.frames[1].dpi, 300);
    assert_eq!(summary.frames[1].fault_kind.as_deref(), Some("ribbon_out"));
    let extension = |name: &str| {
        Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_owned)
    };
    assert_eq!(
        extension(&summary.frames[0].payload_file).as_deref(),
        Some("zpl")
    );
    assert_eq!(
        extension(&summary.frames[2].payload_file).as_deref(),
        Some("tspl")
    );
    assert!(
        std::fs::read(out_dir.join(&summary.frames[0].payload_file))
            .expect("ZPL written")
            .starts_with(b"^XA"),
        "recompiled ZPL stream starts with ^XA"
    );

    let payload_only = &summary.frames[3];
    assert_eq!(payload_only.payload_source, "captured");
    assert_eq!(payload_only.png_files, Vec::<String>::new());

    let summary_json = std::fs::read_to_string(out_dir.join(REPLAY_SUMMARY_FILE))
        .expect("summary file is written");
    let parsed: serde_json::Value = serde_json::from_str(&summary_json).expect("summary is JSON");
    assert_eq!(parsed["frame_count"], 4);
    assert_eq!(summary.to_json(), summary_json);
    let text = summary.render_text();
    assert!(text.contains("4 frame(s)"), "{text}");

    let mut haystacks: Vec<Vec<u8>> = files_in(&out_dir)
        .iter()
        .map(|path| std::fs::read(path).expect("output readable"))
        .collect();
    haystacks.push(text.into_bytes());
    for haystack in &haystacks {
        let lossy = String::from_utf8_lossy(haystack);
        for leaked in SENSITIVE {
            assert!(!lossy.contains(leaked), "{leaked} leaked into the replay");
        }
    }
}

#[tokio::test]
async fn wrong_key_fails_closed_without_writing_output() {
    let bundle = seal(&realistic_frames()[..1], &decapsulation_key(7));
    let tmp = TempDir::new("wrong-key");
    let out_dir = tmp.path().join("out");

    let err = replay_zdiag(&bundle, &decapsulation_key(8), &out_dir)
        .await
        .expect_err("wrong key is refused");
    assert_eq!(err, ReplayError::Bundle(ZdiagError::DecryptionFailed));
    assert!(!out_dir.exists(), "no output for a refused bundle");
}

#[tokio::test]
async fn tampered_ciphertext_and_header_fail_closed() {
    let key = decapsulation_key(7);
    let bundle = seal(&realistic_frames()[..1], &key);
    let tmp = TempDir::new("tamper");

    for offset in [HEADER_OFFSET + 4, bundle.len() / 2, bundle.len() - 1] {
        let mut tampered = bundle.clone();
        tampered[offset] ^= 0x01;
        let out_dir = tmp.path().join(format!("out-{offset}"));
        let err = replay_zdiag(&tampered, &key, &out_dir)
            .await
            .expect_err("tampered bundle is refused");
        assert!(
            matches!(err, ReplayError::Bundle(_)),
            "offset {offset}: {err:?}"
        );
        assert!(!out_dir.exists(), "offset {offset} wrote output");
    }
}

#[tokio::test]
async fn malformed_frame_fails_closed_without_writing_output() {
    let key = decapsulation_key(7);
    let mut broken = frame(1, "ZPL2", 203, None);
    broken.template_ir_json = Some("{\"not\": \"a label\"".to_owned());
    let bundle = seal(&[frame(2, "ZPL2", 203, None), broken], &key);
    let tmp = TempDir::new("malformed");
    let out_dir = tmp.path().join("out");

    let err = replay_zdiag(&bundle, &key, &out_dir)
        .await
        .expect_err("malformed IR is refused");
    assert!(
        matches!(err, ReplayError::MalformedFrame { index: 1, .. }),
        "{err:?}"
    );
    assert!(!out_dir.exists(), "a malformed frame writes nothing");
}

#[tokio::test]
async fn unsupported_dpi_is_a_malformed_frame() {
    let key = decapsulation_key(7);
    let bundle = seal(&[frame(1, "ZPL2", 150, None)], &key);
    let tmp = TempDir::new("dpi");

    let err = replay_zdiag(&bundle, &key, &tmp.path().join("out"))
        .await
        .expect_err("150 dpi is refused");
    assert!(
        matches!(err, ReplayError::MalformedFrame { index: 0, .. }),
        "{err:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_output_directory_is_refused() {
    let key = decapsulation_key(7);
    let bundle = seal(&realistic_frames()[..1], &key);
    let tmp = TempDir::new("symlink-dir");
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("target dir");
    let link = tmp.path().join("out");
    std::os::unix::fs::symlink(&elsewhere, &link).expect("symlink");

    let err = replay_zdiag(&bundle, &key, &link)
        .await
        .expect_err("symlinked out dir is refused");
    assert!(matches!(err, ReplayError::OutputEscape(_)), "{err:?}");
    assert!(
        files_in(&elsewhere).is_empty(),
        "nothing lands behind the link"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_output_file_is_refused_and_its_target_untouched() {
    let key = decapsulation_key(7);
    let bundle = seal(&realistic_frames()[..1], &key);
    let tmp = TempDir::new("symlink-file");
    let victim = tmp.path().join("victim.txt");
    std::fs::write(&victim, b"keep me").expect("victim");
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).expect("out dir");
    std::os::unix::fs::symlink(&victim, out_dir.join(REPLAY_SUMMARY_FILE)).expect("symlink");

    let err = replay_zdiag(&bundle, &key, &out_dir)
        .await
        .expect_err("symlinked output file is refused");
    assert!(matches!(err, ReplayError::OutputEscape(_)), "{err:?}");
    assert_eq!(std::fs::read(&victim).expect("victim"), b"keep me");
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn cli_arguments_parse_and_reject_missing_or_unknown_flags() {
    let parsed = ReplayCliArgs::parse(args(&[
        "bundle.zdiag",
        "--key",
        "support.seed",
        "--out-dir",
        "out",
        "--json",
    ]))
    .expect("full argument set parses");
    assert_eq!(parsed.bundle, PathBuf::from("bundle.zdiag"));
    assert_eq!(parsed.key, PathBuf::from("support.seed"));
    assert_eq!(parsed.out_dir, PathBuf::from("out"));
    assert!(parsed.json);

    for bad in [
        args(&["--key", "k", "--out-dir", "o"]),
        args(&["b.zdiag", "--out-dir", "o"]),
        args(&["b.zdiag", "--key", "k"]),
        args(&["b.zdiag", "--key", "k", "--out-dir", "o", "--force"]),
        args(&["b.zdiag", "c.zdiag", "--key", "k", "--out-dir", "o"]),
        args(&["b.zdiag", "--key"]),
    ] {
        assert!(ReplayCliArgs::parse(bad.clone()).is_err(), "{bad:?} parsed");
    }
}

#[tokio::test]
async fn cli_run_replays_bundle_and_key_files() {
    let key = decapsulation_key(7);
    let tmp = TempDir::new("cli");
    let bundle_path = tmp.path().join("case.zdiag");
    std::fs::write(&bundle_path, seal(&realistic_frames()[..1], &key)).expect("bundle file");
    let key_path = tmp.path().join("support.seed");
    std::fs::write(&key_path, "07".repeat(ZDIAG_KEY_SEED_LEN)).expect("key file");
    let out_dir = tmp.path().join("out");

    let cli = ReplayCliArgs {
        bundle: bundle_path,
        key: key_path,
        out_dir: out_dir.clone(),
        json: true,
    };
    let summary = cli.run().await.expect("CLI replay succeeds");
    assert!(summary.all_accepted());
    let rendered: serde_json::Value =
        serde_json::from_str(&cli.render(&summary)).expect("JSON output");
    assert_eq!(rendered["frame_count"], 1);
    assert!(out_dir.join(REPLAY_SUMMARY_FILE).is_file());
}

#[test]
fn decapsulation_key_loads_from_a_raw_or_hex_seed() {
    let seed = [7_u8; ZDIAG_KEY_SEED_LEN];
    let expected = decapsulation_key(7).encapsulation_key();

    let raw = load_zdiag_key(&seed).expect("raw seed loads");
    assert_eq!(raw.encapsulation_key(), expected);

    // Hex with a trailing newline, as an editor would save it.
    let hex = "07".repeat(ZDIAG_KEY_SEED_LEN);
    let from_hex = load_zdiag_key(format!("{hex}\n").as_bytes()).expect("hex seed loads");
    assert_eq!(from_hex.encapsulation_key(), expected);

    assert!(matches!(
        load_zdiag_key(&[7_u8; 63]),
        Err(ReplayError::InvalidKey(_))
    ));
    assert!(matches!(
        load_zdiag_key(&[b'z'; 128]),
        Err(ReplayError::InvalidKey(_))
    ));
}
