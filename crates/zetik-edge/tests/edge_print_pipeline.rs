//! In-process integration tests for [`EdgePrintPipeline`] without an HTTP server.
//!
//! Exercises IR template compilation, pre-rendered payload parity, batch dispatch,
//! idempotent replay/conflict semantics, RFID planning and detached-decision
//! resumption across pipeline restart, Flight Recorder capture, odometer
//! persistence, and `print_ledger` sealing directly on `EdgePrintPipeline`.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert pipeline invariants via expect"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tempfile::{TempDir, tempdir};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CborValue, Clock, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, DEFAULT_LABEL_GAP_UM, DEFAULT_LABEL_HEIGHT_UM,
    EdgeError, EdgeEvent, EdgePrintPipeline, EdgePrintPipelineConfig, EdgeStore, EdgeStoreConfig,
    LocalWritePort, MAX_PRINT_QUANTITY, ManualClock, PrintAuditMetadata, PrintBatchItem,
    PrintInput, PrintRequest, PrintScaleMetadata, RFID_RECONCILIATION_DECIDED_EVENT_TYPE,
    RfidDecision, RfidPendingDecision, SystemClock, decode_deterministic_cbor,
};
use zetik_spool::{
    FaultKind, PayloadFormat, PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

const OUT_OF_BAND_RFID_LABEL: &str =
    include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x23_u8; 64]).expect("signing key")
}

fn plain_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "sku": { "type": "string", "max_length": 32 }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "sku-text",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "sku",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ]
    }))
    .expect("serialize plain IR")
}

fn sscc96_rfid_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc99",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "sscc": { "type": "string", "max_length": 18 }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "sscc-text",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "sscc",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ],
        "rfid": {
            "scheme": "sscc_96",
            "gs1_company_prefix": "0614141",
            "serial_expr": "sscc",
            "verify_after_write": true,
            "void_pattern_on_fail": true,
            "filter_value": 2
        }
    }))
    .expect("serialize RFID IR")
}

struct PipelineFixture {
    _dir: TempDir,
    db_path: PathBuf,
    store: EdgeStore,
    pipeline: EdgePrintPipeline,
    printer: VirtualPrinterHandle,
}

impl PipelineFixture {
    async fn new(
        pool_id: &str,
        commit_id: &str,
        ir_payload: Vec<u8>,
        clock: Arc<dyn Clock>,
        rfid_tid_seed: Option<u32>,
    ) -> Self {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("pipeline.db");
        let store = EdgeStore::open(
            &EdgeStoreConfig::new(&db_path),
            signing_key(),
            clock.clone(),
        )
        .expect("open store");

        let loopback_any = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let mut printer_cfg = VirtualPrinterConfig::new("ZT411-PIPE")
            .with_tcp_bind(loopback_any)
            .with_snmp_bind(loopback_any);
        if let Some(seed) = rfid_tid_seed {
            printer_cfg = printer_cfg.with_rfid_tid_seed(seed);
        }
        let printer = VirtualPrinter::spawn(printer_cfg)
            .await
            .expect("spawn virtual printer");
        let printer_addr = printer.tcp_addr();

        store
            .create_printer_pool(CreatePrinterPoolInput {
                id: Some(pool_id.to_owned()),
                name: "Test Pool".to_owned(),
                site_id: "site-local".to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 4,
            })
            .expect("create pool");
        store
            .create_printer_endpoint(CreatePrinterEndpointInput {
                id: Some("printer-1".to_owned()),
                pool_id: pool_id.to_owned(),
                name: "Zebra 1".to_owned(),
                host: printer_addr.ip().to_string(),
                port: printer_addr.port(),
                protocol: "ZPL".to_owned(),
                role: PoolRole::Primary,
                dpi: 203,
                head_max_um: 50_000_000_000,
            })
            .expect("create printer");
        store
            .create_template(CreateTemplateInput {
                id: Some("tpl-1".to_owned()),
                tenant_id: "local".to_owned(),
                slug: "tpl-1".to_owned(),
                name: "Template 1".to_owned(),
                description: "Pipeline test template".to_owned(),
            })
            .expect("create template");
        store
            .create_template_commit(CreateTemplateCommitInput {
                id: Some(commit_id.to_owned()),
                template_id: "tpl-1".to_owned(),
                parent_commit_id: None,
                ir_payload,
                author_id: "admin".to_owned(),
                commit_message: "Initial commit".to_owned(),
                activate: true,
            })
            .expect("create commit");

        let pipeline = EdgePrintPipeline::new(
            store.clone(),
            clock,
            EdgePrintPipelineConfig {
                write_port: Arc::new(LocalWritePort::new(store.clone())),
                ..EdgePrintPipelineConfig::default()
            },
        )
        .expect("create pipeline");

        Self {
            _dir: dir,
            db_path,
            store,
            pipeline,
            printer,
        }
    }
}

