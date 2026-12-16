//! Every public `zetik-os` type is Send + Sync, so hosts can cross threads.

use zetik_os::{
    AssessmentOutcome, BootAssessor, BootCounter, BootEntry, BootPreparation, BundleRejection,
    EdgeClient, EdgeEndpoint, EdgeHealthProbe, EdgeResponse, EdgeSelfTestProbe, EdgeUpdateLedger,
    FileApplianceHost, FileHostConfig, OsArch, OsEdition, OsError, OsUpdateManifest, OsUpdater,
    PendingUpdate, RebootReason, SlotId, SlotPartition, SlotReport, SlotStatus, StagedUpdate,
    SystemAssessmentClock, UpdateEvent, UpdateEventKind, VerifiedZos, ZosLimits, ZosPayload,
    ZosPayloads, ZosVerifier,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<BootCounter>();
    assert_send_sync::<BootEntry>();
    assert_send_sync::<EdgeClient>();
    assert_send_sync::<EdgeEndpoint>();
    assert_send_sync::<EdgeResponse>();
    assert_send_sync::<FileApplianceHost>();
    assert_send_sync::<FileHostConfig>();
    assert_send_sync::<OsError>();
    assert_send_sync::<RebootReason>();
    assert_send_sync::<SlotId>();
    assert_send_sync::<SlotPartition>();
    assert_send_sync::<Box<dyn zetik_os::ApplianceHost>>();
    assert_send_sync::<BundleRejection>();
    assert_send_sync::<OsArch>();
    assert_send_sync::<OsEdition>();
    assert_send_sync::<OsUpdateManifest>();
    assert_send_sync::<VerifiedZos>();
    assert_send_sync::<ZosLimits>();
    assert_send_sync::<ZosPayload>();
    assert_send_sync::<ZosPayloads<'static>>();
    assert_send_sync::<ZosVerifier>();
    assert_send_sync::<OsUpdater<'static>>();
    assert_send_sync::<PendingUpdate>();
    assert_send_sync::<StagedUpdate>();
    assert_send_sync::<zetik_os::OperatorRollback>();
    assert_send_sync::<AssessmentOutcome>();
    assert_send_sync::<BootAssessor<'static>>();
    assert_send_sync::<BootPreparation>();
    assert_send_sync::<EdgeHealthProbe>();
    assert_send_sync::<EdgeSelfTestProbe>();
    assert_send_sync::<EdgeUpdateLedger>();
    assert_send_sync::<SystemAssessmentClock>();
    assert_send_sync::<UpdateEvent>();
    assert_send_sync::<UpdateEventKind>();
    assert_send_sync::<SlotReport>();
    assert_send_sync::<SlotStatus>();
}

#[test]
fn network_public_types_are_send_and_sync() {
    use zetik_os as os;
    assert_send_sync::<os::Addressing>();
    assert_send_sync::<os::AddressingMode>();
    assert_send_sync::<os::HttpProxy>();
    assert_send_sync::<os::IpCidr>();
    assert_send_sync::<os::NetworkForm>();
    assert_send_sync::<os::NetworkSettings>();
}

#[test]
fn console_public_types_are_send_and_sync() {
    use zetik_os as os;
    assert_send_sync::<os::Console>();
    assert_send_sync::<os::ConsoleConfig>();
    assert_send_sync::<os::ConsoleScreen>();
}

#[test]
fn dr_public_types_are_send_and_sync() {
    use zetik_os as os;
    assert_send_sync::<os::DrBackupReport>();
    assert_send_sync::<os::DrBundle>();
    assert_send_sync::<os::DrError>();
    assert_send_sync::<os::DrExportLocation>();
    assert_send_sync::<os::DrExportReceipt>();
    assert_send_sync::<os::DrExportTarget>();
    assert_send_sync::<os::DrHealth>();
    assert_send_sync::<os::DrKeygenOutcome>();
    assert_send_sync::<os::DrLayout>();
    assert_send_sync::<os::DrLimits>();
    assert_send_sync::<os::DrPublicKey>();
    assert_send_sync::<os::DrRecoveryKey>();
    assert_send_sync::<os::DrRecoveryKeyText>();
    assert_send_sync::<os::DrRestoreReport>();
    assert_send_sync::<os::DrSnapshotInfo>();
    assert_send_sync::<os::DrStatus>();
    assert_send_sync::<os::S3ObjectLockTarget>();
    assert_send_sync::<os::S3PutReceipt>();
    assert_send_sync::<os::StdRestoreSwapFs>();
    assert_send_sync::<os::ZdrContents>();
    assert_send_sync::<os::ZdrHeader>();
}

#[test]
fn ova_public_types_are_send_and_sync() {
    use zetik_os as os;
    assert_send_sync::<os::OvaReport>();
    assert_send_sync::<os::OvaSummary>();
    assert_send_sync::<os::OvfSpec>();
    assert_send_sync::<os::VmdkInfo>();
}

#[test]
fn release_public_types_are_send_and_sync() {
    use zetik_os as os;
    assert_send_sync::<os::ReleaseSealOptions>();
    assert_send_sync::<os::ReleaseSealReport>();
    assert_send_sync::<os::ReleaseVerifyOptions>();
    assert_send_sync::<os::ReleaseVerifyReport>();
}
