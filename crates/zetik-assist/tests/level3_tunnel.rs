//! Level-3 maintenance RPCs over the real PQC WSS/Yamux tunnel: dispatch, clamping, audit, Kill Switch.

// Rust guideline compliant 2026-12-12

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rcgen::{CertificateParams, SigningKey};
use zetik_assist::{
    AbRollbackReport, ApplianceMaintenance, AssistLevel, AssistRpcFuture, AssistRpcHandler,
    AssistRpcRequest, AssistRpcResponse, AssistTlsConfig, DrStatusReport, EdgeAssistConfig,
    EdgeAssistSessionHandle, HostDiagnosticsReport, Level3ActionRecord, LogByteLimit, LogLineLimit,
    NtpStatus, RelayEndpoint, ServiceRestartReport, SlotEntryStatus, SlotStatusReport,
    SupportAssistClient, TerminationReason, ZetikUnitName, start_edge_assist_session,
};
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId, compute_content_hash};
use zetik_relay::{RelayConfig, RelayServer, RelayServerHandle, RelayTlsConfig, RendezvousCode};

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl rcgen::PublicKeyData for TestEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for TestEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

async fn spawn_test_relay() -> (RelayServerHandle, AssistTlsConfig) {
    let key = Ed25519TlsKey::generate().expect("tls key");
    let signer = TestEd25519Signer {
        pub_bytes: key.public_key_bytes(),
        key,
    };
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("params");
    params.serial_number = Some(rcgen::SerialNumber::from(43_u64));
    let cert = params.self_signed(&signer).expect("cert");
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();
    let server_tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes())
        .expect("relay tls");
    let handle = RelayServer::new(RelayConfig::default(), server_tls)
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("relay");
    let client_tls = AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()]).expect("tls");
    (handle, client_tls)
}

/// Appliance double: 2000 log lines, fixed reports, call counter.
#[derive(Default)]
struct FakeAppliance {
    calls: AtomicUsize,
}

impl FakeAppliance {
    fn hit(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

impl ApplianceMaintenance for FakeAppliance {
    fn slot_status(&self) -> AssistRpcFuture<'_, SlotStatusReport> {
        self.hit();
        Box::pin(async {
            Ok(SlotStatusReport {
                active_slot: "a".to_owned(),
                entries: vec![SlotEntryStatus {
                    slot: "a".to_owned(),
                    version: "1.0.0".to_owned(),
                    blessed: true,
                    bad: false,
                    tries_left: None,
                    tries_done: None,
                }],
            })
        })
    }

    fn unit_logs(
        &self,
        unit: ZetikUnitName,
        _max_lines: LogLineLimit,
        _max_bytes: LogByteLimit,
    ) -> AssistRpcFuture<'_, Vec<String>> {
        self.hit();
        // Ignores the ceilings on purpose: the session must clamp anyway.
        Box::pin(async move { Ok((0..2000).map(|i| format!("{unit} line {i}")).collect()) })
    }

    fn host_diagnostics(&self) -> AssistRpcFuture<'_, HostDiagnosticsReport> {
        self.hit();
        Box::pin(async {
            Ok(HostDiagnosticsReport {
                network: Vec::new(),
                disks: Vec::new(),
                ntp: NtpStatus {
                    synchronized: true,
                    offset_ms: Some(2),
                    server: None,
                },
                mounts: Vec::new(),
            })
        })
    }

    fn restart_service(&self, unit: ZetikUnitName) -> AssistRpcFuture<'_, ServiceRestartReport> {
        self.hit();
        Box::pin(async move {
            Ok(ServiceRestartReport {
                unit,
                exit_status: 3,
            })
        })
    }

    fn trigger_ab_rollback(&self) -> AssistRpcFuture<'_, AbRollbackReport> {
        self.hit();
        Box::pin(async {
            Ok(AbRollbackReport {
                from_slot: "a".to_owned(),
                to_slot: "b".to_owned(),
                reboot_requested: true,
            })
        })
    }

    fn dr_status(&self) -> AssistRpcFuture<'_, DrStatusReport> {
        self.hit();
        Box::pin(async {
            Err(zetik_assist::AssistError::Protocol(
                "DR archive store unreachable".to_owned(),
            ))
        })
    }
}

/// Handler with an optional appliance and an optional audit sink.
struct Level3Handler {
    appliance: Option<Arc<FakeAppliance>>,
    audit: Option<Arc<Mutex<Vec<Level3ActionRecord>>>>,
}

