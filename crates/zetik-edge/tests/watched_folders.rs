//! Integration tests for transactional Watched Folders (CSV/XML/TXT) and admin mapping API.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end watched folder integration scenarios"
)]

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId, compute_content_hash};
use zetik_edge::{
    ApiKeyScope, Clock, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, CreateWatchedFolderRuleInput, EdgeServer,
    EdgeServerConfig, EdgeStore, EdgeStoreConfig, FieldMappingConfig, FixedWidthColumn,
    MAX_PRINT_QUANTITY, ManualClock, SamplePreviewRequest, SamplePreviewResult,
    UpdateWatchedFolderRuleInput, WatchedFileFormat, WatchedFolderConfig,
    WatchedFolderErrorSidecar, WatchedFolderHandle, WatchedFolderRuleRecord,
    derive_row_idempotency_key, preview_sample_file,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

fn test_signing_key(seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .expect("derive test signing key")
}

#[test]
fn watched_folder_public_types_are_send_and_sync() {
    assert_send_sync::<WatchedFileFormat>();
    assert_send_sync::<FixedWidthColumn>();
    assert_send_sync::<FieldMappingConfig>();
    assert_send_sync::<CreateWatchedFolderRuleInput>();
    assert_send_sync::<UpdateWatchedFolderRuleInput>();
    assert_send_sync::<WatchedFolderRuleRecord>();
    assert_send_sync::<SamplePreviewRequest>();
    assert_send_sync::<SamplePreviewResult>();
    assert_send_sync::<WatchedFolderErrorSidecar>();
    assert_send_sync::<WatchedFolderConfig>();
    assert_send_sync::<WatchedFolderHandle>();
}

#[test]
fn watched_folder_rule_crud_and_sample_preview_csv_xml_txt() {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let clock = Arc::new(ManualClock::new(1_765_180_000_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), test_signing_key(11), clock)
        .expect("open edge store");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-wf".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Dock Watched".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    let mut mappings = BTreeMap::new();
    mappings.insert("sku".to_owned(), "item_code".to_owned());
    mappings.insert("lot".to_owned(), "batch_no".to_owned());

    let drop_dir = dir.path().join("drop_csv");
    let created = store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: None,
            name: "Sage X3 CSV".to_owned(),
            directory_path: drop_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Csv,
            template_id: "tpl-pallet".to_owned(),
            pool_id: pool.id.clone(),
            field_mapping: FieldMappingConfig {
                mappings: mappings.clone(),
                delimiter: Some(';'),
                has_headers: true,
                xml_record_path: None,
                fixed_widths: Vec::new(),
                quantity_field: Some("qty".to_owned()),
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create watched folder rule");

    assert_eq!(created.name, "Sage X3 CSV");
    assert_eq!(created.file_format, WatchedFileFormat::Csv);
    assert_eq!(created.field_mapping.delimiter, Some(';'));
    assert!(created.enabled);

    let fetched = store
        .get_watched_folder_rule(&created.id)
        .expect("get rule")
        .expect("rule must exist");
    assert_eq!(fetched, created);

    let listed = store.list_watched_folder_rules().expect("list rules");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, created.id);

    let updated = store
        .update_watched_folder_rule(
            &created.id,
            UpdateWatchedFolderRuleInput {
                name: "Sage X3 CSV v2".to_owned(),
                directory_path: drop_dir.to_string_lossy().into_owned(),
                file_format: WatchedFileFormat::Csv,
                template_id: "tpl-pallet-v2".to_owned(),
                pool_id: pool.id,
                field_mapping: FieldMappingConfig {
                    mappings,
                    delimiter: Some(','),
                    has_headers: true,
                    xml_record_path: None,
                    fixed_widths: Vec::new(),
                    quantity_field: None,
                    height_um: Some(120_000),
                    gap_um: Some(3_000),
                    format: None,
                },
                enabled: false,
            },
        )
        .expect("update rule");
    assert_eq!(updated.name, "Sage X3 CSV v2");
    assert_eq!(updated.template_id, "tpl-pallet-v2");
    assert!(!updated.enabled);

    store
        .delete_watched_folder_rule(&created.id)
        .expect("delete rule");
    assert!(
        store
            .get_watched_folder_rule(&created.id)
            .expect("get after delete")
            .is_none()
    );

    // Deterministic row idempotency key uses SHA-512(file_bytes) + row_index.
    let sample_csv = b"item_code;batch_no;qty\nSKU-01;LOT-A;2\nSKU-02;LOT-B;1\n";
    let expected_hash = compute_content_hash(sample_csv).to_string();
    let key_0 = derive_row_idempotency_key(sample_csv, 0);
    let key_1 = derive_row_idempotency_key(sample_csv, 1);
    assert!(key_0.contains(&expected_hash));
    assert!(key_0.ends_with(":0"));
    assert_ne!(key_0, key_1);

    // Preview CSV
    let csv_preview = preview_sample_file(&SamplePreviewRequest {
        file_format: WatchedFileFormat::Csv,
        sample_content: String::from_utf8_lossy(sample_csv).into_owned(),
        delimiter: Some(';'),
        has_headers: true,
        xml_record_path: None,
        fixed_widths: Vec::new(),
    })
    .expect("preview csv");
    assert_eq!(csv_preview.total_rows, 2);
    assert_eq!(
        csv_preview.detected_fields,
        vec!["batch_no", "item_code", "qty"]
    );
    assert_eq!(csv_preview.sample_rows[0]["item_code"], "SKU-01");
    assert_eq!(csv_preview.sample_rows[1]["batch_no"], "LOT-B");

    // Preview XML
    let sample_xml = r#"<orders>
        <order id="1001"><sku>XML-1</sku><customer><name>Acme</name></customer></order>
        <order id="1002"><sku>XML-2</sku><customer><name>Beta</name></customer></order>
    </orders>"#;
    let xml_preview = preview_sample_file(&SamplePreviewRequest {
        file_format: WatchedFileFormat::Xml,
        sample_content: sample_xml.to_owned(),
        delimiter: None,
        has_headers: true,
        xml_record_path: Some("orders/order".to_owned()),
        fixed_widths: Vec::new(),
    })
    .expect("preview xml");
    assert_eq!(xml_preview.total_rows, 2);
    assert_eq!(xml_preview.sample_rows[0]["@id"], "1001");
    assert_eq!(xml_preview.sample_rows[0]["sku"], "XML-1");
    assert_eq!(xml_preview.sample_rows[0]["customer/name"], "Acme");

    // Preview delimited TXT
    let sample_delim_txt = "sku|lot\nTXT-1|L100\nTXT-2|L200\n";
    let txt_delim_preview = preview_sample_file(&SamplePreviewRequest {
        file_format: WatchedFileFormat::Txt,
        sample_content: sample_delim_txt.to_owned(),
        delimiter: Some('|'),
        has_headers: true,
        xml_record_path: None,
        fixed_widths: Vec::new(),
    })
    .expect("preview delimited txt");
    assert_eq!(txt_delim_preview.total_rows, 2);
    assert_eq!(txt_delim_preview.sample_rows[1]["lot"], "L200");

    // Preview fixed-width TXT (AS/400 style)
    let sample_fixed_txt = "SKU001  LOT99  003\nSKU002  LOT88  001\n";
    let txt_fixed_preview = preview_sample_file(&SamplePreviewRequest {
        file_format: WatchedFileFormat::Txt,
        sample_content: sample_fixed_txt.to_owned(),
        delimiter: None,
        has_headers: false,
        xml_record_path: None,
        fixed_widths: vec![
            FixedWidthColumn {
                name: "sku".to_owned(),
                start: 0,
                len: 8,
            },
            FixedWidthColumn {
                name: "lot".to_owned(),
                start: 8,
                len: 7,
            },
            FixedWidthColumn {
                name: "qty".to_owned(),
                start: 15,
                len: 3,
            },
        ],
    })
    .expect("preview fixed txt");
    assert_eq!(txt_fixed_preview.total_rows, 2);
    assert_eq!(txt_fixed_preview.sample_rows[0]["sku"], "SKU001");
    assert_eq!(txt_fixed_preview.sample_rows[0]["lot"], "LOT99");
    assert_eq!(txt_fixed_preview.sample_rows[0]["qty"], "003");
}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

async fn wait_for_path(path: &Path, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for path `{}` to appear", path.display());
}

fn fast_edge_server_config() -> EdgeServerConfig {
    EdgeServerConfig {
        watched_folder: WatchedFolderConfig {
            fallback_scan_interval: Duration::from_millis(50),
            stability_window: Duration::from_millis(40),
        },
        ..EdgeServerConfig::default()
    }
}

#[tokio::test]
async fn watched_folder_ingests_csv_xml_txt_ignores_tmp_and_archives() {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_765_180_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(21),
        Arc::clone(&clock),
    )
    .expect("open edge store");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("sim-wf-ingest")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn virtual printer");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-wf-ingest".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Dock Ingest".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-wf-1".to_owned()),
            pool_id: pool.id.clone(),
            name: "Zebra-WF-01".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let tpl = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-erp".to_owned()),
            tenant_id: "tenant-local".to_owned(),
            slug: "erp-pallet".to_owned(),
            name: "ERP Pallet".to_owned(),
            description: String::new(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("cmt-erp-1".to_owned()),
            template_id: tpl.id.clone(),
            parent_commit_id: None,
            ir_payload: b"ir-v1".to_vec(),
            author_id: "admin".to_owned(),
            commit_message: "initial".to_owned(),
            activate: true,
        })
        .expect("create commit");

    let csv_dir = dir.path().join("wf_csv");
    let xml_dir = dir.path().join("wf_xml");
    let txt_dir = dir.path().join("wf_txt");

    let mut csv_map = BTreeMap::new();
    csv_map.insert("sku".to_owned(), "item_code".to_owned());
    csv_map.insert("lot".to_owned(), "batch_no".to_owned());
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-csv".to_owned()),
            name: "CSV Rule".to_owned(),
            directory_path: csv_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Csv,
            template_id: tpl.id.clone(),
            pool_id: pool.id.clone(),
            field_mapping: FieldMappingConfig {
                mappings: csv_map,
                delimiter: Some(';'),
                has_headers: true,
                xml_record_path: None,
                fixed_widths: Vec::new(),
                quantity_field: Some("qty".to_owned()),
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create csv rule");

    let mut xml_map = BTreeMap::new();
    xml_map.insert("sku".to_owned(), "sku".to_owned());
    xml_map.insert("customer".to_owned(), "customer/name".to_owned());
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-xml".to_owned()),
            name: "XML Rule".to_owned(),
            directory_path: xml_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Xml,
            template_id: tpl.id.clone(),
            pool_id: pool.id.clone(),
            field_mapping: FieldMappingConfig {
                mappings: xml_map,
                delimiter: None,
                has_headers: true,
                xml_record_path: Some("orders/order".to_owned()),
                fixed_widths: Vec::new(),
                quantity_field: None,
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create xml rule");

    let mut txt_map = BTreeMap::new();
    txt_map.insert("sku".to_owned(), "sku".to_owned());
    txt_map.insert("lot".to_owned(), "lot".to_owned());
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-txt".to_owned()),
            name: "Fixed TXT Rule".to_owned(),
            directory_path: txt_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Txt,
            template_id: tpl.id,
            pool_id: pool.id,
            field_mapping: FieldMappingConfig {
                mappings: txt_map,
                delimiter: None,
                has_headers: false,
                xml_record_path: None,
                fixed_widths: vec![
                    FixedWidthColumn {
                        name: "sku".to_owned(),
                        start: 0,
                        len: 8,
                    },
                    FixedWidthColumn {
                        name: "lot".to_owned(),
                        start: 8,
                        len: 6,
                    },
                ],
                quantity_field: None,
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create txt rule");

    let server = EdgeServer::new(store.clone(), clock, fast_edge_server_config())
        .expect("build edge server");
    let handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn server");

    // Wait for lifecycle subdirectories to be provisioned by the watcher.
    wait_for_path(&csv_dir.join("incoming"), Duration::from_secs(3)).await;
    wait_for_path(&xml_dir.join("incoming"), Duration::from_secs(3)).await;
    wait_for_path(&txt_dir.join("incoming"), Duration::from_secs(3)).await;

    // Temporary `.tmp` and `.part` files must be ignored.
    let tmp_file = csv_dir.join("incoming").join("staging.csv.tmp");
    let part_file = csv_dir.join("incoming").join("upload.csv.part");
    fs::write(&tmp_file, "item_code;batch_no;qty\nIGNORED;X;1\n").expect("write tmp");
    fs::write(&part_file, "item_code;batch_no;qty\nIGNORED;Y;1\n").expect("write part");

    // Drop valid CSV (2 + 1 = 3 labels), XML (2 labels), and fixed TXT (2 labels).
    fs::write(
        csv_dir.join("incoming").join("sage.csv"),
        "item_code;batch_no;qty\nSKU-01;LOT-A;2\nSKU-02;LOT-B;1\n",
    )
    .expect("write csv");

    fs::write(
        xml_dir.join("incoming").join("orders.xml"),
        r"<orders>
            <order><sku>XML-01</sku><customer><name>Acme</name></customer></order>
            <order><sku>XML-02</sku><customer><name>Beta</name></customer></order>
        </orders>",
    )
    .expect("write xml");

    fs::write(
        txt_dir.join("incoming").join("as400.txt"),
        "FIX001  L0001 \nFIX002  L0002 \n",
    )
    .expect("write txt");

    wait_for_path(
        &csv_dir.join("archive").join("sage.csv"),
        Duration::from_secs(5),
    )
    .await;
    wait_for_path(
        &xml_dir.join("archive").join("orders.xml"),
        Duration::from_secs(5),
    )
    .await;
    wait_for_path(
        &txt_dir.join("archive").join("as400.txt"),
        Duration::from_secs(5),
    )
    .await;

    // Temporary files must still sit untouched in `incoming/`.
    assert!(tmp_file.exists(), ".tmp file must be ignored");
    assert!(part_file.exists(), ".part file must be ignored");
    assert!(!csv_dir.join("archive").join("staging.csv.tmp").exists());
    assert!(!csv_dir.join("error").join("upload.csv.part").exists());

    // Exact 7 labels received by the virtual printer.
    let received = printer.printed_labels().await;
    assert_eq!(received.len(), 7);
    let combined: String = received
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(combined.contains("SKU-01"));
    assert!(combined.contains("LOT-B"));
    assert!(combined.contains("Acme"));
    assert!(combined.contains("FIX001"));
    assert!(!combined.contains("IGNORED"));

    let ledger_report = store.verify_ledger(None).expect("verify ledger");
    assert!(ledger_report.total_entries >= 6);

    handle.shutdown().await;
    printer.shutdown().await;
}

#[tokio::test]
async fn watched_folder_moves_malformed_and_unmappable_files_to_error_with_sidecar() {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_765_180_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(22),
        Arc::clone(&clock),
    )
    .expect("open edge store");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("sim-wf-err")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn virtual printer");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-wf-err".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Dock Errors".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-wf-err".to_owned()),
            pool_id: pool.id.clone(),
            name: "Zebra-Err-01".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let csv_dir = dir.path().join("err_csv");
    let xml_dir = dir.path().join("err_xml");

    let mut csv_map = BTreeMap::new();
    csv_map.insert("sku".to_owned(), "item_code".to_owned());
    csv_map.insert("lot".to_owned(), "missing_column".to_owned());
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-err-csv".to_owned()),
            name: "Unmappable CSV".to_owned(),
            directory_path: csv_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Csv,
            template_id: "tpl-missing".to_owned(),
            pool_id: pool.id.clone(),
            field_mapping: FieldMappingConfig {
                mappings: csv_map,
                delimiter: Some(','),
                has_headers: true,
                xml_record_path: None,
                fixed_widths: Vec::new(),
                quantity_field: None,
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create csv rule");

    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-err-xml".to_owned()),
            name: "Malformed XML".to_owned(),
            directory_path: xml_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Xml,
            template_id: "tpl-xml".to_owned(),
            pool_id: pool.id.clone(),
            field_mapping: FieldMappingConfig::default(),
            enabled: true,
        })
        .expect("create xml rule");

    let qty_dir = dir.path().join("err_qty");
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-err-qty".to_owned()),
            name: "Excessive quantity".to_owned(),
            directory_path: qty_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Csv,
            template_id: "tpl-missing".to_owned(),
            pool_id: pool.id,
            field_mapping: FieldMappingConfig {
                mappings: BTreeMap::from([("sku".to_owned(), "item_code".to_owned())]),
                delimiter: Some(','),
                has_headers: true,
                xml_record_path: None,
                fixed_widths: Vec::new(),
                quantity_field: Some("qty".to_owned()),
                height_um: None,
                gap_um: None,
                format: None,
            },
            enabled: true,
        })
        .expect("create quantity rule");

    let server =
        EdgeServer::new(store, clock, fast_edge_server_config()).expect("build edge server");
    let handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn server");

    wait_for_path(&csv_dir.join("incoming"), Duration::from_secs(3)).await;
    wait_for_path(&xml_dir.join("incoming"), Duration::from_secs(3)).await;

    let bad_csv = b"item_code,other\nSKU-1,VAL\n";
    let bad_xml = b"<orders><order><sku>BROKEN";
    fs::write(csv_dir.join("incoming").join("bad_map.csv"), bad_csv).expect("write bad csv");
    fs::write(xml_dir.join("incoming").join("broken.xml"), bad_xml).expect("write bad xml");

    let csv_err_file = csv_dir.join("error").join("bad_map.csv");
    let csv_sidecar_path = csv_dir.join("error").join("bad_map.csv.err.json");
    let xml_err_file = xml_dir.join("error").join("broken.xml");
    let xml_sidecar_path = xml_dir.join("error").join("broken.xml.err.json");

    wait_for_path(&csv_sidecar_path, Duration::from_secs(5)).await;
    wait_for_path(&xml_sidecar_path, Duration::from_secs(5)).await;
    assert!(csv_err_file.exists());
    assert!(xml_err_file.exists());

    let csv_sidecar: WatchedFolderErrorSidecar =
        serde_json::from_slice(&fs::read(&csv_sidecar_path).expect("read csv sidecar"))
            .expect("parse csv sidecar");
    assert_eq!(csv_sidecar.rule_id, "rule-err-csv");
    assert_eq!(csv_sidecar.file_name, "bad_map.csv");
    assert_eq!(
        csv_sidecar.file_sha512,
        compute_content_hash(bad_csv).to_string()
    );
    assert_eq!(csv_sidecar.stage, "mapping");
    assert_eq!(csv_sidecar.row_index, Some(0));
    assert_eq!(csv_sidecar.error_code, "MISSING_MAPPED_FIELD");

    let xml_sidecar: WatchedFolderErrorSidecar =
        serde_json::from_slice(&fs::read(&xml_sidecar_path).expect("read xml sidecar"))
            .expect("parse xml sidecar");
    assert_eq!(xml_sidecar.rule_id, "rule-err-xml");
    assert_eq!(xml_sidecar.file_name, "broken.xml");
    assert_eq!(
        xml_sidecar.file_sha512,
        compute_content_hash(bad_xml).to_string()
    );
    assert_eq!(xml_sidecar.stage, "parse");
    assert_eq!(xml_sidecar.error_code, "XML_PARSE_ERROR");

    // The valid first row must not print when a later row asks for too many labels.
    wait_for_path(&qty_dir.join("incoming"), Duration::from_secs(3)).await;
    let bad_qty = format!("item_code,qty\nSKU-1,1\nSKU-2,{}\n", MAX_PRINT_QUANTITY + 1);
    fs::write(qty_dir.join("incoming").join("bad_qty.csv"), bad_qty).expect("write bad quantity");
    let qty_sidecar_path = qty_dir.join("error").join("bad_qty.csv.err.json");
    wait_for_path(&qty_sidecar_path, Duration::from_secs(5)).await;
    let qty_sidecar: WatchedFolderErrorSidecar =
        serde_json::from_slice(&fs::read(&qty_sidecar_path).expect("read quantity sidecar"))
            .expect("parse quantity sidecar");
    assert_eq!(qty_sidecar.stage, "mapping");
    assert_eq!(qty_sidecar.row_index, Some(1));
    assert_eq!(qty_sidecar.error_code, "INVALID_QUANTITY");

    // Zero labels printed from malformed/unmappable files.
    assert_eq!(printer.printed_labels().await.len(), 0);

    handle.shutdown().await;
    printer.shutdown().await;
}

