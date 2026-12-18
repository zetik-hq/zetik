//! Integration tests for the neutral OT Bridge ports, DTOs and capability gates (EPIC 4.1).

// Rust guideline compliant 2026-12-13

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and end-to-end assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU8;
use std::str::FromStr as _;
use std::sync::Arc;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CODER_DISPATCHED_EVENT_TYPE, CommunityEntitlementProvider, DisabledOtBridgePort,
    EdgeCapability, EdgeError, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    EntitlementProvider, GradeCAction, IsoGrade, IsoStandard, IsoSubGrades, ManualClock,
    OtBridgePort, OtBridgeStatus, OtCoderState, OtCoderStatus, OtLineStatus,
    PLC_LINE_STOP_EVENT_TYPE, PlcHandshakeProfile, PlcLabelVariable, PlcProtocol,
    VISION_GRADED_EVENT_TYPE, VISION_REJECTED_EVENT_TYPE, VisionCameraVendor,
    VisionEscalationPolicy, VisionGradeReport, require_capability,
};

const T0_MS: i64 = 1_760_000_000_000;
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const OT_CAPABILITIES: [EdgeCapability; 4] = [
    EdgeCapability::OtPlcConnectors,
    EdgeCapability::VisionClosedLoop,
    EdgeCapability::InlineCoders,
    EdgeCapability::EnterpriseErp,
];

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn ot_public_types_are_send_and_sync() {
    assert_send_sync::<IsoGrade>();
    assert_send_sync::<IsoStandard>();
    assert_send_sync::<IsoSubGrades>();
    assert_send_sync::<VisionGradeReport>();
    assert_send_sync::<GradeCAction>();
    assert_send_sync::<VisionEscalationPolicy>();
    assert_send_sync::<VisionCameraVendor>();
    assert_send_sync::<PlcProtocol>();
    assert_send_sync::<PlcLabelVariable>();
    assert_send_sync::<PlcHandshakeProfile>();
    assert_send_sync::<OtBridgeStatus>();
    assert_send_sync::<OtLineStatus>();
    assert_send_sync::<OtCoderState>();
    assert_send_sync::<OtCoderStatus>();
    assert_send_sync::<DisabledOtBridgePort>();
    assert_send_sync::<Arc<dyn OtBridgePort>>();
}

#[test]
fn ledger_event_types_match_the_spec_names() {
    assert_eq!(VISION_GRADED_EVENT_TYPE, "VISION_GRADED");
    assert_eq!(VISION_REJECTED_EVENT_TYPE, "VISION_REJECTED");
    assert_eq!(PLC_LINE_STOP_EVENT_TYPE, "PLC_LINE_STOP");
    assert_eq!(CODER_DISPATCHED_EVENT_TYPE, "CODER_DISPATCHED");
}

#[test]
fn iso_grades_carry_integer_tenths() {
    let expected = [
        (IsoGrade::A, 40, "A"),
        (IsoGrade::B, 30, "B"),
        (IsoGrade::C, 20, "C"),
        (IsoGrade::D, 10, "D"),
        (IsoGrade::F, 0, "F"),
    ];
    for (grade, tenths, letter) in expected {
        assert_eq!(grade.tenths(), tenths);
        assert_eq!(grade.as_str(), letter);
        assert_eq!(IsoGrade::from_str(letter).expect("letter parses"), grade);
    }
    assert!(IsoGrade::from_str("E").is_err());
    assert!(IsoGrade::from_str("a").is_err());
}

#[test]
fn iso_grade_from_tenths_follows_the_iso_letter_bands() {
    let bands = [
        (40, IsoGrade::A),
        (35, IsoGrade::A),
        (34, IsoGrade::B),
        (25, IsoGrade::B),
        (24, IsoGrade::C),
        (15, IsoGrade::C),
        (14, IsoGrade::D),
        (5, IsoGrade::D),
        (4, IsoGrade::F),
        (0, IsoGrade::F),
    ];
    for (tenths, grade) in bands {
        assert_eq!(
            IsoGrade::from_tenths(tenths).expect("in range"),
            grade,
            "{tenths}"
        );
    }
    assert!(matches!(
        IsoGrade::from_tenths(41),
        Err(EdgeError::BadRequest(_))
    ));
}

#[test]
fn only_grades_d_and_f_reject_the_carton() {
    assert!(!IsoGrade::A.is_reject());
    assert!(!IsoGrade::B.is_reject());
    assert!(!IsoGrade::C.is_reject());
    assert!(IsoGrade::D.is_reject());
    assert!(IsoGrade::F.is_reject());
    assert!(IsoGrade::C.is_drift_warning());
    assert!(!IsoGrade::B.is_drift_warning());
}

