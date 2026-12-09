//! Batch import of legacy streams: folder and HTTP API, and its Pro edition gate.
//!
//! Single import must work in the Community edition; batch import must be refused
//! below Pro with the required edition named.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CommunityEntitlementProvider, EdgeCapability, EdgeError, EdgeServer,
    EdgeServerConfig, EdgeServerHandle, EdgeStore, EdgeStoreConfig, EntitlementProvider,
    LegacyBatchFailure, LegacyBatchGroupOutcome, LegacyBatchImportOutcome,
    LegacyBatchImportRequest, ManualClock, import_legacy_folder,
};
use zetik_migrate::{Equivalence, FieldRole};

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// License policy of a Pro edge: the Community capabilities and batch import.
#[derive(Debug)]
struct ProEntitlement;

impl EntitlementProvider for ProEntitlement {
    fn is_enabled(&self, capability: EdgeCapability) -> bool {
        capability == EdgeCapability::BatchImport
            || CommunityEntitlementProvider.is_enabled(capability)
    }

    fn edition_label(&self) -> &'static str {
        "pro"
    }
}

/// A carton label: a fixed title, a name and a barcode.
fn carton(name: &str, code: &str) -> String {
    format!(
        "^XA^PW400^LL240^FO20,10^A0N,30,30^FDCARTON^FS^FO20,50^A0N,30,30^FD{name}^FS\
         ^FO20,100^BY2^BCN,60,N,N,N^FD{code}^FS^XZ"
    )
}

/// A label with another structure: a single box.
const BOX: &str = "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ";

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).expect("output file exists");
    serde_json::from_str(&text).expect("output file is JSON")
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_batch_import_types_are_send_and_sync() {
    assert_send_sync::<LegacyBatchImportRequest>();
    assert_send_sync::<LegacyBatchImportOutcome>();
    assert_send_sync::<LegacyBatchGroupOutcome>();
    assert_send_sync::<LegacyBatchFailure>();
}

#[test]
fn batch_import_capability_needs_the_pro_edition() {
    assert_eq!(EdgeCapability::BatchImport.required_edition(), "Pro");
    assert!(!CommunityEntitlementProvider.is_enabled(EdgeCapability::BatchImport));
}

#[test]
fn folder_batch_writes_one_template_per_label_structure_and_a_verdict_per_stream() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("a.zpl"), carton("John", "Ab12")).expect("write");
    fs::write(dir.path().join("b.zpl"), carton("Mary", "Ab12")).expect("write");
    fs::write(dir.path().join("c.prn"), BOX).expect("write");
    fs::write(dir.path().join("d.prn"), "not a label").expect("write");
    fs::write(dir.path().join("notes.txt"), "ignored").expect("write");

    let outcome = import_legacy_folder(&LegacyBatchImportRequest::new(dir.path()), &ProEntitlement)
        .expect("batch import succeeds");

    let out = dir.path().join("zetik-import");
    assert_eq!(outcome.output_dir, out);
    assert_eq!(outcome.sources.len(), 4);
    assert_eq!(outcome.groups.len(), 2);

    let cartons = &outcome.groups[0];
    assert_eq!(cartons.ir_path, out.join("structure-001.ir.json"));
    assert_eq!(
        cartons.files,
        [dir.path().join("a.zpl"), dir.path().join("b.zpl")]
    );
    let roles: Vec<FieldRole> = cartons.report.fields.iter().map(|f| f.role).collect();
    assert_eq!(
        roles,
        [FieldRole::Static, FieldRole::Variable, FieldRole::Static]
    );
    assert!(!cartons.report.variable_kinds_inferred);
    for stream in &cartons.report.streams {
        let verdict = stream.report.verdict.as_ref().expect("verdict");
        assert_eq!(verdict.outcome, Equivalence::Equivalent);
    }

    let template = read_json(&cartons.ir_path);
    assert_eq!(template["variables"]["field_2"]["type"], "string");
    assert!(template["variables"].get("field_1").is_none());

    let group_report = read_json(&cartons.report_path);
    assert_eq!(group_report["ir_document"], "structure-001.ir.json");
    assert_eq!(group_report["sources"][1]["file"], "b.zpl");
    assert_eq!(group_report["variable_kinds_inferred"], false);
    assert_eq!(group_report["fields"][0]["role"], "static");
    assert_eq!(group_report["streams"].as_array().map(Vec::len), Some(2));
    let notes = group_report["notes"].to_string();
    assert!(notes.contains("Fields 1, 3 never changed"), "{notes}");
    assert!(notes.contains("kinds are not inferred"), "{notes}");

    assert_eq!(outcome.groups[1].files, [dir.path().join("c.prn")]);
    assert!(out.join("structure-002.ir.json").is_file());

    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.failures[0].file, dir.path().join("d.prn"));
    let batch_report = read_json(&outcome.report_path);
    assert_eq!(batch_report["groups"][0]["streams"], json!([0, 1]));
    assert_eq!(batch_report["groups"][1]["streams"], json!([2]));
    assert_eq!(batch_report["failures"][0]["file"], "d.prn");
}

