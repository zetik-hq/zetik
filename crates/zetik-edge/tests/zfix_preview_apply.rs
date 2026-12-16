//! HTTP preview and atomic apply of Cold Root signed `.zfix` patches (issue #146).
//!
//! Every socket is on loopback and every timestamp comes from a manual clock.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_assist::seal_zfix;
use zetik_assist::zfix::{
    DraftImport, MqttTuning, PoolFailoverTuning, PrinterEndpointTuning, WatchedFolderTuning,
    ZfixOperation, ZfixPatch, ZfixTarget,
};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, CreateWatchedFolderRuleInput, EdgeCapability,
    EdgeError, EdgeServer, EdgeServerConfig, EdgeServerHandle, EdgeStore, EdgeStoreConfig,
    EntitlementProvider, FieldMappingConfig, IdempotencyReservation, LedgerEventInput,
    LifecycleState, ManualClock, ReplicatedLedgerReceipt, ReplicatedWriteFuture,
    ReplicatedWritePort, ReservePrintJobInput, SUPPORT_ASSIST_ACTION_EVENT_TYPE,
    SsccAllocateRequest, SsccAllocateResponse, UpsertMqttConfigInput, WatchedFileFormat,
    ZFIX_APPLY_ACTION, ZfixApplyReport, ZfixChange, ZfixImportedCommit, decode_deterministic_cbor,
};
use zetik_spool::PoolRole;

/// 2026-12-09T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_774_400_000;
const NODE_ID: &str = "edge-line-3";
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const PREVIEW: &str = "/api/v1/airgap/zfix/preview";
const APPLY: &str = "/api/v1/airgap/zfix/apply";
/// Preview tokens the edge holds at once, as documented on the routes.
const MAX_PENDING_TOKENS: usize = 16;

#[derive(Debug)]
struct EnterpriseEntitlement;

impl EntitlementProvider for EnterpriseEntitlement {
    fn is_enabled(&self, _capability: EdgeCapability) -> bool {
        true
    }

    fn edition_label(&self) -> &'static str {
        "enterprise"
    }
}

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root key")
    })
}

struct Rig {
    store: EdgeStore,
    clock: Arc<ManualClock>,
    handle: EdgeServerHandle,
    auth: String,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }
}

/// Replicated write port standing in for an HA Cluster voter; `.zfix` must never reach it.
#[derive(Debug)]
struct HaVoterPort;

impl ReplicatedWritePort for HaVoterPort {
    fn reserve_print_job(
        &self,
        _input: ReservePrintJobInput,
    ) -> ReplicatedWriteFuture<'_, IdempotencyReservation> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }

    fn complete_print_job<'a>(
        &'a self,
        _idempotency_key: &'a str,
        _printer_endpoint_id: Option<&'a str>,
        _printed_count: u32,
    ) -> ReplicatedWriteFuture<'a, ()> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }

    fn fail_print_job<'a>(
        &'a self,
        _idempotency_key: &'a str,
        _error_message: &'a str,
    ) -> ReplicatedWriteFuture<'a, ()> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }

    fn append_ledger_event(
        &self,
        _input: LedgerEventInput,
        _job_idempotency_key: Option<String>,
    ) -> ReplicatedWriteFuture<'_, ReplicatedLedgerReceipt> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }

    fn allocate_serials<'a>(
        &'a self,
        _request: &'a SsccAllocateRequest,
        _edge_node_id: &'a str,
    ) -> ReplicatedWriteFuture<'a, SsccAllocateResponse> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }

    fn upsert_ot_idempotency_state(
        &self,
        _input: zetik_edge::UpsertOtIdempotencyStateInput,
    ) -> ReplicatedWriteFuture<'_, zetik_edge::OtIdempotencyStateRecord> {
        Box::pin(async {
            Err(EdgeError::Internal(
                "unexpected replicated write".to_owned(),
            ))
        })
    }
}

async fn rig_with(enterprise: bool, cold_root_configured: bool) -> Rig {
    rig_full(enterprise, cold_root_configured, false).await
}