impl AssistRpcHandler for Level3Handler {
    fn get_logs(&self, _limit: usize) -> AssistRpcFuture<'_, Vec<String>> {
        Box::pin(async { Ok(vec!["daemon".to_owned()]) })
    }

    fn get_recent_jobs(&self, _limit: usize) -> AssistRpcFuture<'_, Vec<serde_json::Value>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn query_printer_status(&self, _id: String) -> AssistRpcFuture<'_, serde_json::Value> {
        Box::pin(async { Ok(serde_json::Value::Null) })
    }

    fn render_preview(
        &self,
        _template_id: String,
        _variables: BTreeMap<String, String>,
    ) -> AssistRpcFuture<'_, (String, u32, u32)> {
        Box::pin(async { Ok((String::new(), 1, 1)) })
    }

    fn replay_on_simulator(
        &self,
        _payload_zpl: String,
        _label_count: usize,
    ) -> AssistRpcFuture<'_, (bool, String)> {
        Box::pin(async { Ok((true, String::new())) })
    }

    fn appliance(&self) -> Option<&dyn ApplianceMaintenance> {
        self.appliance
            .as_deref()
            .map(|a| a as &dyn ApplianceMaintenance)
    }

    fn record_level3_action(&self, record: Level3ActionRecord) -> AssistRpcFuture<'_, ()> {
        match &self.audit {
            Some(sink) => {
                sink.lock().expect("audit lock").push(record);
                Box::pin(async { Ok(()) })
            }
            None => {
                Box::pin(async { Err(zetik_assist::AssistError::Protocol("no sink".to_owned())) })
            }
        }
    }
}

struct Pair {
    relay: RelayServerHandle,
    edge: EdgeAssistSessionHandle,
    support: SupportAssistClient,
}

async fn pair(level: AssistLevel, handler: Level3Handler) -> Pair {
    let (relay, tls) = spawn_test_relay().await;
    let endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay.local_addr().port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: tls,
        proxy: None,
    };
    let edge_sk = Arc::new(CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge"));
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support");
    let code = RendezvousCode::generate().expect("code");
    let edge = start_edge_assist_session(
        EdgeAssistConfig {
            session_id: "sess-level3".to_owned(),
            code: code.to_string(),
            level,
            relay: endpoint.clone(),
            edge_signing_key: edge_sk.clone(),
            authorized_support_keys: vec![support_sk.verifying_key()],
        },
        Arc::new(handler),
    )
    .await
    .expect("edge session");
    let support = SupportAssistClient::connect(
        &endpoint,
        code.as_str(),
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .await
    .expect("support connect");
    Pair {
        relay,
        edge,
        support,
    }
}

fn unit(name: &str) -> ZetikUnitName {
    ZetikUnitName::parse(name).expect("unit")
}

fn digest(response: &AssistRpcResponse) -> String {
    compute_content_hash(serde_json::to_vec(response).expect("json")).to_string()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one session drives all six Level-3 RPCs end to end"
)]
async fn level3_session_runs_all_six_rpcs_and_audits_each_one() {
    let appliance = Arc::new(FakeAppliance::default());
    let audit = Arc::new(Mutex::new(Vec::new()));
    let Pair {
        relay,
        edge,
        mut support,
    } = pair(
        AssistLevel::Level3,
        Level3Handler {
            appliance: Some(appliance.clone()),
            audit: Some(audit.clone()),
        },
    )
    .await;

    let slots = support
        .call_rpc(AssistRpcRequest::GetSlotStatus)
        .await
        .expect("slot status");
    assert!(
        matches!(&slots, AssistRpcResponse::SlotStatus { report } if report.active_slot == "a")
    );

    let logs = support
        .call_rpc(AssistRpcRequest::GetUnitLogs {
            unit: unit("zetik-edge.service"),
            max_lines: LogLineLimit::new(50).expect("lines"),
            max_bytes: LogByteLimit::new(100_000).expect("bytes"),
        })
        .await
        .expect("unit logs");
    let AssistRpcResponse::UnitLogs { report } = &logs else {
        panic!("unexpected {logs:?}");
    };
    assert_eq!(report.lines.len(), 50);
    assert!(report.truncated);
    assert_eq!(
        report.lines.last().map(String::as_str),
        Some("zetik-edge.service line 1999")
    );

    let host = support
        .call_rpc(AssistRpcRequest::GetHostDiagnostics)
        .await
        .expect("host diagnostics");
    assert!(
        matches!(&host, AssistRpcResponse::HostDiagnostics { report } if report.ntp.synchronized)
    );

    let restart = support
        .call_rpc(AssistRpcRequest::RestartZetikService {
            unit: unit("zetik-edge.service"),
        })
        .await
        .expect("restart");
    assert!(
        matches!(&restart, AssistRpcResponse::ServiceRestarted { report } if report.exit_status == 3)
    );

    let rollback = support
        .call_rpc(AssistRpcRequest::TriggerAbRollback)
        .await
        .expect("rollback");
    assert!(
        matches!(&rollback, AssistRpcResponse::AbRollback { report } if report.reboot_requested)
    );

    let dr = support
        .call_rpc(AssistRpcRequest::CheckDrStatus)
        .await
        .expect("dr status");
    assert!(matches!(&dr, AssistRpcResponse::Error { code, .. } if code == "handler_error"));

    let records = audit.lock().expect("audit").clone();
    let summary: Vec<(&str, Option<&str>, i32)> = records
        .iter()
        .map(|r| (r.rpc.as_str(), r.target.as_deref(), r.exit_status))
        .collect();
    assert_eq!(
        summary,
        [
            ("get_slot_status", None, 0),
            ("get_unit_logs", Some("zetik-edge.service"), 0),
            ("get_host_diagnostics", None, 0),
            ("restart_zetik_service", Some("zetik-edge.service"), 3),
            ("trigger_ab_rollback", None, 0),
            ("check_dr_status", None, 1),
        ]
    );
    for (record, response) in records
        .iter()
        .zip([&slots, &logs, &host, &restart, &rollback, &dr])
    {
        assert_eq!(record.output_sha512, digest(response));
        assert_eq!(record.output_sha512.len(), 128);
        assert_eq!(
            record.output_bytes,
            u64::try_from(serde_json::to_vec(response).expect("json").len()).expect("len")
        );
    }

    let ended = edge.kill(TerminationReason::KillSwitch).await;
    assert_eq!(ended.level, AssistLevel::Level3);
    assert!(
        ended
            .resources_read
            .iter()
            .any(|r| r == "rpc:restart_zetik_service:zetik-edge.service")
    );
    let calls_at_kill = appliance.calls.load(Ordering::SeqCst);
    assert_eq!(calls_at_kill, 6);
    assert!(
        support
            .call_rpc(AssistRpcRequest::GetSlotStatus)
            .await
            .is_err(),
        "Kill Switch must sever the tunnel"
    );
    assert_eq!(appliance.calls.load(Ordering::SeqCst), calls_at_kill);
    relay.shutdown().await;
}