fn template_request(
    pool_id: &str,
    idem_key: &str,
    commit_id: &str,
    variables: serde_json::Value,
    quantity: u32,
    source: &str,
    actor_id: &str,
) -> PrintRequest {
    PrintRequest {
        pool_id: pool_id.to_owned(),
        idempotency_key: idem_key.to_owned(),
        input: PrintInput::Template {
            template_commit_id: Some(commit_id.to_owned()),
            variables,
            quantity,
        },
        format: PayloadFormat::Zpl2,
        height_um: DEFAULT_LABEL_HEIGHT_UM,
        gap_um: DEFAULT_LABEL_GAP_UM,
        source: source.to_owned(),
        actor_id: actor_id.to_owned(),
        audit: PrintAuditMetadata::default(),
        fingerprint_tag: None,
    }
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn edge_print_pipeline_public_types_are_send_and_sync() {
    assert_send_sync::<EdgePrintPipeline>();
    assert_send_sync::<EdgePrintPipelineConfig>();
    assert_send_sync::<PrintRequest>();
    assert_send_sync::<PrintInput>();
    assert_send_sync::<PrintBatchItem>();
    assert_send_sync::<PrintAuditMetadata>();
    assert_send_sync::<PrintScaleMetadata>();
}

#[tokio::test]
async fn dispatch_compiles_ir_template_captures_flight_frame_and_seals_ledger() {
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let fix = PipelineFixture::new("pool-ir", "commit-sku-v1", plain_ir_json(), clock, None).await;

    let req = template_request(
        "pool-ir",
        "pipe-ir-001",
        "commit-sku-v1",
        serde_json::json!({ "sku": "SKU-998877" }),
        1,
        "MQTT",
        "mqtt:line-1",
    );
    let resp = fix
        .pipeline
        .dispatch(req.clone())
        .await
        .expect("dispatch IR");
    assert!(!resp.deduplicated);
    assert_eq!(resp.status, "COMPLETED");
    assert_eq!(resp.total_labels, 1);
    assert!(
        resp.ledger_ref
            .as_deref()
            .is_some_and(|r| r.starts_with("sha512:"))
    );

    let received = fix.printer.printed_labels().await;
    assert_eq!(received.len(), 1);
    let zpl = String::from_utf8_lossy(&received[0]);
    assert!(zpl.contains("^PW800") && zpl.contains("^LL400") && zpl.contains("^GFA,"));
    assert!(!zpl.contains("commit-sku-v1|000000"));

    // Idempotent replay returns same job without reprinting; different payload conflicts.
    let replay = fix.pipeline.dispatch(req).await.expect("idempotent replay");
    assert!(replay.deduplicated);
    assert_eq!(replay.job_id, resp.job_id);
    assert_eq!(fix.printer.printed_labels().await.len(), 1);

    let conflict_req = template_request(
        "pool-ir",
        "pipe-ir-001",
        "commit-sku-v1",
        serde_json::json!({ "sku": "SKU-DIFFERENT" }),
        1,
        "MQTT",
        "mqtt:line-1",
    );
    assert!(matches!(
        fix.pipeline.dispatch(conflict_req).await,
        Err(EdgeError::Conflict(_))
    ));

    // Verify Flight Recorder, ledger seal, and persisted odometer.
    let frames = fix.store.list_flight_frames().expect("flight frames");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].job_id.as_deref(), Some(resp.job_id.as_str()));
    assert_eq!(frames[0].payload.trim_ascii_end(), received[0].as_slice());

    assert!(fix.store.verify_ledger(None).expect("verify").total_entries >= 1);
    let entries = fix.store.read_ledger_entries(1, 100).expect("list ledger");
    let completed = entries
        .iter()
        .find(|e| e.event_type == "PRINT_COMPLETED" && e.job_id.as_deref() == Some(&resp.job_id))
        .expect("PRINT_COMPLETED entry");
    assert_eq!(completed.actor_id, "mqtt:line-1");

    let endpoints = fix
        .store
        .list_printer_endpoints(Some("pool-ir"))
        .expect("endpoints");
    assert!(endpoints[0].head_odometer_um > 0);

    // Verify PrintInput::Batch compiles distinct variable bindings per item.
    let batch_resp = fix
        .pipeline
        .dispatch(PrintRequest {
            pool_id: "pool-ir".to_owned(),
            idempotency_key: "pipe-batch-001".to_owned(),
            input: PrintInput::Batch {
                template_commit_id: Some("commit-sku-v1".to_owned()),
                items: vec![
                    PrintBatchItem {
                        variables: serde_json::json!({ "sku": "SKU-ALPHA" }),
                        raw_payload: None,
                    },
                    PrintBatchItem {
                        variables: serde_json::json!({ "sku": "SKU-BETA" }),
                        raw_payload: None,
                    },
                ],
            },
            format: PayloadFormat::Zpl2,
            height_um: DEFAULT_LABEL_HEIGHT_UM,
            gap_um: DEFAULT_LABEL_GAP_UM,
            source: "REST".to_owned(),
            actor_id: "apikey:batch".to_owned(),
            audit: PrintAuditMetadata::default(),
            fingerprint_tag: None,
        })
        .await
        .expect("dispatch batch");
    assert_eq!(batch_resp.total_labels, 2);
    let all_printed = fix.printer.printed_labels().await;
    assert_eq!(all_printed.len(), 3);
    assert_ne!(all_printed[1], all_printed[2]);

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}