async fn rig_full(enterprise: bool, cold_root_configured: bool, ha_voter: bool) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[103_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("support-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    seed(&store, dir.path());
    let mut config = EdgeServerConfig {
        node_id: Some(NODE_ID.to_owned()),
        ..EdgeServerConfig::default()
    };
    if enterprise {
        config.entitlement = Arc::new(EnterpriseEntitlement);
    }
    if cold_root_configured {
        config.zfix_cold_root = Some(cold_root().verifying_key());
    }
    if ha_voter {
        config.replicated_write_port = Some(Arc::new(HaVoterPort));
    }
    let server = EdgeServer::new(store.clone(), clock.clone(), config).expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    Rig {
        store,
        clock,
        handle,
        auth: format!("Bearer {}", admin.api_key),
        _dir: dir,
    }
}

async fn rig() -> Rig {
    rig_with(true, true).await
}

/// Seeds one pool, one printer, one watched-folder rule, one MQTT configuration,
/// and one `APPROVED_PROD` template.
fn seed(store: &EdgeStore, root: &std::path::Path) {
    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-1".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Line 3".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 2,
        })
        .expect("pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-1".to_owned()),
            pool_id: pool.id.clone(),
            name: "Zebra-01".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("printer");
    let template = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-prod".to_owned()),
            tenant_id: "tenant-a".to_owned(),
            slug: "pallet-label".to_owned(),
            name: "Pallet label".to_owned(),
            description: String::new(),
        })
        .expect("template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: None,
            template_id: template.id.clone(),
            parent_commit_id: None,
            ir_payload: vec![0xA0],
            author_id: "designer".to_owned(),
            commit_message: "first release".to_owned(),
            activate: true,
        })
        .expect("approved commit");
    let drop_dir = root.join("drop");
    fs::create_dir_all(&drop_dir).expect("drop dir");
    store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: Some("rule-1".to_owned()),
            name: "ERP drop".to_owned(),
            directory_path: drop_dir.to_string_lossy().into_owned(),
            file_format: WatchedFileFormat::Csv,
            template_id: template.id,
            pool_id: pool.id,
            field_mapping: FieldMappingConfig::default(),
            enabled: false,
        })
        .expect("watched folder rule");
    let mut mqtt = UpsertMqttConfigInput::new("factory-uns", "127.0.0.1", 9, "zetik-edge-01")
        .with_enabled(false);
    mqtt.id = Some("mqtt-1".to_owned());
    store.upsert_mqtt_config(mqtt).expect("mqtt config");
}

fn patch(patch_id: &str, operations: Vec<ZfixOperation>) -> ZfixPatch {
    ZfixPatch {
        patch_id: patch_id.to_owned(),
        target: ZfixTarget::Node(NODE_ID.to_owned()),
        issued_at_unix_ms: T0_MS - 60_000,
        expires_at_unix_ms: T0_MS + 3_600_000,
        summary: "Line 3 print quality fix".to_owned(),
        operations,
    }
}

fn printer_tuning() -> ZfixOperation {
    ZfixOperation::PrinterEndpointTuning(PrinterEndpointTuning {
        printer_id: "prn-1".to_owned(),
        dpi: Some(300),
        offset_x_um: Some(-250),
        offset_y_um: Some(125),
        protocol: None,
    })
}

fn tuning_patch() -> Vec<u8> {
    let operations = vec![
        printer_tuning(),
        ZfixOperation::PoolFailoverTuning(PoolFailoverTuning {
            pool_id: "pool-1".to_owned(),
            failover_policy: Some("LOAD_BALANCED".to_owned()),
            max_in_flight: Some(4),
        }),
        ZfixOperation::WatchedFolderTuning(WatchedFolderTuning {
            rule_id: "rule-1".to_owned(),
            enabled: None,
            file_format: Some("XML".to_owned()),
        }),
        ZfixOperation::MqttTuning(MqttTuning {
            config_id: "mqtt-1".to_owned(),
            qos: Some(2),
            enabled: None,
        }),
    ];
    seal_zfix(&patch("zfix-tune", operations), cold_root()).expect("seal")
}

fn draft_import(slug: &str, ir_payload: Vec<u8>) -> DraftImport {
    DraftImport {
        tenant_id: "tenant-a".to_owned(),
        slug: slug.to_owned(),
        name: "Imported by support".to_owned(),
        description: Some("From the support desk".to_owned()),
        ir_payload,
    }
}

async fn http(
    addr: SocketAddr,
    path: &str,
    auth: &str,
    token: Option<&str>,
    body: &[u8],
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let token_header = token.map_or_else(String::new, |t| format!("X-Zetik-Zfix-Token: {t}\r\n"));
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nAuthorization: {auth}\r\n{token_header}Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    stream.write_all(body).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    let json = serde_json::from_str(body).unwrap_or(Value::String(body.to_owned()));
    (status, json)
}