#[test]
fn vision_grade_report_serializes_grades_as_letters() {
    let report = VisionGradeReport {
        standard: IsoStandard::Iso15415,
        overall: IsoGrade::B,
        decoded: "(01)03760000000017".to_owned(),
        sub_grades: IsoSubGrades {
            symbol_contrast: Some(IsoGrade::A),
            modulation: Some(IsoGrade::B),
            ..IsoSubGrades::default()
        },
    };
    let json = serde_json::to_value(&report).expect("serialize report");
    assert_eq!(json["standard"], "ISO_15415");
    assert_eq!(json["overall"], "B");
    assert_eq!(json["sub_grades"]["symbol_contrast"], "A");
    assert!(json["sub_grades"]["decodability"].is_null());
    let back: VisionGradeReport = serde_json::from_value(json).expect("deserialize report");
    assert_eq!(back, report);
    assert_eq!(IsoStandard::Iso15416.as_str(), "ISO_15416");
}

#[test]
fn default_escalation_policy_warns_on_c_and_fails_over_after_three_rejects() {
    let policy = VisionEscalationPolicy::default();
    assert_eq!(policy.grade_c_action, GradeCAction::WarnOnly);
    assert!(!policy.diverter_enabled);
    assert_eq!(policy.failover_after_consecutive_failures.get(), 3);
    assert!(
        policy.needs_diverter_warning(),
        "no diverter and a threshold above one lets bad cartons through"
    );

    let strict = VisionEscalationPolicy::strict_pharma();
    assert_eq!(strict.failover_after_consecutive_failures.get(), 1);
    assert!(!strict.needs_diverter_warning());

    let diverted = VisionEscalationPolicy {
        diverter_enabled: true,
        ..VisionEscalationPolicy::default()
    };
    assert!(!diverted.needs_diverter_warning());
}

#[test]
fn escalation_policy_round_trips_the_database_codes_and_refuses_a_zero_threshold() {
    assert_eq!(GradeCAction::WarnOnly.as_str(), "WARN_ONLY");
    assert_eq!(GradeCAction::PauseLine.as_str(), "PAUSE_LINE");
    assert_eq!(GradeCAction::EjectCarton.as_str(), "EJECT_CARTON");
    assert_eq!(
        GradeCAction::from_str("EJECT_CARTON").expect("parse"),
        GradeCAction::EjectCarton
    );

    let json = serde_json::json!({
        "grade_c_action": "PAUSE_LINE",
        "diverter_enabled": true,
        "failover_after_consecutive_failures": 2
    });
    let policy: VisionEscalationPolicy = serde_json::from_value(json).expect("policy");
    assert_eq!(policy.grade_c_action, GradeCAction::PauseLine);
    assert_eq!(
        policy.failover_after_consecutive_failures,
        NonZeroU8::new(2).expect("non zero")
    );

    let zero = serde_json::json!({
        "grade_c_action": "WARN_ONLY",
        "diverter_enabled": false,
        "failover_after_consecutive_failures": 0
    });
    assert!(serde_json::from_value::<VisionEscalationPolicy>(zero).is_err());
}

#[test]
fn protocol_and_vendor_codes_match_the_schema_checks() {
    assert_eq!(PlcProtocol::OpcUa.as_str(), "OPC_UA");
    assert_eq!(PlcProtocol::Modbus.as_str(), "MODBUS");
    assert_eq!(PlcProtocol::ModbusServer.as_str(), "MODBUS_SERVER");
    assert_eq!(PlcProtocol::SparkplugB.as_str(), "SPARKPLUG_B");
    assert_eq!(
        PlcProtocol::from_str("MODBUS_SERVER").expect("parse"),
        PlcProtocol::ModbusServer
    );
    assert_eq!(
        PlcProtocol::from_str("SPARKPLUG_B").expect("parse"),
        PlcProtocol::SparkplugB
    );
    assert!(PlcProtocol::from_str("PROFINET").is_err());

    let vendors = [
        (VisionCameraVendor::Cognex, "COGNEX"),
        (VisionCameraVendor::Keyence, "KEYENCE"),
        (VisionCameraVendor::SickColaA, "SICK_COLA_A"),
        (VisionCameraVendor::SickColaB, "SICK_COLA_B"),
        (VisionCameraVendor::Datalogic, "DATALOGIC"),
    ];
    for (vendor, code) in vendors {
        assert_eq!(vendor.as_str(), code);
        assert_eq!(VisionCameraVendor::from_str(code).expect("parse"), vendor);
    }
}

fn sample_profile_json() -> serde_json::Value {
    serde_json::json!({
        "line_id": "line-4",
        "protocol": "OPC_UA",
        "trigger_seq": "ns=2;s=Line4.TriggerSeq",
        "ack_seq": "ns=2;s=Line4.AckSeq",
        "reject_code": "ns=2;s=Line4.RejectCode",
        "line_stop": "ns=2;s=Line4.LineStop",
        "variables": {
            "lot": "ns=2;s=Line4.Lot",
            "gtin": "ns=2;s=Line4.Gtin",
            "expiry": "ns=2;s=Line4.Expiry",
            "serial": "ns=2;s=Line4.Serial",
            "template_id": "ns=2;s=Line4.TemplateId",
            "job_name": "ns=2;s=Line4.JobName"
        }
    })
}