fn pre_rendered_request(
    pool_id: &str,
    idem_key: &str,
    payload: Vec<u8>,
    quantity: u32,
) -> PrintRequest {
    PrintRequest {
        input: PrintInput::PreRendered {
            payload,
            template_commit_id: None,
            variables: serde_json::json!({}),
            quantity,
        },
        ..template_request(
            pool_id,
            idem_key,
            "",
            serde_json::Value::Null,
            1,
            "REST",
            "apikey:qty",
        )
    }
}

#[tokio::test]
async fn dispatch_rejects_a_quantity_above_the_limit_before_reserving_a_job() {
    let clock = Arc::new(SystemClock);
    let fix = PipelineFixture::new("pool-qty", "commit-sku-v1", plain_ir_json(), clock, None).await;

    let template = |quantity| {
        template_request(
            "pool-qty",
            "qty-template",
            "commit-sku-v1",
            serde_json::json!({ "sku": "SKU-1" }),
            quantity,
            "REST",
            "apikey:qty",
        )
    };
    let pre_rendered =
        |quantity| pre_rendered_request("pool-qty", "qty-raw", b"^XA^XZ".to_vec(), quantity);

    for request in [
        template(MAX_PRINT_QUANTITY + 1),
        pre_rendered(MAX_PRINT_QUANTITY + 1),
    ] {
        let err = fix
            .pipeline
            .dispatch(request)
            .await
            .expect_err("quantity above the limit");
        assert!(
            matches!(&err, EdgeError::BadRequest(msg)
                if msg.contains(&MAX_PRINT_QUANTITY.to_string())),
            "unexpected error: {err:?}"
        );
    }

    // A rejected request must not consume its idempotency key.
    for request in [template(1), pre_rendered(1)] {
        let retry = fix
            .pipeline
            .dispatch(request)
            .await
            .expect("same key with a valid quantity");
        assert!(!retry.deduplicated);
    }
    assert_eq!(fix.printer.printed_labels().await.len(), 2);

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}