#[tokio::test]
async fn level3_rpcs_are_forbidden_in_a_level1_session() {
    let appliance = Arc::new(FakeAppliance::default());
    let audit = Arc::new(Mutex::new(Vec::new()));
    let Pair {
        relay,
        edge,
        mut support,
    } = pair(
        AssistLevel::Level1,
        Level3Handler {
            appliance: Some(appliance.clone()),
            audit: Some(audit.clone()),
        },
    )
    .await;
    let response = support
        .call_rpc(AssistRpcRequest::TriggerAbRollback)
        .await
        .expect("typed error");
    assert!(matches!(&response, AssistRpcResponse::Error { code, .. } if code == "forbidden"));
    assert_eq!(appliance.calls.load(Ordering::SeqCst), 0);
    assert!(audit.lock().expect("audit").is_empty());
    let _ = edge.kill(TerminationReason::KillSwitch).await;
    relay.shutdown().await;
}

#[tokio::test]
async fn level3_without_appliance_answers_unavailable() {
    let Pair {
        relay,
        edge,
        mut support,
    } = pair(
        AssistLevel::Level3,
        Level3Handler {
            appliance: None,
            audit: Some(Arc::new(Mutex::new(Vec::new()))),
        },
    )
    .await;
    let response = support
        .call_rpc(AssistRpcRequest::GetSlotStatus)
        .await
        .expect("typed error");
    assert!(matches!(&response, AssistRpcResponse::Error { code, .. } if code == "unavailable"));
    let _ = edge.kill(TerminationReason::KillSwitch).await;
    relay.shutdown().await;
}

#[tokio::test]
async fn level3_output_is_withheld_when_the_audit_fails() {
    let Pair {
        relay,
        edge,
        mut support,
    } = pair(
        AssistLevel::Level3,
        Level3Handler {
            appliance: Some(Arc::new(FakeAppliance::default())),
            audit: None,
        },
    )
    .await;
    let response = support
        .call_rpc(AssistRpcRequest::GetHostDiagnostics)
        .await
        .expect("typed error");
    assert!(matches!(&response, AssistRpcResponse::Error { code, .. } if code == "audit_failed"));
    let _ = edge.kill(TerminationReason::KillSwitch).await;
    relay.shutdown().await;
}
