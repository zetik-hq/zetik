//! Level-3 tele-maintenance protocol: wire format, allowlists, and authorization policy.

// Rust guideline compliant 2026-12-12

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr};

use serde_json::json;
use zetik_assist::{
    AbRollbackReport, ApplianceMaintenance, AssistError, AssistLevel, AssistRpcRequest,
    AssistRpcResponse, DrStatusReport, HostDiagnosticsReport, Level3ActionRecord, LogByteLimit,
    LogLineLimit, MAX_UNIT_LOG_BYTES, MAX_UNIT_LOG_LINES, RESTARTABLE_ZETIK_UNITS,
    ServiceRestartReport, SlotStatusReport, UnitLogReport, ZetikUnitName, authorize_rpc,
    clamp_unit_log_lines,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn level3_public_types_are_send_and_sync() {
    assert_send_sync::<ZetikUnitName>();
    assert_send_sync::<LogLineLimit>();
    assert_send_sync::<LogByteLimit>();
    assert_send_sync::<Level3ActionRecord>();
    assert_send_sync::<SlotStatusReport>();
    assert_send_sync::<UnitLogReport>();
    assert_send_sync::<HostDiagnosticsReport>();
    assert_send_sync::<ServiceRestartReport>();
    assert_send_sync::<AbRollbackReport>();
    assert_send_sync::<DrStatusReport>();
    assert_send_sync::<zetik_assist::DiskUsage>();
    assert_send_sync::<zetik_assist::MountStatus>();
    assert_send_sync::<zetik_assist::NetworkInterfaceStatus>();
    assert_send_sync::<zetik_assist::NtpStatus>();
    assert_send_sync::<zetik_assist::SlotEntryStatus>();
    assert_send_sync::<Box<dyn ApplianceMaintenance>>();
}

fn unit(name: &str) -> ZetikUnitName {
    ZetikUnitName::parse(name).expect("valid unit name")
}

fn level2() -> AssistLevel {
    AssistLevel::Level2 {
        allowed_printer_ip: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
        allowed_printer_port: 9100,
    }
}

#[test]
fn level3_serializes_to_a_stable_tag() {
    let level = AssistLevel::Level3;
    assert_eq!(
        serde_json::to_value(level).expect("serialize"),
        json!({"level": "level3"})
    );
    let back: AssistLevel = serde_json::from_value(json!({"level": "level3"})).expect("parse");
    assert_eq!(back, AssistLevel::Level3);
    assert_eq!(level.as_str(), "level3");
}

#[test]
fn every_level3_request_round_trips_with_a_fixed_wire_form() {
    let cases = [
        (
            AssistRpcRequest::GetSlotStatus,
            json!({"method": "get_slot_status"}),
        ),
        (
            AssistRpcRequest::GetUnitLogs {
                unit: unit("zetik-edge.service"),
                max_lines: LogLineLimit::new(200).expect("lines"),
                max_bytes: LogByteLimit::new(4096).expect("bytes"),
            },
            json!({
                "method": "get_unit_logs",
                "unit": "zetik-edge.service",
                "max_lines": 200,
                "max_bytes": 4096
            }),
        ),
        (
            AssistRpcRequest::GetHostDiagnostics,
            json!({"method": "get_host_diagnostics"}),
        ),
        (
            AssistRpcRequest::RestartZetikService {
                unit: unit("zetik-edge.service"),
            },
            json!({"method": "restart_zetik_service", "unit": "zetik-edge.service"}),
        ),
        (
            AssistRpcRequest::TriggerAbRollback,
            json!({"method": "trigger_ab_rollback"}),
        ),
        (
            AssistRpcRequest::CheckDrStatus,
            json!({"method": "check_dr_status"}),
        ),
    ];
    for (request, wire) in cases {
        assert_eq!(serde_json::to_value(&request).expect("serialize"), wire);
        let back: AssistRpcRequest = serde_json::from_value(wire).expect("parse");
        assert_eq!(back, request);
    }
}

#[test]
fn level3_method_names_match_the_spec() {
    let names: Vec<&str> = [
        AssistRpcRequest::GetSlotStatus,
        AssistRpcRequest::GetHostDiagnostics,
        AssistRpcRequest::TriggerAbRollback,
        AssistRpcRequest::CheckDrStatus,
    ]
    .iter()
    .map(AssistRpcRequest::method_name)
    .collect();
    assert_eq!(
        names,
        [
            "get_slot_status",
            "get_host_diagnostics",
            "trigger_ab_rollback",
            "check_dr_status"
        ]
    );
    assert!(AssistRpcRequest::CheckDrStatus.is_level3());
    assert!(!AssistRpcRequest::GetLogs { limit: 1 }.is_level3());
}

#[test]
fn unit_names_outside_the_zetik_grammar_are_rejected() {
    for bad in [
        "",
        "sshd.service",
        "zetik-edge",
        "zetik-edge.socket",
        "zetik-.service",
        "Zetik-edge.service",
        "zetik-edge.service; rm -rf /",
        "zetik-edge$(id).service",
        "zetik-edge`id`.service",
        "zetik-edge|cat.service",
        "zetik-edge&.service",
        "zetik-edge .service",
        "zetik-edge\n.service",
        "zetik-edge@1.service",
        "../zetik-edge.service",
        "/etc/zetik-edge.service",
        "zetik-edge/../../x.service",
        "zetik-edge*.service",
    ] {
        assert!(ZetikUnitName::parse(bad).is_err(), "accepted {bad:?}");
        let wire = json!({"method": "restart_zetik_service", "unit": bad});
        assert!(
            serde_json::from_value::<AssistRpcRequest>(wire).is_err(),
            "deserialized {bad:?}"
        );
    }
    let long = format!("zetik-{}.service", "a".repeat(64));
    assert!(ZetikUnitName::parse(&long).is_err());
    assert!(ZetikUnitName::parse("zetik-edge-enterprise.service").is_ok());
    assert!(ZetikUnitName::parse("zetik-dr-backup.timer").is_ok());
}

#[test]
fn log_limits_outside_the_hard_ceiling_are_rejected() {
    assert!(LogLineLimit::new(0).is_err());
    assert!(LogLineLimit::new(MAX_UNIT_LOG_LINES + 1).is_err());
    assert_eq!(
        LogLineLimit::new(MAX_UNIT_LOG_LINES).expect("max").get(),
        MAX_UNIT_LOG_LINES
    );
    assert!(LogByteLimit::new(0).is_err());
    assert!(LogByteLimit::new(MAX_UNIT_LOG_BYTES + 1).is_err());
    assert_eq!(MAX_UNIT_LOG_LINES, 1000);
    assert_eq!(MAX_UNIT_LOG_BYTES, 256 * 1024);

    for (lines, bytes) in [
        (0, 10),
        (MAX_UNIT_LOG_LINES + 1, 10),
        (10, 0),
        (10, MAX_UNIT_LOG_BYTES + 1),
    ] {
        let wire = json!({
            "method": "get_unit_logs",
            "unit": "zetik-edge.service",
            "max_lines": lines,
            "max_bytes": bytes
        });
        assert!(
            serde_json::from_value::<AssistRpcRequest>(wire).is_err(),
            "accepted lines={lines} bytes={bytes}"
        );
    }
    let negative = json!({
        "method": "get_unit_logs",
        "unit": "zetik-edge.service",
        "max_lines": -1,
        "max_bytes": 10
    });
    assert!(serde_json::from_value::<AssistRpcRequest>(negative).is_err());
}

#[test]
fn clamping_keeps_the_newest_lines_within_both_ceilings() {
    let lines: Vec<String> = (1..=5).map(|i| format!("line-{i}")).collect();
    let (kept, truncated) = clamp_unit_log_lines(
        lines.clone(),
        LogLineLimit::new(3).expect("lines"),
        LogByteLimit::new(1000).expect("bytes"),
    );
    assert_eq!(kept, ["line-3", "line-4", "line-5"]);
    assert!(truncated);

    // Each line costs its length plus one newline byte: "line-N\n" is 7 bytes.
    let (kept, truncated) = clamp_unit_log_lines(
        lines.clone(),
        LogLineLimit::new(10).expect("lines"),
        LogByteLimit::new(14).expect("bytes"),
    );
    assert_eq!(kept, ["line-4", "line-5"]);
    assert!(truncated);

    let (kept, truncated) = clamp_unit_log_lines(
        lines,
        LogLineLimit::new(10).expect("lines"),
        LogByteLimit::new(1000).expect("bytes"),
    );
    assert_eq!(kept.len(), 5);
    assert!(!truncated);

    let (kept, truncated) = clamp_unit_log_lines(
        vec!["é".repeat(10)],
        LogLineLimit::new(10).expect("lines"),
        LogByteLimit::new(6).expect("bytes"),
    );
    assert_eq!(kept, ["éé"]);
    assert!(truncated);
}

#[test]
fn level3_rpcs_require_a_level3_session() {
    let requests = [
        AssistRpcRequest::GetSlotStatus,
        AssistRpcRequest::GetHostDiagnostics,
        AssistRpcRequest::TriggerAbRollback,
        AssistRpcRequest::CheckDrStatus,
        AssistRpcRequest::GetUnitLogs {
            unit: unit("zetik-edge.service"),
            max_lines: LogLineLimit::new(10).expect("lines"),
            max_bytes: LogByteLimit::new(10).expect("bytes"),
        },
        AssistRpcRequest::RestartZetikService {
            unit: unit("zetik-edge.service"),
        },
    ];
    for request in &requests {
        for level in [AssistLevel::Level1, level2()] {
            assert!(
                matches!(
                    authorize_rpc(&level, request),
                    Err(AssistError::Forbidden(_))
                ),
                "{request:?} allowed under {level:?}"
            );
        }
        assert!(authorize_rpc(&AssistLevel::Level3, request).is_ok());
    }
    assert_eq!(
        authorize_rpc(&AssistLevel::Level3, &AssistRpcRequest::GetSlotStatus).expect("label"),
        "rpc:get_slot_status"
    );
    assert_eq!(
        authorize_rpc(
            &AssistLevel::Level3,
            &AssistRpcRequest::RestartZetikService {
                unit: unit("zetik-edge.service")
            }
        )
        .expect("label"),
        "rpc:restart_zetik_service:zetik-edge.service"
    );
}

#[test]
fn level3_sessions_keep_level1_reads_but_not_level2_powers() {
    assert!(
        authorize_rpc(
            &AssistLevel::Level3,
            &AssistRpcRequest::GetLogs { limit: 5 }
        )
        .is_ok()
    );
    let replay = AssistRpcRequest::ReplayOnSimulator {
        payload_zpl: "^XA^XZ".to_owned(),
        label_count: 1,
    };
    assert!(matches!(
        authorize_rpc(&AssistLevel::Level3, &replay),
        Err(AssistError::Forbidden(_))
    ));
    let forward = AssistRpcRequest::OpenPrinterPortForward {
        target_ip: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
        target_port: 9100,
    };
    assert!(matches!(
        authorize_rpc(&AssistLevel::Level3, &forward),
        Err(AssistError::Forbidden(_))
    ));
}

#[test]
fn restart_is_limited_to_the_restartable_allowlist() {
    assert!(RESTARTABLE_ZETIK_UNITS.contains(&"zetik-edge.service"));
    let timer = AssistRpcRequest::RestartZetikService {
        unit: unit("zetik-dr-backup.timer"),
    };
    assert!(matches!(
        authorize_rpc(&AssistLevel::Level3, &timer),
        Err(AssistError::Forbidden(_))
    ));
    let unknown = AssistRpcRequest::RestartZetikService {
        unit: unit("zetik-unknown.service"),
    };
    assert!(matches!(
        authorize_rpc(&AssistLevel::Level3, &unknown),
        Err(AssistError::Forbidden(_))
    ));
}

#[test]
fn every_restartable_unit_ships_in_the_appliance_image() {
    let units = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../os/mkosi/mkosi.extra/usr/lib/systemd/system");
    for name in RESTARTABLE_ZETIK_UNITS {
        assert!(
            units.join(name).is_file(),
            "{name} is restartable but the appliance image does not ship it"
        );
    }
}

#[test]
fn level3_responses_round_trip() {
    let response = AssistRpcResponse::ServiceRestarted {
        report: ServiceRestartReport {
            unit: unit("zetik-edge.service"),
            exit_status: 0,
        },
    };
    let wire = serde_json::to_value(&response).expect("serialize");
    assert_eq!(
        wire,
        json!({
            "kind": "service_restarted",
            "report": {"unit": "zetik-edge.service", "exit_status": 0}
        })
    );
    let back: AssistRpcResponse = serde_json::from_value(wire).expect("parse");
    assert_eq!(back, response);
}