#[tokio::test]
async fn dispatch_rejects_copies_that_exceed_the_job_memory_budget() {
    let clock = Arc::new(SystemClock);
    let fix = PipelineFixture::new("pool-mem", "commit-sku-v1", plain_ir_json(), clock, None).await;

    let template = |key, variables| {
        template_request(
            "pool-mem",
            key,
            "commit-sku-v1",
            variables,
            MAX_PRINT_QUANTITY,
            "REST",
            "apikey:mem",
        )
    };
    // Each job respects the quantity limit but needs gigabytes of copies.
    let one_mib = 1024 * 1024;
    let requests = [
        pre_rendered_request(
            "pool-mem",
            "mem-raw",
            vec![b'A'; one_mib],
            MAX_PRINT_QUANTITY,
        ),
        template(
            "mem-text",
            serde_json::json!({ "sku": "A".repeat(one_mib) }),
        ),
        // 16 KiB of JSON text, but every element is a full `Value` once parsed.
        template(
            "mem-array",
            serde_json::json!({ "sku": "A", "extra": vec![0_u8; 8 * 1024] }),
        ),
    ];
    for request in requests {
        let err = fix
            .pipeline
            .dispatch(request)
            .await
            .expect_err("copies above the memory budget");
        assert!(
            matches!(&err, EdgeError::BadRequest(msg) if msg.contains("MiB")),
            "unexpected error: {err:?}"
        );
    }
    assert_eq!(fix.printer.printed_labels().await, Vec::<Vec<u8>>::new());

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}

/// An RFID template whose TSPL2 output is several MiB per label.
///
/// TSPL2 sends each text layer as a bitmap of its whole box, whatever its text.
fn large_bitmap_rfid_ir_json() -> Vec<u8> {
    let layers: Vec<_> = (0..8)
        .map(|idx| {
            serde_json::json!({
                "type": "rich_text",
                "layer_id": format!("epc-{idx}"),
                "x_um": 0,
                "y_um": 0,
                "width_um": 200_000,
                "height_um": 300_000,
                "rotation": 0,
                "text_expr": "epc",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc98",
        "canvas": {
            "width_um": 200_000,
            "height_um": 300_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "epc": { "type": "string", "max_length": 24 }
        },
        "layers": layers,
        "rfid": {
            "scheme": "raw_hex",
            "serial_expr": "epc",
            "verify_after_write": false,
            "void_pattern_on_fail": true,
            "filter_value": 0
        }
    }))
    .expect("serialize large bitmap IR")
}

#[tokio::test]
async fn dispatch_rejects_compiled_rfid_labels_that_exceed_the_job_memory_budget() {
    let clock = Arc::new(SystemClock);
    let ir = large_bitmap_rfid_ir_json();
    let fix = PipelineFixture::new("pool-rfid-mem", "commit-large-v1", ir, clock, None).await;

    // TSPL2 cannot read a tag back, so all its labels are compiled before the burst.
    let request = PrintRequest {
        format: PayloadFormat::Tspl2,
        ..template_request(
            "pool-rfid-mem",
            "rfid-mem",
            "commit-large-v1",
            serde_json::json!({ "epc": "3074257BF7194E4000001A85" }),
            200,
            "REST",
            "apikey:mem",
        )
    };
    let err = fix
        .pipeline
        .dispatch(request)
        .await
        .expect_err("compiled RFID labels above the memory budget");
    assert!(
        matches!(&err, EdgeError::BadRequest(msg) if msg.contains("MiB")),
        "unexpected error: {err:?}"
    );
    assert_eq!(fix.printer.printed_labels().await, Vec::<Vec<u8>>::new());

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}

#[tokio::test]
async fn dispatch_pre_rendered_payload_parity_bypasses_ir_and_rfid() {
    let clock = Arc::new(SystemClock);
    let fix = PipelineFixture::new(
        "pool-raw",
        "commit-rfid-v1",
        sscc96_rfid_ir_json(),
        clock,
        None,
    )
    .await;

    let raw_bytes = b"^XA^FO10,10^FDEXACT-PRERENDERED-PAYLOAD^FS^XZ".to_vec();
    let resp = fix
        .pipeline
        .dispatch(PrintRequest {
            pool_id: "pool-raw".to_owned(),
            idempotency_key: "pipe-raw-001".to_owned(),
            input: PrintInput::PreRendered {
                payload: raw_bytes.clone(),
                template_commit_id: Some("commit-rfid-v1".to_owned()),
                variables: serde_json::json!({ "order": "PO-42" }),
                quantity: 2,
            },
            format: PayloadFormat::Zpl2,
            height_um: DEFAULT_LABEL_HEIGHT_UM,
            gap_um: DEFAULT_LABEL_GAP_UM,
            source: "ERP".to_owned(),
            actor_id: "erp:sap:p1".to_owned(),
            audit: PrintAuditMetadata::default(),
            fingerprint_tag: None,
        })
        .await
        .expect("dispatch pre-rendered");

    assert_eq!(resp.total_labels, 2);
    assert_eq!(resp.void_count, 0);
    let received = fix.printer.printed_labels().await;
    assert_eq!(received.len(), 2);
    assert_eq!(received[0], raw_bytes);
    assert_eq!(received[1], raw_bytes);

    let frames = fix.store.list_flight_frames().expect("flight frames");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].payload, raw_bytes);
    assert!(fix.store.verify_ledger(None).expect("verify").total_entries >= 1);

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}