#[test]
fn folder_batch_is_refused_below_pro_and_writes_nothing() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("a.zpl"), carton("John", "Ab12")).expect("write");

    let err = import_legacy_folder(
        &LegacyBatchImportRequest::new(dir.path()),
        &CommunityEntitlementProvider,
    )
    .expect_err("Community has no batch import");

    assert!(matches!(&err, EdgeError::Forbidden(message) if message.contains("Pro")));
    assert!(!dir.path().join("zetik-import").exists());
}

#[test]
fn folder_batch_refuses_an_empty_folder_and_an_unknown_density() {
    let dir = tempdir().expect("temp dir");
    let empty = import_legacy_folder(&LegacyBatchImportRequest::new(dir.path()), &ProEntitlement);
    assert!(matches!(empty, Err(EdgeError::BadRequest(_))));

    fs::write(dir.path().join("a.zpl"), BOX).expect("write");
    let density = import_legacy_folder(
        &LegacyBatchImportRequest::new(dir.path()).with_dpi(204),
        &ProEntitlement,
    );
    assert!(matches!(density, Err(EdgeError::BadRequest(_))));
}

#[test]
fn folder_batch_refuses_a_folder_over_the_total_size_limit_before_reading_it() {
    let dir = tempdir().expect("temp dir");
    // 17 sparse files of 4 MiB each: every file is within the per-file limit, the
    // folder is 4 MiB over the 64 MiB total.
    for index in 0..17 {
        fs::File::create(dir.path().join(format!("label-{index:02}.zpl")))
            .and_then(|file| file.set_len(4 * 1024 * 1024))
            .expect("create stream file");
    }

    let err = import_legacy_folder(&LegacyBatchImportRequest::new(dir.path()), &ProEntitlement)
        .expect_err("folder too large");

    assert!(
        matches!(&err, EdgeError::BadRequest(message) if message.contains("67108864 bytes")),
        "{err}"
    );
    assert!(!dir.path().join("zetik-import").exists());
}

#[test]
fn cli_import_batch_names_the_pro_edition_while_single_import_works() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("a.zpl"), carton("John", "Ab12")).expect("write");

    let batch = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import-batch")
        .arg(dir.path())
        .output()
        .expect("run zetik-edge");
    assert!(!batch.status.success());
    let stderr = String::from_utf8_lossy(&batch.stderr);
    assert!(stderr.contains("Pro edition"), "{stderr}");

    let single = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(dir.path().join("a.zpl"))
        .output()
        .expect("run zetik-edge");
    assert!(single.status.success());
}

struct Rig {
    handle: EdgeServerHandle,
    auth: String,
    _dir: tempfile::TempDir,
}

async fn rig(pro: bool) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[101_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("migrate-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig::default();
    if pro {
        config.entitlement = Arc::new(ProEntitlement);
    }
    let server = EdgeServer::new(store, clock, config).expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn edge");
    Rig {
        handle,
        auth: format!("Bearer {}", admin.api_key),
        _dir: dir,
    }
}

async fn post(rig: &Rig, path: &str, auth: &str, body: &Value) -> (u16, Value) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(rig.handle.local_addr())
        .await
        .expect("connect edge");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    let json = serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_owned()));
    (status, json)
}

fn batch_body() -> Value {
    json!({
        "streams": [
            { "name": "a.zpl", "text": carton("John", "Ab12") },
            { "name": "b.zpl", "text": carton("Mary", "Ab12") },
            // "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ" in Base64url.
            { "base64url": "XlhBXlBXNDAwXkxMMjQwXkZPNSw0XkdCMTAsNiwzXkZTXlha" },
            { "name": "junk", "text": "not a label" },
        ],
    })
}