#[tokio::test]
async fn watched_folder_deduplicates_rows_across_restart_and_redrop() {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let drop_dir = dir.path().join("wf_restart");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("sim-wf-dedup")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn virtual printer");

    let csv_bytes = b"sku,lot\nROW-0,L0\nROW-1,L1\nROW-2,L2\n";

    // Run 1: configure pool, printer, rule, and simulate an already-printed row 0
    // (as if daemon crashed mid-file while `orders.csv` was in `processing/`).
    {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_765_180_000_000));
        let store = EdgeStore::open(
            &EdgeStoreConfig::new(&db_path),
            test_signing_key(23),
            Arc::clone(&clock),
        )
        .expect("open store run 1");

        let pool = store
            .create_printer_pool(CreatePrinterPoolInput {
                id: Some("pool-wf-dedup".to_owned()),
                site_id: "site-lyon".to_owned(),
                name: "Dock Dedup".to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 1,
            })
            .expect("create pool");

        store
            .create_printer_endpoint(CreatePrinterEndpointInput {
                id: Some("prn-wf-dedup".to_owned()),
                pool_id: pool.id.clone(),
                name: "Zebra-Dedup-01".to_owned(),
                host: "127.0.0.1".to_owned(),
                port: printer.tcp_addr().port(),
                protocol: "ZPL".to_owned(),
                role: PoolRole::Primary,
                dpi: 203,
                head_max_um: 50_000_000_000,
            })
            .expect("create printer");

        let mut map = BTreeMap::new();
        map.insert("sku".to_owned(), "sku".to_owned());
        map.insert("lot".to_owned(), "lot".to_owned());
        store
            .create_watched_folder_rule(CreateWatchedFolderRuleInput {
                id: Some("rule-dedup".to_owned()),
                name: "Dedup CSV".to_owned(),
                directory_path: drop_dir.to_string_lossy().into_owned(),
                file_format: WatchedFileFormat::Csv,
                template_id: "tpl-dedup".to_owned(),
                pool_id: pool.id,
                field_mapping: FieldMappingConfig {
                    mappings: map,
                    delimiter: Some(','),
                    has_headers: true,
                    xml_record_path: None,
                    fixed_widths: Vec::new(),
                    quantity_field: None,
                    height_um: None,
                    gap_um: None,
                    format: None,
                },
                enabled: true,
            })
            .expect("create dedup rule");

        // Run 1 processes the full 3-row file cleanly.
        let server =
            EdgeServer::new(store, clock, fast_edge_server_config()).expect("build server run 1");
        let handle = server
            .spawn(loopback_ephemeral())
            .await
            .expect("spawn run 1");

        wait_for_path(&drop_dir.join("incoming"), Duration::from_secs(3)).await;
        fs::write(drop_dir.join("incoming").join("orders.csv"), csv_bytes).expect("drop file");
        wait_for_path(
            &drop_dir.join("archive").join("orders.csv"),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(printer.printed_labels().await.len(), 3);

        handle.shutdown().await;
    }

    // Run 2 (daemon restart on same SQLite DB):
    // 1) Simulate orphaned file in `processing/` after a crash.
    // 2) Re-drop the exact same file into `incoming/`.
    {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_765_180_010_000));
        let store = EdgeStore::open(
            &EdgeStoreConfig::new(&db_path),
            test_signing_key(23),
            Arc::clone(&clock),
        )
        .expect("open store run 2");

        fs::write(
            drop_dir.join("processing").join("orders_orphan.csv"),
            csv_bytes,
        )
        .expect("write orphan processing file");

        let server = EdgeServer::new(store.clone(), clock, fast_edge_server_config())
            .expect("build server run 2");
        let handle = server
            .spawn(loopback_ephemeral())
            .await
            .expect("spawn run 2");

        wait_for_path(
            &drop_dir.join("archive").join("orders_orphan.csv"),
            Duration::from_secs(5),
        )
        .await;

        // Re-drop identical file into `incoming/`.
        fs::write(
            drop_dir.join("incoming").join("orders_redrop.csv"),
            csv_bytes,
        )
        .expect("redrop file");
        wait_for_path(
            &drop_dir.join("archive").join("orders_redrop.csv"),
            Duration::from_secs(5),
        )
        .await;

        // Zero duplicate labels printed across restart + orphan recovery + re-drop!
        assert_eq!(printer.printed_labels().await.len(), 3);

        let report = store
            .verify_ledger(None)
            .expect("verify ledger after restart");
        assert!(report.total_entries >= 3);

        handle.shutdown().await;
    }

    printer.shutdown().await;
}