async fn trigger_detached_rfid_decision(fix: &PipelineFixture) -> RfidPendingDecision {
    let printer_addr = fix.printer.tcp_addr();
    let mut stream = TcpStream::connect(printer_addr).await.expect("connect oob");
    stream
        .write_all(OUT_OF_BAND_RFID_LABEL.as_bytes())
        .await
        .expect("write oob");
    stream.shutdown().await.expect("shutdown oob");
    fix.printer
        .schedule_fault_at_label(3, FaultKind::ReadBackLost)
        .await;

    let mut events = fix.pipeline.subscribe_events();
    let pipe_clone = fix.pipeline.clone();
    let dispatch_task = tokio::spawn(async move {
        pipe_clone
            .dispatch(template_request(
                "pool-rfid",
                "rfid-job-2",
                "commit-pallet-v1",
                serde_json::json!({}),
                2,
                "REST",
                "apikey:line-rfid",
            ))
            .await
    });

    let pending = loop {
        let evt = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("reconciliation event within timeout")
            .expect("event channel open");
        if let EdgeEvent::RfidReconciliationRequired(pending) = evt {
            break pending;
        }
    };
    assert_eq!(pending.sequence, 0);

    // Detach live waiter (simulating restart).
    fix.pipeline.detach_live_rfid_waiters();
    let detached_err = tokio::time::timeout(Duration::from_secs(5), dispatch_task)
        .await
        .expect("detached dispatch returns promptly")
        .expect("task join")
        .expect_err("detached dispatch must return ServiceUnavailable");
    assert!(matches!(detached_err, EdgeError::ServiceUnavailable(_)));
    pending
}

#[tokio::test]
async fn rfid_planning_and_detached_decision_resumption_in_process() {
    let clock = Arc::new(SystemClock);
    let fix = PipelineFixture::new(
        "pool-rfid",
        "commit-pallet-v1",
        sscc96_rfid_ir_json(),
        clock.clone(),
        Some(0x4242_1234),
    )
    .await;

    let job1 = fix
        .pipeline
        .dispatch(template_request(
            "pool-rfid",
            "rfid-job-1",
            "commit-pallet-v1",
            serde_json::json!({}),
            2,
            "REST",
            "apikey:line-rfid",
        ))
        .await
        .expect("baseline RFID job");
    assert_eq!(job1.total_labels, 2);

    let pending = trigger_detached_rfid_decision(&fix).await;
    let db_path = fix.db_path.clone();
    drop(fix.pipeline);
    let _ = fix.store.shutdown();

    let reopened_store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        signing_key(),
        clock.clone(),
    )
    .expect("reopen store");
    let restarted = EdgePrintPipeline::new(
        reopened_store.clone(),
        clock,
        EdgePrintPipelineConfig::default(),
    )
    .expect("restarted pipeline");

    let hydrated = restarted.pending_rfid_decisions();
    assert_eq!(hydrated.len(), 1);
    assert_eq!(hydrated[0].decision_id, pending.decision_id);

    restarted
        .resolve_rfid_decision(
            &pending.decision_id,
            RfidDecision::Confirm,
            "operator:alice",
        )
        .await
        .expect("resolve detached RFID decision");
    assert_eq!(
        restarted.pending_rfid_decisions(),
        [] as [RfidPendingDecision; 0]
    );

    assert!(
        reopened_store
            .verify_ledger(None)
            .expect("verify")
            .total_entries
            >= 2
    );
    let entries = reopened_store
        .read_ledger_entries(1, 100)
        .expect("list ledger");
    assert!(
        entries
            .iter()
            .any(|e| e.event_type == RFID_RECONCILIATION_DECIDED_EVENT_TYPE)
    );
    let completed = entries
        .iter()
        .find(|e| e.event_type == "PRINT_COMPLETED" && e.job_id.as_deref() == Some(&pending.job_id))
        .expect("PRINT_COMPLETED for resumed RFID job");
    let CborValue::Map(map) =
        decode_deterministic_cbor(&completed.payload_cbor).expect("decode cbor")
    else {
        panic!("expected CBOR map");
    };
    let Some(CborValue::Array(tags)) = map.get("rfid") else {
        panic!("expected rfid tags array");
    };
    assert_eq!(tags.len(), 2);

    fix.printer.shutdown().await;
    let _ = reopened_store.shutdown();
}

