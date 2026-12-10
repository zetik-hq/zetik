//! End-to-end tests for Zstd Ledger Segment ingestion, PQC tamper rejection, outbox recovery, and RBAC REST inspection.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert setup and HTTP contract invariants with expect"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end integration tests exercise full multi-step workflows"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditHash, CompositeSigningKey, Domain, SuiteId, compute_audit_entry_hash,
};
use zetik_hub::{
    BreakGlassBootstrapRequest, BreakGlassLoginRequest, CreateEdgeNodeRequest,
    CreateRbacAssignmentRequest, CreateSiteRequest, CreateTemplateCommitRequest,
    CreateTemplateRequest, CreateTenantRequest, CreateUserRequest, EdgeLedgerEntryDto,
    EdgeLedgerEntryRecord, EdgeLedgerSealDto, EdgeLedgerSegmentRecord,
    EdgeLedgerVerificationReport, EnqueueRenderedPreviewRequest, HubConfig, HubError, HubServer,
    HubServerHandle, HubStore, LedgerIngestionEvent, LedgerIngestionHook, LedgerSegmentPayload,
    MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES, ObjectLockMode, OutboxArtifactKind, OutboxStatus,
    PgTlsMode, Role, S3WormClient, S3WormConfig, S3WormFakeHandle, ScopeType,
    compress_ledger_segment_zstd, decompress_zstd_bounded,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

struct EphemeralDb {
    admin_url: String,
    db_name: String,
    db_url: String,
}

impl EphemeralDb {
    async fn create() -> Self {
        let admin_url =
            env::var("ZETIK_HUB_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_PG17_URL.to_owned());
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG should succeed");
        let mut suffix = String::with_capacity(16);
        for byte in rand_bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let db_name = format!("zetik_hub_worm_{suffix}");

        let (client, conn) = tokio_postgres::connect(&admin_url, NoTls)
            .await
            .expect("connect to local PostgreSQL 17 admin database");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        client
            .batch_execute(&format!("CREATE DATABASE {db_name};"))
            .await
            .expect("create ephemeral test database");

        let db_url = replace_url_database(&admin_url, &db_name);
        Self {
            admin_url,
            db_name,
            db_url,
        }
    }

    async fn drop_db(self) {
        if let Ok((client, conn)) = tokio_postgres::connect(&self.admin_url, NoTls).await {
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let _ = client
                .batch_execute(&format!(
                    "DROP DATABASE IF EXISTS {} WITH (FORCE);",
                    self.db_name
                ))
                .await;
        }
    }
}

fn replace_url_database(base_url: &str, db_name: &str) -> String {
    let (without_query, query) = match base_url.split_once('?') {
        Some((left, right)) => (left, Some(right)),
        None => (base_url, None),
    };
    let prefix = match without_query.rfind('/') {
        Some(idx) => &without_query[..=idx],
        None => without_query,
    };
    match query {
        Some(q) => format!("{prefix}{db_name}?{q}"),
        None => format!("{prefix}{db_name}"),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn build_seal_msg(seq_no: u64, entry_hash: &AuditHash) -> [u8; 8 + AUDIT_HASH_LEN] {
    let mut msg = [0_u8; 8 + AUDIT_HASH_LEN];
    msg[..8].copy_from_slice(&seq_no.to_be_bytes());
    msg[8..].copy_from_slice(entry_hash.as_bytes());
    msg
}

fn build_signed_segment(
    edge_node_id: &str,
    start_seq: u64,
    start_prev_hash: AuditHash,
    count: u64,
    signing_key: &CompositeSigningKey,
) -> (LedgerSegmentPayload, AuditHash) {
    let mut entries = Vec::new();
    let mut prev_hash = start_prev_hash;

    for offset in 0..count {
        let seq_no = start_seq + offset;
        let payload_cbor = format!("cbor-event-payload-{edge_node_id}-{seq_no}").into_bytes();
        let entry_hash = compute_audit_entry_hash(seq_no, &prev_hash, &payload_cbor);
        let is_last = offset + 1 == count;

        let seal = if is_last {
            let sig = signing_key
                .sign(Domain::AuditSeal, build_seal_msg(seq_no, &entry_hash))
                .expect("Ed25519+ML-DSA-65 signing should succeed");
            Some(EdgeLedgerSealDto {
                suite_id: SuiteId::Ed25519MlDsa65.as_byte(),
                signature_hex: encode_hex(&sig.to_bytes()),
                verifying_key_hex: encode_hex(&signing_key.verifying_key().to_bytes()),
            })
        } else {
            None
        };

        entries.push(EdgeLedgerEntryDto {
            seq_no,
            event_id: format!("evt-{edge_node_id}-{seq_no}"),
            event_type: if is_last {
                "PERIODIC_PQC_SEAL".to_owned()
            } else {
                "PRINT_COMPLETED".to_owned()
            },
            occurred_at: "2026-12-10T12:00:00Z".to_owned(),
            job_id: Some(format!("job-{seq_no}")),
            actor_id: "operator:line1".to_owned(),
            payload_cbor_b64: BASE64_STANDARD.encode(&payload_cbor),
            prev_entry_hash_hex: encode_hex(prev_hash.as_bytes()),
            entry_hash_hex: encode_hex(entry_hash.as_bytes()),
            seal,
        });

        prev_hash = entry_hash;
    }

    (
        LedgerSegmentPayload {
            edge_node_id: edge_node_id.to_owned(),
            entries,
        },
        prev_hash,
    )
}

fn flip_hex_byte(hex: &str, byte_index: usize) -> String {
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).expect("valid hex");
        bytes.push(u8::from_str_radix(s, 16).expect("valid hex byte"));
    }
    bytes[byte_index] ^= 0x01;
    encode_hex(&bytes)
}

#[derive(Default)]
struct RecordingSiemHook {
    events: Mutex<Vec<LedgerIngestionEvent>>,
}

impl LedgerIngestionHook for RecordingSiemHook {
    fn on_segment_ingested(&self, event: &LedgerIngestionEvent) {
        if let Ok(mut guard) = self.events.lock() {
            guard.push(event.clone());
        }
    }
}

async fn http_get(addr: SocketAddr, path: &str, bearer: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: Bearer {bearer}\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP GET request");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP GET response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("valid HTTP response");
    let status = head
        .lines()
        .next()
        .expect("status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status");
    (status, body.to_owned())
}

#[test]
fn zstd_decompression_enforces_byte_cap_at_one_byte_over() {
    let cap = 1024;
    let exact = vec![b'A'; cap];
    let exact_zst = compress_ledger_segment_zstd(&exact).expect("compress exact cap payload");
    let decoded = decompress_zstd_bounded(&exact_zst, cap).expect("exact cap should decompress");
    assert_eq!(decoded, exact);

    let one_over = vec![b'A'; cap + 1];
    let one_over_zst = compress_ledger_segment_zstd(&one_over).expect("compress cap+1 payload");
    let err = decompress_zstd_bounded(&one_over_zst, cap)
        .expect_err("1 byte over decompression cap must be rejected");
    assert!(matches!(err, HubError::InvalidInput(_)));

    // Also prove the named global cap rejects 1 byte over.
    let global_over = vec![b'Z'; MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES + 1];
    let compress_err = compress_ledger_segment_zstd(&global_over)
        .expect_err("payload 1 byte over MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES must be rejected");
    assert!(matches!(compress_err, HubError::InvalidInput(_)));
}

#[tokio::test]
async fn ledger_ingest_outbox_recovery_and_siem_hook_end_to_end() {
    let db = EphemeralDb::create().await;
    let mut cfg = HubConfig::new(&db.db_url);
    cfg.pg_tls_mode = PgTlsMode::Prefer;
    cfg.ca_master_key = Some([0x2F_u8; 32]);

    let hook = Arc::new(RecordingSiemHook::default());
    let base_store = HubStore::connect(&cfg)
        .await
        .expect("HubStore should connect and apply migrations v1..v3");
    let store =
        base_store.with_ledger_ingestion_hook(Arc::clone(&hook) as Arc<dyn LedgerIngestionHook>);

    let admin_user = store
        .bootstrap_break_glass(&BreakGlassBootstrapRequest {
            username: "bg-admin".to_owned(),
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("bootstrap break-glass");
    let admin_session = store
        .login_break_glass(&BreakGlassLoginRequest {
            username: admin_user.username,
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("login break-glass");
    let principal = store
        .authenticate_bearer(&admin_session.token)
        .await
        .expect("authenticate admin");

    let tenant = store
        .create_tenant(
            &principal,
            &CreateTenantRequest {
                slug: "pharma-eu".to_owned(),
                name: "Pharma EU".to_owned(),
            },
        )
        .await
        .expect("create tenant");
    let site = store
        .create_site(
            &principal,
            &tenant.id,
            &CreateSiteRequest {
                slug: "lyon".to_owned(),
                name: "Lyon Plant".to_owned(),
                timezone: Some("Europe/Paris".to_owned()),
            },
        )
        .await
        .expect("create site");
    let edge = store
        .create_edge_node(
            &site.id,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: "edge-lyon-01".to_owned(),
                display_name: "Lyon Line 1 Edge".to_owned(),
            },
        )
        .await
        .expect("create edge node");

    // Create a template + commit so we can also archive a template commit snapshot.
    let tpl = store
        .create_template(
            &tenant.id,
            &CreateTemplateRequest {
                site_id: Some(site.id.clone()),
                line_id: None,
                slug: "gs1-box".to_owned(),
                name: "GS1 Box Label".to_owned(),
                description: Some("Serialized box label".to_owned()),
            },
        )
        .await
        .expect("create template");
    let ir_bytes = br#"{"schema":"zetik-ir-v1","name":"gs1-box"}"#;
    let commit = store
        .create_template_commit(
            &principal,
            &tpl.id,
            &CreateTemplateCommitRequest {
                parent_commit_id: None,
                ir_payload: String::from_utf8_lossy(ir_bytes).into_owned(),
                commit_message: Some("initial".to_owned()),
            },
        )
        .await
        .expect("create template commit");

    // 1. Ingest sealed Zstd Ledger Segment.
    let signing_key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
        .expect("generate Ed25519+ML-DSA-65 key");
    let (segment, _tip_hash) =
        build_signed_segment(&edge.id, 1, AuditHash::GENESIS, 3, &signing_key);
    let segment_json = serde_json::to_vec(&segment).expect("serialize segment");
    let segment_zst =
        compress_ledger_segment_zstd(&segment_json).expect("compress segment with Zstd");

    let ingest = store
        .ingest_ledger_segment(&edge.id, &segment_zst)
        .await
        .expect("valid sealed Zstd segment should ingest");
    assert!(!ingest.already_ingested);
    assert_eq!(ingest.first_seq_no, 1);
    assert_eq!(ingest.last_seq_no, 3);
    assert_eq!(ingest.entry_count, 3);
    assert_eq!(ingest.sealed_count, 1);

    // Typed SIEM hook fired exactly once.
    {
        let events = hook.events.lock().expect("hook lock");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].segment_id, ingest.segment_id);
        assert_eq!(events[0].edge_node_id, edge.id);
        assert_eq!(events[0].s3_object_key, ingest.s3_object_key);
    }

    // Re-ingesting the exact same segment is idempotent and does not re-fire the hook.
    let replay = store
        .ingest_ledger_segment(&edge.id, &segment_zst)
        .await
        .expect("idempotent replay should succeed");
    assert!(replay.already_ingested);
    assert_eq!(replay.segment_id, ingest.segment_id);
    assert_eq!(hook.events.lock().expect("hook lock").len(), 1);

    // 2. Enqueue rendered_preview_ref blob and template commit snapshot (idempotent).
    let preview_bytes = b"\x89PNG\r\n\x1a\nfake-rendered-label-preview".to_vec();
    let preview_req = EnqueueRenderedPreviewRequest {
        tenant_id: tenant.id.clone(),
        site_id: Some(site.id.clone()),
        edge_node_id: Some(edge.id.clone()),
        preview_ref: "prev-job-0001".to_owned(),
        content_type: "image/png".to_owned(),
        payload: preview_bytes.clone(),
    };
    let preview_outbox_1 = store
        .enqueue_rendered_preview_archive(&preview_req)
        .await
        .expect("enqueue rendered preview");
    let preview_outbox_2 = store
        .enqueue_rendered_preview_archive(&preview_req)
        .await
        .expect("idempotent re-enqueue preview");
    assert_eq!(preview_outbox_1.id, preview_outbox_2.id);

    let tpl_outbox = store
        .enqueue_template_commit_snapshot_archive(&commit.id)
        .await
        .expect("enqueue template commit snapshot");
    assert_eq!(
        tpl_outbox.artifact_kind,
        OutboxArtifactKind::TemplateCommitSnapshot
    );

    // 3. Simulate transient S3 outage (first 2 puts return 503) and prove clean recovery.
    let fake_s3 = S3WormFakeHandle::start(
        "eu-west-1",
        "zetik-worm-archive",
        "AKIAOUTBOX",
        "outbox-secret-key-2026",
    )
    .await
    .expect("start in-process S3 fake");
    fake_s3.inject_transient_put_failures(2);

    let s3_client = S3WormClient::new(S3WormConfig::production(
        fake_s3.endpoint_url(),
        "eu-west-1",
        "zetik-worm-archive",
        "AKIAOUTBOX",
        "outbox-secret-key-2026",
    ))
    .expect("S3 client should validate");

    let pass1 = store
        .drain_s3_outbox(&s3_client, 10)
        .await
        .expect("first drain pass should complete");
    assert_eq!(pass1.attempted, 3);
    assert_eq!(pass1.failed, 2);
    assert_eq!(pass1.archived, 1);

    let pending_after_pass1 = store
        .list_s3_outbox(Some(OutboxStatus::Pending), Some(&tenant.id), 50)
        .await
        .expect("list pending outbox");
    assert_eq!(pending_after_pass1.len(), 2);
    assert!(
        pending_after_pass1
            .iter()
            .all(|r| r.attempt_count == 1 && r.last_error.is_some())
    );

    let pass2 = store
        .drain_s3_outbox(&s3_client, 10)
        .await
        .expect("second drain pass should recover transient failures");
    assert_eq!(pass2.attempted, 2);
    assert_eq!(pass2.failed, 0);
    assert_eq!(pass2.archived, 2);

    // Third pass is a no-op (zero duplicate uploads).
    let pass3 = store
        .drain_s3_outbox(&s3_client, 10)
        .await
        .expect("third drain pass should be empty");
    assert_eq!(pass3.attempted, 0);
    assert_eq!(fake_s3.put_request_count(), 5); // 2 failed + 3 succeeded, zero duplicates!

    let archived_objects = fake_s3.list_objects();
    assert_eq!(archived_objects.len(), 3);
    assert!(
        archived_objects
            .iter()
            .all(|o| o.retention_mode == ObjectLockMode::Compliance)
    );

    // Verify exact archived bytes round-trip from WORM S3.
    let fetched_seg = s3_client
        .get_object(&ingest.s3_object_key)
        .await
        .expect("fetch archived ledger segment");
    assert_eq!(fetched_seg.body, segment_zst);

    let fetched_prev = s3_client
        .get_object(&preview_outbox_1.s3_object_key)
        .await
        .expect("fetch archived rendered preview");
    assert_eq!(fetched_prev.body, preview_bytes);

    let fetched_tpl = s3_client
        .get_object(&tpl_outbox.s3_object_key)
        .await
        .expect("fetch archived template commit snapshot");
    assert_eq!(fetched_tpl.body, ir_bytes);

    fake_s3.shutdown().await;
    db.drop_db().await;
}

#[tokio::test]
async fn negative_security_tests_reject_1_byte_tamper_before_persistence() {
    let db = EphemeralDb::create().await;
    let mut cfg = HubConfig::new(&db.db_url);
    cfg.pg_tls_mode = PgTlsMode::Prefer;
    cfg.ca_master_key = Some([0x2F_u8; 32]);
    let store = HubStore::connect(&cfg).await.expect("connect HubStore");

    let admin = store
        .bootstrap_break_glass(&BreakGlassBootstrapRequest {
            username: "sec-admin".to_owned(),
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("bootstrap");
    let tok = store
        .login_break_glass(&BreakGlassLoginRequest {
            username: admin.username,
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("login");
    let principal = store.authenticate_bearer(&tok.token).await.expect("auth");
    let tenant = store
        .create_tenant(
            &principal,
            &CreateTenantRequest {
                slug: "sec-tenant".to_owned(),
                name: "Sec Tenant".to_owned(),
            },
        )
        .await
        .expect("tenant");
    let site = store
        .create_site(
            &principal,
            &tenant.id,
            &CreateSiteRequest {
                slug: "sec-site".to_owned(),
                name: "Sec Site".to_owned(),
                timezone: None,
            },
        )
        .await
        .expect("site");
    let edge = store
        .create_edge_node(
            &site.id,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: "edge-sec-01".to_owned(),
                display_name: "Sec Edge".to_owned(),
            },
        )
        .await
        .expect("edge");

    let signing_key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("keygen");
    let (valid_seg, _) = build_signed_segment(&edge.id, 1, AuditHash::GENESIS, 2, &signing_key);

    // 1. 1-byte tamper in payload_cbor
    let mut bad_payload = valid_seg.clone();
    let mut raw = BASE64_STANDARD
        .decode(&bad_payload.entries[0].payload_cbor_b64)
        .expect("decode b64");
    raw[0] ^= 0x01;
    bad_payload.entries[0].payload_cbor_b64 = BASE64_STANDARD.encode(&raw);
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&bad_payload).expect("json"))
        .expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 2. 1-byte tamper in prev_entry_hash
    let mut bad_prev = valid_seg.clone();
    bad_prev.entries[1].prev_entry_hash_hex =
        flip_hex_byte(&bad_prev.entries[1].prev_entry_hash_hex, 0);
    let zst =
        compress_ledger_segment_zstd(&serde_json::to_vec(&bad_prev).expect("json")).expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 3. 1-byte tamper in entry_hash
    let mut bad_hash = valid_seg.clone();
    bad_hash.entries[0].entry_hash_hex = flip_hex_byte(&bad_hash.entries[0].entry_hash_hex, 63);
    let zst =
        compress_ledger_segment_zstd(&serde_json::to_vec(&bad_hash).expect("json")).expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 4. 1-byte tamper in Ed25519 half of composite seal signature (early byte after header)
    let mut bad_ed25519 = valid_seg.clone();
    let seal = bad_ed25519.entries[1].seal.as_mut().expect("seal present");
    seal.signature_hex = flip_hex_byte(&seal.signature_hex, 4);
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&bad_ed25519).expect("json"))
        .expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 5. 1-byte tamper in ML-DSA-65 half of composite seal signature (last byte)
    let mut bad_mldsa = valid_seg.clone();
    let seal = bad_mldsa.entries[1].seal.as_mut().expect("seal present");
    let last_byte_idx = (seal.signature_hex.len() / 2) - 1;
    seal.signature_hex = flip_hex_byte(&seal.signature_hex, last_byte_idx);
    let zst =
        compress_ledger_segment_zstd(&serde_json::to_vec(&bad_mldsa).expect("json")).expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 6. Chain gap (seq_no starts at 2 instead of 1)
    let (gap_seg, _) = build_signed_segment(&edge.id, 2, AuditHash::GENESIS, 1, &signing_key);
    let zst =
        compress_ledger_segment_zstd(&serde_json::to_vec(&gap_seg).expect("json")).expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // 7. Unsealed segment rejected
    let mut unsealed = valid_seg.clone();
    unsealed.entries[1].seal = None;
    let zst =
        compress_ledger_segment_zstd(&serde_json::to_vec(&unsealed).expect("json")).expect("zstd");
    assert!(matches!(
        store.ingest_ledger_segment(&edge.id, &zst).await,
        Err(HubError::InvalidInput(_))
    ));

    // Prove ZERO rows were persisted to PostgreSQL after all 7 rejected attempts.
    let entries = store
        .list_edge_ledger_entries(&edge.id, 1, 100)
        .await
        .expect("list entries");
    assert_eq!(entries.len(), 0);
    let outbox = store
        .list_s3_outbox(None, Some(&tenant.id), 100)
        .await
        .expect("list outbox");
    assert_eq!(outbox.len(), 0);

    db.drop_db().await;
}

#[tokio::test]
async fn rest_ledger_inspection_and_verify_enforces_rbac_roles_and_scope() {
    let db = EphemeralDb::create().await;
    let mut cfg = HubConfig::new(&db.db_url);
    cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    cfg.pg_tls_mode = PgTlsMode::Prefer;
    cfg.ca_master_key = Some([0x2F_u8; 32]);

    let store = HubStore::connect(&cfg).await.expect("connect HubStore");
    let handle: HubServerHandle = HubServer::bind(&cfg, store.clone())
        .await
        .expect("bind HubServer");
    let addr = handle.local_addr();

    let admin = store
        .bootstrap_break_glass(&BreakGlassBootstrapRequest {
            username: "rbac-admin".to_owned(),
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("bootstrap");
    let admin_tok = store
        .login_break_glass(&BreakGlassLoginRequest {
            username: admin.username,
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("login");
    let principal = store
        .authenticate_bearer(&admin_tok.token)
        .await
        .expect("auth admin");

    let tenant = store
        .create_tenant(
            &principal,
            &CreateTenantRequest {
                slug: "rbac-tenant".to_owned(),
                name: "RBAC Tenant".to_owned(),
            },
        )
        .await
        .expect("tenant");
    let site_a = store
        .create_site(
            &principal,
            &tenant.id,
            &CreateSiteRequest {
                slug: "site-a".to_owned(),
                name: "Site A".to_owned(),
                timezone: None,
            },
        )
        .await
        .expect("site_a");
    let site_b = store
        .create_site(
            &principal,
            &tenant.id,
            &CreateSiteRequest {
                slug: "site-b".to_owned(),
                name: "Site B".to_owned(),
                timezone: None,
            },
        )
        .await
        .expect("site_b");
    let edge_a = store
        .create_edge_node(
            &site_a.id,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: "edge-a-01".to_owned(),
                display_name: "Edge A1".to_owned(),
            },
        )
        .await
        .expect("edge_a");

    // Ingest a verified sealed segment on edge_a.
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("keygen");
    let (seg, _) = build_signed_segment(&edge_a.id, 1, AuditHash::GENESIS, 3, &key);
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&seg).expect("json")).expect("zst");
    let _ = store
        .ingest_ledger_segment(&edge_a.id, &zst)
        .await
        .expect("ingest segment");

    // Helper to create a user with a given role & site scope and issue a session token.
    let mut role_tokens: Vec<(String, String, bool)> = Vec::new();
    for (uname, role, scope_id, expected_allowed) in [
        ("auditor-a", Role::Auditor, site_a.id.as_str(), true),
        ("qa-a", Role::QualityApprover, site_a.id.as_str(), true),
        ("siteadmin-a", Role::SiteAdmin, site_a.id.as_str(), true),
        ("operator-a", Role::Operator, site_a.id.as_str(), false),
        ("designer-a", Role::Designer, site_a.id.as_str(), false),
        ("supervisor-a", Role::Supervisor, site_a.id.as_str(), false),
        ("auditor-b", Role::Auditor, site_b.id.as_str(), false),
    ] {
        let user = store
            .create_user(
                &principal,
                &CreateUserRequest {
                    username: uname.to_owned(),
                    display_name: uname.to_owned(),
                    email: None,
                },
            )
            .await
            .expect("create user");
        let _ = store
            .create_rbac_assignment(
                &principal,
                &CreateRbacAssignmentRequest {
                    user_id: user.id.clone(),
                    role,
                    scope_type: ScopeType::Site,
                    scope_id: scope_id.to_owned(),
                },
            )
            .await
            .expect("grant role");
        let sess = store
            .issue_user_session(&principal, &user.id)
            .await
            .expect("issue session");
        role_tokens.push((uname.to_owned(), sess.token, expected_allowed));
    }
    // Also test SUPER_ADMIN (global scope).
    role_tokens.push(("superadmin".to_owned(), admin_tok.token.clone(), true));

    let entries_path = format!("/api/v1/ledger/edge-nodes/{}/entries", edge_a.id);
    let segments_path = format!("/api/v1/ledger/edge-nodes/{}/segments", edge_a.id);
    let verify_path = format!("/api/v1/ledger/edge-nodes/{}/verify", edge_a.id);

    for (label, token, allowed) in role_tokens {
        let (st_e, body_e) = http_get(addr, &entries_path, &token).await;
        let (st_s, body_s) = http_get(addr, &segments_path, &token).await;
        let (st_v, body_v) = http_get(addr, &verify_path, &token).await;

        if allowed {
            assert_eq!(st_e, 200, "{label} should read entries: {body_e}");
            let entries: Vec<EdgeLedgerEntryRecord> =
                serde_json::from_str(&body_e).expect("parse entries");
            assert_eq!(entries.len(), 3);

            assert_eq!(st_s, 200, "{label} should read segments: {body_s}");
            let segments: Vec<EdgeLedgerSegmentRecord> =
                serde_json::from_str(&body_s).expect("parse segments");
            assert_eq!(segments.len(), 1);
            assert_eq!(segments[0].outbox_status.as_deref(), Some("PENDING"));

            assert_eq!(st_v, 200, "{label} should verify chain: {body_v}");
            let report: EdgeLedgerVerificationReport =
                serde_json::from_str(&body_v).expect("parse verification report");
            assert!(report.valid);
            assert_eq!(report.total_entries, 3);
            assert_eq!(report.sealed_entries, 1);
            assert_eq!(report.last_seq_no, 3);
            assert_eq!(report.last_sealed_seq_no, Some(3));
        } else {
            assert_eq!(st_e, 403, "{label} must be denied /entries");
            assert_eq!(st_s, 403, "{label} must be denied /segments");
            assert_eq!(st_v, 403, "{label} must be denied /verify");
            let err_json: Value = serde_json::from_str(&body_v).expect("error JSON");
            assert!(
                err_json.get("error").is_some(),
                "expected error body: {}",
                json!(err_json)
            );
        }
    }

    handle.shutdown().await;
    db.drop_db().await;
}

#[tokio::test]
async fn template_commit_creation_auto_enqueues_worm_snapshot_and_drains_to_s3() {
    let db = EphemeralDb::create().await;
    let mut cfg = HubConfig::new(&db.db_url);
    cfg.pg_tls_mode = PgTlsMode::Prefer;
    cfg.ca_master_key = Some([0x33_u8; 32]);

    let store = HubStore::connect(&cfg).await.expect("connect HubStore");
    let admin = store
        .bootstrap_break_glass(&BreakGlassBootstrapRequest {
            username: "tpl-worm-admin".to_owned(),
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("bootstrap");
    let tok = store
        .login_break_glass(&BreakGlassLoginRequest {
            username: admin.username,
            password: "StrongPassword!2026".to_owned(),
        })
        .await
        .expect("login");
    let principal = store.authenticate_bearer(&tok.token).await.expect("auth");

    let tenant = store
        .create_tenant(
            &principal,
            &CreateTenantRequest {
                slug: "worm-tpl-tenant".to_owned(),
                name: "WORM Template Tenant".to_owned(),
            },
        )
        .await
        .expect("create tenant");
    let site = store
        .create_site(
            &principal,
            &tenant.id,
            &CreateSiteRequest {
                slug: "worm-site".to_owned(),
                name: "WORM Site".to_owned(),
                timezone: Some("UTC".to_owned()),
            },
        )
        .await
        .expect("create site");
    let template = store
        .create_template(
            &tenant.id,
            &zetik_hub::CreateTemplateRequest {
                slug: "gs1-pallet".to_owned(),
                name: "GS1 Pallet".to_owned(),
                description: Some("GS1 Pallet WORM test".to_owned()),
                site_id: Some(site.id.clone()),
                line_id: None,
            },
        )
        .await
        .expect("create template");

    let ir_json = r#"{"schema_version":1,"elements":[{"type":"text","value":"WORM"}]}"#;
    let commit = store
        .create_template_commit(
            &principal,
            &template.id,
            &zetik_hub::CreateTemplateCommitRequest {
                parent_commit_id: None,
                ir_payload: ir_json.to_owned(),
                commit_message: Some("initial WORM snapshot".to_owned()),
            },
        )
        .await
        .expect("create template commit");

    let pending = store
        .list_s3_outbox(Some(OutboxStatus::Pending), Some(&tenant.id), 50)
        .await
        .expect("list pending outbox");
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].artifact_kind,
        OutboxArtifactKind::TemplateCommitSnapshot
    );
    assert_eq!(
        pending[0].idempotency_key,
        format!("template-commit-snapshot:{}", commit.id)
    );

    let fake_s3 = S3WormFakeHandle::start(
        "eu-west-1",
        "zetik-worm-snapshots",
        "AKIAZETIKTPL",
        "super-secret-tpl-key",
    )
    .await
    .expect("start fake S3");
    let s3_client = S3WormClient::new(S3WormConfig::production(
        fake_s3.endpoint_url(),
        "eu-west-1",
        "zetik-worm-snapshots",
        "AKIAZETIKTPL",
        "super-secret-tpl-key",
    ))
    .expect("build S3WormClient");

    let report = store
        .drain_s3_outbox(&s3_client, 50)
        .await
        .expect("drain outbox");
    assert_eq!(report.attempted, 1);
    assert_eq!(report.archived, 1);
    assert_eq!(report.failed, 0);

    let archived = store
        .list_s3_outbox(Some(OutboxStatus::Archived), Some(&tenant.id), 50)
        .await
        .expect("list archived outbox");
    assert_eq!(archived.len(), 1);
    let objects = fake_s3.list_objects();
    let obj = objects
        .iter()
        .find(|o| o.key == archived[0].s3_object_key)
        .expect("snapshot stored in fake S3");
    assert_eq!(obj.size_bytes, ir_json.len());

    fake_s3.shutdown().await;
    db.drop_db().await;
}