async fn preview(rig: &Rig, file: &[u8]) -> Value {
    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, file).await;
    assert_eq!(status, 200, "preview: {body}");
    body
}

fn token_of(preview: &Value) -> String {
    preview["token"].as_str().expect("token").to_owned()
}

fn printer(store: &EdgeStore) -> zetik_edge::PrinterEndpointRecord {
    store
        .list_printer_endpoints(None)
        .expect("printers")
        .into_iter()
        .find(|p| p.id == "prn-1")
        .expect("prn-1")
}

#[tokio::test]
async fn preview_lists_before_and_after_without_writing() {
    let rig = rig().await;
    let body = preview(&rig, &tuning_patch()).await;

    assert_eq!(body["patch_id"], "zfix-tune");
    assert_eq!(body["digest_sha512"].as_str().expect("digest").len(), 128);
    assert_eq!(token_of(&body).len(), 64);
    let changes = body["changes"].as_array().expect("changes");
    let dpi = changes
        .iter()
        .find(|c| c["resource_id"] == "prn-1" && c["field"] == "dpi")
        .expect("dpi change");
    assert_eq!(dpi["before"], "203");
    assert_eq!(dpi["after"], "300");
    let policy = changes
        .iter()
        .find(|c| c["field"] == "failover_policy")
        .expect("policy change");
    assert_eq!(policy["before"], "ACTIVE_STANDBY");
    assert_eq!(policy["after"], "LOAD_BALANCED");
    assert_eq!(changes.len(), 7);

    assert_eq!(printer(&rig.store).dpi, 203);
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn apply_with_the_preview_token_writes_every_change_and_records_the_action() {
    let rig = rig().await;
    let file = tuning_patch();
    let previewed = preview(&rig, &file).await;
    let token = token_of(&previewed);

    let (status, applied) = http(rig.addr(), APPLY, &rig.auth, Some(&token), &file).await;
    assert_eq!(status, 200, "apply: {applied}");
    assert_eq!(applied["digest_sha512"], previewed["digest_sha512"]);

    let prn = printer(&rig.store);
    assert_eq!(prn.dpi, 300);
    assert_eq!(prn.offset_x_um, -250);
    assert_eq!(prn.offset_y_um, 125);
    assert_eq!(prn.protocol, "ZPL");
    let pool = rig
        .store
        .get_printer_pool("pool-1")
        .expect("read pool")
        .expect("pool");
    assert_eq!(pool.failover_policy, "LOAD_BALANCED");
    assert_eq!(pool.max_in_flight, 4);
    let rule = rig
        .store
        .list_watched_folder_rules()
        .expect("rules")
        .into_iter()
        .find(|r| r.id == "rule-1")
        .expect("rule-1");
    assert_eq!(rule.file_format, WatchedFileFormat::Xml);
    assert!(!rule.enabled);
    let mqtt = rig
        .store
        .list_mqtt_configs()
        .expect("mqtt")
        .into_iter()
        .find(|m| m.id == "mqtt-1")
        .expect("mqtt-1");
    assert_eq!(mqtt.qos, 2);

    let seq_no = applied["ledger_seq_no"].as_u64().expect("ledger seq");
    let entry = rig
        .store
        .read_ledger_entries(seq_no, 1)
        .expect("ledger")
        .pop()
        .expect("ledger entry");
    assert_eq!(entry.event_type, SUPPORT_ASSIST_ACTION_EVENT_TYPE);
    assert_eq!(entry.actor_id, "apikey:support-admin");
    let CborValue::Map(payload) = decode_deterministic_cbor(&entry.payload_cbor).expect("payload")
    else {
        panic!("ledger payload is not a map");
    };
    assert_eq!(
        payload.get("action"),
        Some(&CborValue::Text(ZFIX_APPLY_ACTION.to_owned()))
    );
    assert_eq!(
        payload.get("admin_id"),
        Some(&CborValue::Text("apikey:support-admin".to_owned()))
    );
    assert_eq!(
        payload.get("digest_sha512"),
        Some(&CborValue::Text(
            previewed["digest_sha512"]
                .as_str()
                .expect("digest")
                .to_owned()
        ))
    );
    let Some(CborValue::Array(mutations)) = payload.get("mutations") else {
        panic!("mutations missing");
    };
    assert!(mutations.contains(&CborValue::Text(
        "printer_endpoint/prn-1 dpi: 203 -> 300".to_owned()
    )));
    assert_eq!(mutations.len(), 7);
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn apply_refuses_a_missing_reused_expired_or_foreign_token() {
    let rig = rig().await;
    let file = tuning_patch();
    let other = seal_zfix(&patch("zfix-other", vec![printer_tuning()]), cold_root()).expect("seal");

    let (status, body) = http(rig.addr(), APPLY, &rig.auth, None, &file).await;
    assert_eq!(status, 400, "missing token: {body}");

    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some("deadbeef"), &file).await;
    assert_eq!(status, 409, "unknown token: {body}");

    let foreign = token_of(&preview(&rig, &other).await);
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&foreign), &file).await;
    assert_eq!(status, 409, "token of another file: {body}");
    assert_eq!(printer(&rig.store).dpi, 203);

    let expiring = token_of(&preview(&rig, &file).await);
    rig.clock.advance_ms(5 * 60 * 1000);
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&expiring), &file).await;
    assert_eq!(status, 409, "expired token: {body}");
    assert_eq!(printer(&rig.store).dpi, 203);

    let token = token_of(&preview(&rig, &file).await);
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&token), &file).await;
    assert_eq!(status, 200, "first apply: {body}");
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&token), &file).await;
    assert_eq!(status, 409, "reused token: {body}");
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn an_applied_zfix_is_refused_on_replay_by_preview_and_apply() {
    let rig = rig().await;
    let file = tuning_patch();
    let first = token_of(&preview(&rig, &file).await);
    let second = token_of(&preview(&rig, &file).await);
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&first), &file).await;
    assert_eq!(status, 200, "first apply: {body}");
    let ledger_len = rig
        .store
        .read_ledger_entries(0, 10_000)
        .expect("ledger")
        .len();

    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &file).await;
    assert_eq!(status, 409, "preview of an applied patch: {body}");
    assert!(body.to_string().contains("already applied"), "{body}");

    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&second), &file).await;
    assert_eq!(status, 409, "replayed apply: {body}");
    assert!(body.to_string().contains("already applied"), "{body}");
    assert_eq!(
        rig.store
            .read_ledger_entries(0, 10_000)
            .expect("ledger")
            .len(),
        ledger_len,
        "a refused replay appends no ledger entry"
    );

    let other = seal_zfix(&patch("zfix-other", vec![printer_tuning()]), cold_root()).expect("seal");
    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &other).await;
    assert_eq!(status, 200, "a different file still previews: {body}");
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn token_past_the_pending_cap_evicts_the_soonest_expiring_one() {
    let rig = rig().await;
    let file = tuning_patch();
    let mut tokens = Vec::new();
    for _ in 0..=MAX_PENDING_TOKENS {
        tokens.push(token_of(&preview(&rig, &file).await));
        rig.clock.advance_ms(1);
    }

    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(&tokens[0]), &file).await;
    assert_eq!(status, 409, "evicted token: {body}");
    let newest = tokens.last().expect("newest token");
    let (status, body) = http(rig.addr(), APPLY, &rig.auth, Some(newest), &file).await;
    assert_eq!(status, 200, "newest token: {body}");
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn imports_land_as_draft_commits_of_templates_and_fragments() {
    let rig = rig().await;
    let file = seal_zfix(
        &patch(
            "zfix-import",
            vec![
                ZfixOperation::TemplateImportDraft(draft_import("carton-label", vec![0xA0])),
                ZfixOperation::FragmentImportDraft(DraftImport {
                    description: None,
                    ..draft_import("logo-block", vec![0x80])
                }),
            ],
        ),
        cold_root(),
    )
    .expect("seal");
    let token = token_of(&preview(&rig, &file).await);

    let (status, applied) = http(rig.addr(), APPLY, &rig.auth, Some(&token), &file).await;
    assert_eq!(status, 200, "apply: {applied}");
    let commits = applied["imported_commits"].as_array().expect("commits");
    assert_eq!(commits.len(), 2);

    let template = rig
        .store
        .list_templates()
        .expect("templates")
        .into_iter()
        .find(|t| t.slug == "carton-label")
        .expect("imported template");
    assert_eq!(template.lifecycle_state, LifecycleState::Draft);
    assert_eq!(template.active_commit_id, None);
    assert_eq!(template.description, "From the support desk");
    let template_commit = commits
        .iter()
        .find(|c| c["resource_kind"] == "template")
        .expect("template commit");
    assert_eq!(template_commit["resource_id"], template.id.as_str());
    let ir = rig
        .store
        .get_template_commit_ir(template_commit["commit_id"].as_str().expect("id"))
        .expect("read IR")
        .expect("IR stored");
    assert_eq!(ir, vec![0xA0]);

    let fragment = rig
        .store
        .list_fragments()
        .expect("fragments")
        .into_iter()
        .find(|f| f.slug == "logo-block")
        .expect("imported fragment");
    assert_eq!(fragment.lifecycle_state, LifecycleState::Draft);
    let fragment_commit = commits
        .iter()
        .find(|c| c["resource_kind"] == "fragment")
        .expect("fragment commit");
    let ir = rig
        .store
        .get_fragment_commit_ir(fragment_commit["commit_id"].as_str().expect("id"))
        .expect("read IR")
        .expect("IR stored");
    assert_eq!(ir, vec![0x80]);
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn import_into_an_approved_template_is_refused_and_nothing_is_written() {
    let rig = rig().await;
    let file = seal_zfix(
        &patch(
            "zfix-prod",
            vec![
                printer_tuning(),
                ZfixOperation::TemplateImportDraft(draft_import(
                    "pallet-label",
                    vec![0xA1, 0x61, 0x61, 0x01],
                )),
            ],
        ),
        cold_root(),
    )
    .expect("seal");

    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &file).await;
    assert_eq!(status, 409, "preview: {body}");
    assert!(body.to_string().contains("APPROVED_PROD"), "{body}");

    let ledger_len = rig
        .store
        .read_ledger_entries(0, 10_000)
        .expect("ledger")
        .len();
    let approved = rig
        .store
        .get_template("tpl-prod")
        .expect("read template")
        .expect("template");
    assert_eq!(approved.lifecycle_state, LifecycleState::ApprovedProd);
    assert_eq!(printer(&rig.store).dpi, 203);
    assert_eq!(
        rig.store
            .read_ledger_entries(0, 10_000)
            .expect("ledger")
            .len(),
        ledger_len
    );
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn tampered_or_unsigned_files_are_refused() {
    let rig = rig().await;
    let mut file = tuning_patch();
    let last = file.len() - 1;
    file[last] ^= 0x01;
    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &file).await;
    assert_eq!(status, 400, "tampered: {body}");

    let other_root =
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x11; 64]).expect("key");
    let foreign =
        seal_zfix(&patch("zfix-foreign", vec![printer_tuning()]), &other_root).expect("seal");
    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &foreign).await;
    assert_eq!(status, 400, "foreign root: {body}");
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn community_edition_refuses_zfix_and_names_enterprise() {
    let rig = rig_with(false, true).await;
    let file = tuning_patch();
    for path in [PREVIEW, APPLY] {
        let (status, body) = http(rig.addr(), path, &rig.auth, Some("token"), &file).await;
        assert_eq!(status, 403, "{path}: {body}");
        assert!(body.to_string().contains("Enterprise"), "{path}: {body}");
    }
    assert_eq!(printer(&rig.store).dpi, 203);
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn edge_without_a_cold_root_refuses_zfix() {
    let rig = rig_with(true, false).await;
    let (status, body) = http(rig.addr(), PREVIEW, &rig.auth, None, &tuning_patch()).await;
    assert_eq!(status, 503, "{body}");
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn ha_cluster_voter_refuses_zfix_because_apply_is_not_replicated() {
    let rig = rig_full(true, true, true).await;
    let file = tuning_patch();
    for path in [PREVIEW, APPLY] {
        let (status, body) = http(rig.addr(), path, &rig.auth, Some("token"), &file).await;
        assert_eq!(status, 409, "{path}: {body}");
        assert!(body.to_string().contains("HA Cluster"), "{path}: {body}");
    }
    assert_eq!(printer(&rig.store).dpi, 203);
    rig.handle.shutdown().await;
}

#[tokio::test]
async fn zfix_requires_an_admin_key() {
    let rig = rig().await;
    let (status, body) = http(rig.addr(), PREVIEW, "Bearer nope", None, &tuning_patch()).await;
    assert_eq!(status, 401, "{body}");
    rig.handle.shutdown().await;
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn zfix_public_types_are_send_and_sync() {
    assert_send_sync::<ZfixChange>();
    assert_send_sync::<ZfixApplyReport>();
    assert_send_sync::<ZfixImportedCommit>();
}