#[tokio::test]
async fn pre_rendered_non_utf8_binary_payloads_do_not_collide_on_idempotency_hash() {
    let clock = Arc::new(SystemClock);
    let fix = PipelineFixture::new("pool-bin", "commit-bin-v1", plain_ir_json(), clock, None).await;

    // Two distinct binary payloads that only differ in invalid UTF-8 bytes
    // (both would map to the same U+FFFD sequence under String::from_utf8_lossy).
    let payload_a = vec![b'^', b'X', b'A', 0xFF, 0xFE, b'^', b'X', b'Z'];
    let payload_b = vec![b'^', b'X', b'A', 0xFE, 0xFF, b'^', b'X', b'Z'];
    assert_eq!(
        String::from_utf8_lossy(&payload_a),
        String::from_utf8_lossy(&payload_b)
    );

    let req_a = PrintRequest {
        pool_id: "pool-bin".to_owned(),
        idempotency_key: "pipe-bin-001".to_owned(),
        input: PrintInput::PreRendered {
            payload: payload_a,
            template_commit_id: None,
            variables: serde_json::json!({}),
            quantity: 1,
        },
        format: PayloadFormat::Zpl2,
        height_um: DEFAULT_LABEL_HEIGHT_UM,
        gap_um: DEFAULT_LABEL_GAP_UM,
        source: "REST".to_owned(),
        actor_id: "apikey:bin".to_owned(),
        audit: PrintAuditMetadata::default(),
        fingerprint_tag: None,
    };
    let first = fix.pipeline.dispatch(req_a).await.expect("dispatch A");
    assert!(!first.deduplicated);

    // Reusing the same idempotency key with payload_b must conflict rather than deduplicate.
    let req_b_same_key = PrintRequest {
        pool_id: "pool-bin".to_owned(),
        idempotency_key: "pipe-bin-001".to_owned(),
        input: PrintInput::PreRendered {
            payload: payload_b.clone(),
            template_commit_id: None,
            variables: serde_json::json!({}),
            quantity: 1,
        },
        format: PayloadFormat::Zpl2,
        height_um: DEFAULT_LABEL_HEIGHT_UM,
        gap_um: DEFAULT_LABEL_GAP_UM,
        source: "REST".to_owned(),
        actor_id: "apikey:bin".to_owned(),
        audit: PrintAuditMetadata::default(),
        fingerprint_tag: None,
    };
    assert!(matches!(
        fix.pipeline.dispatch(req_b_same_key).await,
        Err(EdgeError::Conflict(_))
    ));

    // Using a distinct key dispatches payload_b as its own job.
    let req_b_new_key = PrintRequest {
        pool_id: "pool-bin".to_owned(),
        idempotency_key: "pipe-bin-002".to_owned(),
        input: PrintInput::PreRendered {
            payload: payload_b,
            template_commit_id: None,
            variables: serde_json::json!({}),
            quantity: 1,
        },
        format: PayloadFormat::Zpl2,
        height_um: DEFAULT_LABEL_HEIGHT_UM,
        gap_um: DEFAULT_LABEL_GAP_UM,
        source: "REST".to_owned(),
        actor_id: "apikey:bin".to_owned(),
        audit: PrintAuditMetadata::default(),
        fingerprint_tag: None,
    };
    let second = fix
        .pipeline
        .dispatch(req_b_new_key)
        .await
        .expect("dispatch B");
    assert!(!second.deduplicated);
    assert_ne!(first.job_id, second.job_id);

    fix.printer.shutdown().await;
    let _ = fix.store.shutdown();
}
