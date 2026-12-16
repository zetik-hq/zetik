//! `zetik-os`: stage `.zos` updates, prepare and assess boots, report slot state.
//!
//! ```text
//! zetik-os --machine <dir> [--edge <addr:port>] <command>
//!
//! commands:
//!   update --trust-root <key-file> --inbox <dir> <bundle-name>
//!   boot-prepare
//!   boot-assess
//!   slot-status
//! ```
//!
//! The machine directory is a `FileApplianceHost` tree. Exit codes: `0` on
//! success, `1` on any error, `2` when boot assessment asked for a rollback.

// Rust guideline compliant 2026-12-12

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use zetik_crypto::CompositeVerifyingKey;
use zetik_os::{
    AssessmentOutcome, BootAssessor, BootPreparation, EdgeEndpoint, FileApplianceHost,
    FileHostConfig, OsArch, OsEdition, OsError, OsUpdater, PendingUpdate, SlotStatus, prepare_boot,
};

const USAGE: &str = "usage: zetik-os --machine <dir> [--edge <addr:port>] <command>
commands:
  update --trust-root <key-file> --inbox <dir> [--edition <community|enterprise>] <bundle-name>
  boot-prepare
  boot-assess
  slot-status";

/// Largest accepted trust root key file.
const MAX_TRUST_ROOT_BYTES: u64 = 64 * 1024;

enum Command {
    Update {
        trust_root: PathBuf,
        inbox: PathBuf,
        edition: OsEdition,
        bundle: PathBuf,
    },
    BootPrepare,
    BootAssess,
    SlotStatus,
}

struct Cli {
    machine: PathBuf,
    edge: Option<SocketAddr>,
    command: Command,
}

fn main() -> ExitCode {
    let cli = match parse(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("zetik-os: {message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("zetik-os: {err}");
            ExitCode::FAILURE
        }
    }
}

fn parse(args: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut machine = None;
    let mut edge = None;
    let mut trust_root = None;
    let mut inbox = None;
    let mut edition = OsEdition::Community;
    let mut positional = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--machine" => machine = Some(PathBuf::from(value("--machine")?)),
            "--edge" => {
                let raw = value("--edge")?;
                edge = Some(
                    raw.parse::<SocketAddr>()
                        .map_err(|err| format!("--edge `{raw}`: {err}"))?,
                );
            }
            "--trust-root" => trust_root = Some(PathBuf::from(value("--trust-root")?)),
            "--inbox" => inbox = Some(PathBuf::from(value("--inbox")?)),
            "--edition" => {
                let raw = value("--edition")?;
                edition = OsEdition::parse(&raw)
                    .ok_or_else(|| format!("--edition `{raw}` is not community or enterprise"))?;
            }
            "-h" | "--help" => return Err("help requested".to_owned()),
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            _ => positional.push(arg),
        }
    }
    let machine = machine.ok_or("--machine is required")?;
    let mut positional = positional.into_iter();
    let command = match positional.next().as_deref() {
        Some("update") => Command::Update {
            trust_root: trust_root.ok_or("update needs --trust-root")?,
            inbox: inbox.ok_or("update needs --inbox")?,
            edition,
            bundle: PathBuf::from(positional.next().ok_or("update needs a bundle name")?),
        },
        Some("boot-prepare") => Command::BootPrepare,
        Some("boot-assess") => Command::BootAssess,
        Some("slot-status") => Command::SlotStatus,
        Some(other) => return Err(format!("unknown command {other}")),
        None => return Err("missing command".to_owned()),
    };
    if let Some(extra) = positional.next() {
        return Err(format!("unexpected argument {extra}"));
    }
    Ok(Cli {
        machine,
        edge,
        command,
    })
}

fn run(cli: Cli) -> Result<ExitCode, OsError> {
    let mut config = FileHostConfig::default();
    if let Some(addr) = cli.edge {
        config.edge_endpoint = EdgeEndpoint::new(addr)?;
    }
    let host = FileApplianceHost::create(&cli.machine, config)?;
    match cli.command {
        Command::Update {
            trust_root,
            inbox,
            edition,
            bundle,
        } => {
            let raw = zetik_os::read_bounded(&trust_root, MAX_TRUST_ROOT_BYTES, "trust root")?;
            let root =
                CompositeVerifyingKey::from_bytes(&raw).map_err(|err| OsError::InvalidValue {
                    what: "trust root",
                    reason: err.to_string(),
                })?;
            let arch = OsArch::current().ok_or_else(|| OsError::InvalidValue {
                what: "architecture",
                reason: format!("{} has no Zetik OS images", std::env::consts::ARCH),
            })?;
            let staged = OsUpdater::new(&host, root, arch)
                .with_edition(edition)
                .stage(&inbox, &bundle)?;
            println!(
                "staged {} into slot {}; snapshot {} (schema {}); reboot requested",
                staged.version, staged.slot, staged.snapshot, staged.snapshot_schema
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::BootPrepare => {
            let line = match prepare_boot(&host)? {
                BootPreparation::NothingToDo => "nothing to prepare",
                BootPreparation::KeptDatabase => "fallback boot: kept the edge database",
                BootPreparation::RestoredSnapshot => {
                    "fallback boot: restored the pre-update database snapshot"
                }
            };
            println!("{line}");
            Ok(ExitCode::SUCCESS)
        }
        Command::BootAssess if PendingUpdate::load(&host)?.is_none() => {
            println!("no update pending");
            Ok(ExitCode::SUCCESS)
        }
        Command::BootAssess => match BootAssessor::for_edge(&host)?.assess()? {
            AssessmentOutcome::NothingPending => {
                println!("no update pending");
                Ok(ExitCode::SUCCESS)
            }
            AssessmentOutcome::AwaitingReboot => {
                println!("update staged; waiting for the reboot into the new slot");
                Ok(ExitCode::SUCCESS)
            }
            AssessmentOutcome::Blessed { slot, version } => {
                println!("blessed {version} on slot {slot}");
                Ok(ExitCode::SUCCESS)
            }
            AssessmentOutcome::RollbackRequested { reason } => {
                println!("assessment failed, rollback reboot requested: {reason}");
                Ok(ExitCode::from(2))
            }
            AssessmentOutcome::RolledBack {
                failed_slot,
                restored,
            } => {
                println!("rolled back from slot {failed_slot}; snapshot restored: {restored}");
                Ok(ExitCode::SUCCESS)
            }
        },
        Command::SlotStatus => {
            print!("{}", SlotStatus::read(&host)?.render());
            Ok(ExitCode::SUCCESS)
        }
    }
}