struct HttpResponse {
    status: u16,
    body: String,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|err| panic!("invalid JSON body `{}`: {err}", self.body))
    }
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer_token: Option<&str>,
    body: Option<&Value>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect loopback");
    let body_bytes = body.map_or_else(Vec::new, |v| {
        serde_json::to_vec(v).expect("serialize request body")
    });

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer_token {
        req.push_str("Authorization: Bearer ");
        req.push_str(tok);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP headers");
    if !body_bytes.is_empty() {
        stream
            .write_all(&body_bytes)
            .await
            .expect("write HTTP body");
    }
    stream.flush().await.expect("flush HTTP request");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read HTTP resp");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .expect("valid HTTP response with header separator");
    let status = head
        .lines()
        .next()
        .expect("status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status code");
    HttpResponse {
        status,
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn watched_folder_admin_rest_api_crud_scope_and_preview() {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_765_180_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(24),
        Arc::clone(&clock),
    )
    .expect("open store");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("sim-wf-rest")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-wf-rest".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Dock REST".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-wf-rest".to_owned()),
            pool_id: pool.id.clone(),
            name: "Zebra-REST-01".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let print_key = store
        .create_api_key("erp-print", ApiKeyScope::Print, None, "bootstrap")
        .expect("print key");
    let supervise_key = store
        .create_api_key("cockpit-sup", ApiKeyScope::Supervise, None, "bootstrap")
        .expect("supervise key");
    let admin_key = store
        .create_api_key("ops-admin", ApiKeyScope::Admin, None, "bootstrap")
        .expect("admin key");

    let server = EdgeServer::new(store, clock, fast_edge_server_config()).expect("build server");
    let handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn server");
    let addr = handle.local_addr();

    // Non-admin scopes must be rejected with 403 Forbidden.
    for tok in [&print_key.api_key, &supervise_key.api_key] {
        let list_resp = http_request(addr, "GET", "/api/v1/watched-folders", Some(tok), None).await;
        assert_eq!(list_resp.status, 403);
        let preview_resp = http_request(
            addr,
            "POST",
            "/api/v1/watched-folders/preview",
            Some(tok),
            Some(&json!({
                "file_format": "CSV",
                "sample_content": "a,b\n1,2\n"
            })),
        )
        .await;
        assert_eq!(preview_resp.status, 403);
    }

    // Admin can preview-parse a sample CSV file for the Screen 4 visual mapper.
    let preview_resp = http_request(
        addr,
        "POST",
        "/api/v1/watched-folders/preview",
        Some(&admin_key.api_key),
        Some(&json!({
            "file_format": "CSV",
            "delimiter": ";",
            "has_headers": true,
            "sample_content": "item_code;batch_no\nSKU-9;LOT-9\nSKU-10;LOT-10\n"
        })),
    )
    .await;
    assert_eq!(preview_resp.status, 200);
    let preview_json = preview_resp.json();
    assert_eq!(preview_json["total_rows"], 2);
    assert_eq!(
        preview_json["detected_fields"],
        json!(["batch_no", "item_code"])
    );
    assert_eq!(preview_json["sample_rows"][0]["item_code"], "SKU-9");

    // Admin creates a new Watched Folder rule dynamically via REST API.
    let drop_dir = dir.path().join("rest_drop");
    let create_resp = http_request(
        addr,
        "POST",
        "/api/v1/watched-folders",
        Some(&admin_key.api_key),
        Some(&json!({
            "name": "Dynamic REST Rule",
            "directory_path": drop_dir.to_string_lossy(),
            "file_format": "CSV",
            "template_id": "tpl-dynamic",
            "pool_id": pool.id,
            "field_mapping": {
                "mappings": {
                    "sku": "item_code",
                    "lot": "batch_no"
                },
                "delimiter": ";",
                "has_headers": true
            },
            "enabled": true
        })),
    )
    .await;
    assert_eq!(create_resp.status, 201);
    let created = create_resp.json();
    let rule_id = created["id"].as_str().expect("rule id").to_owned();
    assert_eq!(created["name"], "Dynamic REST Rule");

    // Watcher reloads immediately and ingests a file dropped into the new folder.
    wait_for_path(&drop_dir.join("incoming"), Duration::from_secs(3)).await;
    fs::write(
        drop_dir.join("incoming").join("live.csv"),
        "item_code;batch_no\nLIVE-1;L-LIVE\n",
    )
    .expect("drop live csv");
    wait_for_path(
        &drop_dir.join("archive").join("live.csv"),
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(printer.printed_labels().await.len(), 1);

    // List & Get
    let list_resp = http_request(
        addr,
        "GET",
        "/api/v1/watched-folders",
        Some(&admin_key.api_key),
        None,
    )
    .await;
    assert_eq!(list_resp.status, 200);
    assert_eq!(list_resp.json().as_array().expect("array").len(), 1);

    let get_resp = http_request(
        addr,
        "GET",
        &format!("/api/v1/watched-folders/{rule_id}"),
        Some(&admin_key.api_key),
        None,
    )
    .await;
    assert_eq!(get_resp.status, 200);
    assert_eq!(get_resp.json()["id"], rule_id);

    // Update
    let update_resp = http_request(
        addr,
        "PUT",
        &format!("/api/v1/watched-folders/{rule_id}"),
        Some(&admin_key.api_key),
        Some(&json!({
            "name": "Dynamic REST Rule Updated",
            "directory_path": drop_dir.to_string_lossy(),
            "file_format": "CSV",
            "template_id": "tpl-dynamic-v2",
            "pool_id": pool.id,
            "field_mapping": {
                "mappings": {
                    "sku": "item_code"
                },
                "delimiter": ",",
                "has_headers": true
            },
            "enabled": false
        })),
    )
    .await;
    assert_eq!(update_resp.status, 200);
    assert_eq!(update_resp.json()["name"], "Dynamic REST Rule Updated");
    assert_eq!(update_resp.json()["enabled"], false);

    // Delete
    let delete_resp = http_request(
        addr,
        "DELETE",
        &format!("/api/v1/watched-folders/{rule_id}"),
        Some(&admin_key.api_key),
        None,
    )
    .await;
    assert_eq!(delete_resp.status, 204);

    let missing_resp = http_request(
        addr,
        "GET",
        &format!("/api/v1/watched-folders/{rule_id}"),
        Some(&admin_key.api_key),
        None,
    )
    .await;
    assert_eq!(missing_resp.status, 404);

    handle.shutdown().await;
    printer.shutdown().await;
}