#[tokio::test]
async fn http_single_import_works_in_the_community_edition() {
    let rig = rig(false).await;
    let body = json!({ "stream": { "name": "carton.zpl", "text": carton("John", "Ab12") } });

    let (status, response) = post(&rig, "/api/v1/migrate/import", &rig.auth, &body).await;

    assert_eq!(status, 200, "{response}");
    assert_eq!(response["name"], "carton.zpl");
    assert_eq!(response["language"], "zpl");
    assert_eq!(response["report"]["verdict"]["outcome"], "equivalent");
    assert!(response["document"]["layers"].is_array());
    assert_eq!(response["assets"], json!([]));
}

#[tokio::test]
async fn http_batch_import_is_refused_below_pro_with_the_edition_named() {
    let rig = rig(false).await;

    let (status, response) = post(
        &rig,
        "/api/v1/migrate/import/batch",
        &rig.auth,
        &batch_body(),
    )
    .await;

    assert_eq!(status, 403, "{response}");
    let text = response.to_string();
    assert!(text.contains("Pro edition"), "{text}");
    assert!(text.contains("community"), "{text}");
}

#[tokio::test]
async fn http_batch_import_groups_streams_by_label_structure_in_the_pro_edition() {
    let rig = rig(true).await;

    let (status, response) = post(
        &rig,
        "/api/v1/migrate/import/batch",
        &rig.auth,
        &batch_body(),
    )
    .await;

    assert_eq!(status, 200, "{response}");
    let groups = response["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 2);
    let cartons = &groups[0];
    assert_eq!(cartons["structure"], 1);
    assert_eq!(
        cartons["document"]["variables"]["field_2"]["type"],
        "string"
    );
    assert_eq!(cartons["report"]["fields"][1]["role"], "variable");
    assert_eq!(cartons["report"]["fields"][2]["role"], "static");
    assert_eq!(cartons["report"]["variable_kinds_inferred"], false);
    let streams = cartons["report"]["streams"].as_array().expect("streams");
    assert_eq!(streams.len(), 2);
    assert_eq!(streams[1]["stream"], 1);
    assert_eq!(streams[1]["report"]["verdict"]["outcome"], "equivalent");
    assert_eq!(streams[1]["report"]["variables"][0]["sample"], "Mary");
    assert_eq!(groups[1]["report"]["streams"][0]["stream"], 2);

    assert_eq!(response["streams"][2]["name"], "stream-3");
    assert_eq!(response["streams"][2]["language"], "zpl");
    assert_eq!(response["failures"][0]["stream"], 3);
    assert_eq!(response["failures"][0]["name"], "junk");
}

#[tokio::test]
async fn http_import_needs_an_admin_key() {
    let rig = rig(true).await;
    let body = json!({ "stream": { "text": BOX } });

    let (status, _) = post(&rig, "/api/v1/migrate/import", "Bearer wrong", &body).await;

    assert_eq!(status, 401);
}

#[tokio::test]
async fn http_import_refuses_invalid_input() {
    let rig = rig(true).await;
    let cases = [
        json!({ "stream": { "text": BOX }, "dpi": 204 }),
        json!({ "stream": { "text": BOX, "base64url": "XlhB" } }),
        json!({ "stream": {} }),
        json!({ "stream": { "text": "" } }),
        json!({ "stream": { "base64url": "***" } }),
        json!({ "stream": { "name": "a\u{0}b", "text": BOX } }),
        json!({ "stream": { "name": "x".repeat(256), "text": BOX } }),
        json!({ "stream": { "text": "not a label" } }),
    ];
    for body in cases {
        let (status, response) = post(&rig, "/api/v1/migrate/import", &rig.auth, &body).await;
        assert_eq!(status, 400, "{body} gave {response}");
    }

    let empty = json!({ "streams": [] });
    let (status, _) = post(&rig, "/api/v1/migrate/import/batch", &rig.auth, &empty).await;
    assert_eq!(status, 400);

    let many: Vec<Value> = (0..257).map(|_| json!({ "text": BOX })).collect();
    let (status, _) = post(
        &rig,
        "/api/v1/migrate/import/batch",
        &rig.auth,
        &json!({ "streams": many }),
    )
    .await;
    assert_eq!(status, 400);
}