#[test]
fn handshake_profile_parses_and_validates_the_spec_shape() {
    let profile: PlcHandshakeProfile =
        serde_json::from_value(sample_profile_json()).expect("profile parses");
    profile.validate().expect("profile is valid");
    assert_eq!(profile.protocol, PlcProtocol::OpcUa);
    assert_eq!(profile.variables.len(), 6);
    assert_eq!(
        profile
            .variables
            .get(&PlcLabelVariable::Lot)
            .map(String::as_str),
        Some("ns=2;s=Line4.Lot")
    );
}

#[test]
fn handshake_profile_rejects_unknown_variables_and_unsafe_addresses() {
    let mut unknown = sample_profile_json();
    unknown["variables"]["weight"] = serde_json::json!("hr:12");
    assert!(serde_json::from_value::<PlcHandshakeProfile>(unknown).is_err());

    let base: PlcHandshakeProfile =
        serde_json::from_value(sample_profile_json()).expect("profile parses");

    let empty_trigger = PlcHandshakeProfile {
        trigger_seq: "  ".to_owned(),
        ..base.clone()
    };
    assert!(matches!(
        empty_trigger.validate(),
        Err(EdgeError::BadRequest(_))
    ));

    let control_char = PlcHandshakeProfile {
        ack_seq: "hr:10\n".to_owned(),
        ..base.clone()
    };
    assert!(matches!(
        control_char.validate(),
        Err(EdgeError::BadRequest(_))
    ));

    let long_line = PlcHandshakeProfile {
        line_id: "l".repeat(65),
        ..base.clone()
    };
    assert!(matches!(
        long_line.validate(),
        Err(EdgeError::BadRequest(_))
    ));

    let long_address = PlcHandshakeProfile {
        line_stop: "x".repeat(257),
        ..base
    };
    assert!(matches!(
        long_address.validate(),
        Err(EdgeError::BadRequest(_))
    ));
}

#[test]
fn community_refuses_every_ot_capability_naming_enterprise() {
    let community = CommunityEntitlementProvider;
    for capability in OT_CAPABILITIES {
        assert_eq!(capability.required_edition(), "Enterprise");
        let err = require_capability(&community, capability, "OT Bridge")
            .expect_err("Community must refuse OT capabilities");
        let EdgeError::Forbidden(message) = err else {
            panic!("expected Forbidden, got {err:?}");
        };
        assert!(message.contains("Enterprise"), "{message}");
    }
}

#[test]
fn disabled_port_reports_a_stopped_bridge_without_lines() {
    let status = DisabledOtBridgePort.status();
    assert!(!status.enabled);
    assert_eq!(status.lines, Vec::<OtLineStatus>::new());
}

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

#[derive(Debug)]
struct OneLineBridge;

impl OtBridgePort for OneLineBridge {
    fn status(&self) -> OtBridgeStatus {
        OtBridgeStatus {
            enabled: true,
            standby: false,
            lines: vec![OtLineStatus {
                line_id: "line-4".to_owned(),
                protocol: PlcProtocol::Modbus,
                plc_connected: true,
                last_vision_grade: Some(IsoGrade::C),
                consecutive_failures: 0,
                coder: None,
            }],
        }
    }
}

async fn get(addr: SocketAddr, path: &str, auth: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: {auth}\r\n\r\n"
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
    (status, body.to_owned())
}

async fn ot_status_response(configure: impl FnOnce(&mut EdgeServerConfig)) -> (u16, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[41_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("ot-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig::default();
    configure(&mut config);
    let server = EdgeServer::new(store, clock, config).expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let response = get(
        handle.local_addr(),
        "/api/v1/ot/status",
        &format!("Bearer {}", admin.api_key),
    )
    .await;
    handle.shutdown().await;
    response
}

#[tokio::test]
async fn community_edge_answers_403_naming_enterprise_on_the_ot_status_route() {
    let (status, body) = ot_status_response(|_| {}).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("Enterprise"), "{body}");
}

#[tokio::test]
async fn enterprise_edge_reports_the_injected_bridge_status() {
    let (status, body) = ot_status_response(|config| {
        config.entitlement = Arc::new(EnterpriseEntitlement);
        config.ot_bridge = Arc::new(OneLineBridge);
    })
    .await;
    assert_eq!(status, 200, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(json["enabled"], true);
    assert_eq!(json["lines"][0]["line_id"], "line-4");
    assert_eq!(json["lines"][0]["protocol"], "MODBUS");
    assert_eq!(json["lines"][0]["last_vision_grade"], "C");
}

#[tokio::test]
async fn enterprise_edge_without_a_bridge_reports_it_disabled() {
    let (status, body) = ot_status_response(|config| {
        config.entitlement = Arc::new(EnterpriseEntitlement);
    })
    .await;
    assert_eq!(status, 200, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(json["enabled"], false);
    assert_eq!(json["lines"], serde_json::json!([]));
}
