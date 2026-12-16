//! `zetik-dr`: DR Recovery Keypair, `.zdr` backup, restore, and status CLI.
//!
//! The S3 secret access key is read from the `ZETIK_DR_S3_SECRET_ACCESS_KEY`
//! environment variable, never from the command line.

// Rust guideline compliant 2026-12-12

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use zetik_os::{
    DrError, DrExportLocation, DrExportTarget, DrHealth, DrLayout, S3ObjectLockTarget, dr_backup,
    dr_keygen, load_dr_public_key, load_dr_status, read_recovery_key_file, restore_zdr,
    verify_recovery_key_export,
};

/// Default appliance state root.
const DEFAULT_STATE_ROOT: &str = "/var/lib/zetik";

/// Environment variable holding the S3 secret access key.
const S3_SECRET_ENV: &str = "ZETIK_DR_S3_SECRET_ACCESS_KEY";

/// Shortest allowed interval between scheduled exports.
const MIN_INTERVAL_SECS: u64 = 60;

/// Opt-in to S3 uploads over unencrypted HTTP.
const S3_INSECURE_HTTP: &str = "s3-insecure-http";

/// Options that take no value.
const SWITCHES: &[&str] = &[S3_INSECURE_HTTP];

const USAGE: &str = "\
Usage: zetik-dr [--state-root DIR] <command> [options]

Commands:
  keygen --export PATH          Generate the DR Recovery Keypair; keep only the public key
  verify-key --key PATH         Check an offline key export against the installed public key
  backup --to DIR               Export a .zdr archive to a local or mounted directory
  backup --s3-endpoint URL --s3-bucket NAME --s3-region REGION --s3-access-key-id ID
         --s3-insecure-http [--s3-prefix P] [--s3-retain-days N]
                                Export to an S3 Object Lock bucket over plain HTTP
                                (secret from ZETIK_DR_S3_SECRET_ACCESS_KEY)
         [--interval-secs N]    Repeat the export every N seconds (scheduled mode)
         [--source-version V]   Version recorded in the archive header
  restore --archive PATH --key PATH [--target DIR]
                                Restore an archive onto DIR (default: the state root)
  status                        Print the DR export status
";

#[derive(Debug, Default)]
struct Cli {
    state_root: PathBuf,
    command: String,
    options: Vec<(String, String)>,
}

impl Cli {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut cli = Self {
            state_root: PathBuf::from(DEFAULT_STATE_ROOT),
            ..Self::default()
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "-h" || arg == "--help" {
                return Err(String::new());
            }
            if let Some(flag) = arg.strip_prefix("--") {
                if SWITCHES.contains(&flag) {
                    cli.options.push((flag.to_owned(), String::new()));
                    continue;
                }
                let value = args
                    .next()
                    .ok_or_else(|| format!("--{flag} needs a value"))?;
                if flag == "state-root" && cli.command.is_empty() {
                    cli.state_root = PathBuf::from(value);
                } else {
                    cli.options.push((flag.to_owned(), value));
                }
            } else if cli.command.is_empty() {
                cli.command = arg;
            } else {
                return Err(format!("unexpected argument {arg:?}"));
            }
        }
        if cli.command.is_empty() {
            return Err("missing command".to_owned());
        }
        Ok(cli)
    }

    fn opt(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(flag, _)| flag == name)
            .map(|(_, value)| value.as_str())
    }

    fn required(&self, name: &str) -> Result<&str, String> {
        self.opt(name)
            .ok_or_else(|| format!("--{name} is required"))
    }

    fn check_known(&self, known: &[&str]) -> Result<(), String> {
        match self
            .options
            .iter()
            .find(|(flag, _)| !known.contains(&flag.as_str()))
        {
            Some((flag, _)) => Err(format!("unknown option --{flag} for {}", self.command)),
            None => Ok(()),
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn dr_failure(err: &DrError) -> String {
    format!("error: {err}")
}

fn keygen(cli: &Cli) -> Result<(), String> {
    cli.check_known(&["export"])?;
    let export = PathBuf::from(cli.required("export")?);
    let outcome = dr_keygen(&cli.state_root, &export).map_err(|e| dr_failure(&e))?;
    println!("recovery key id: {}", outcome.public_key.key_id());
    println!(
        "public key installed: {}",
        outcome.public_key_path.display()
    );
    println!(
        "offline private key written to {}: move it off the appliance now",
        outcome.export_path.display()
    );
    Ok(())
}

fn verify_key(cli: &Cli) -> Result<(), String> {
    cli.check_known(&["key"])?;
    let key = Path::new(cli.required("key")?);
    let public = verify_recovery_key_export(&cli.state_root, key).map_err(|e| dr_failure(&e))?;
    println!("offline export matches installed key {}", public.key_id());
    Ok(())
}

fn export_target(cli: &Cli) -> Result<DrExportTarget, String> {
    if let Some(dir) = cli.opt("to") {
        return Ok(DrExportTarget::Directory(PathBuf::from(dir)));
    }
    let secret = std::env::var(S3_SECRET_ENV)
        .map_err(|_| format!("{S3_SECRET_ENV} must hold the S3 secret access key"))?;
    let mut target = S3ObjectLockTarget::new(
        cli.required("s3-endpoint")?,
        cli.required("s3-bucket")?,
        cli.required("s3-region")?,
        cli.required("s3-access-key-id")?,
        &secret,
    )
    .map_err(|e| dr_failure(&e))?;
    if cli.opt(S3_INSECURE_HTTP).is_none() {
        return Err(format!(
            "S3 export sends the archive over plain HTTP; pass --{S3_INSECURE_HTTP} to accept that"
        ));
    }
    target = target.allow_plain_http();
    if let Some(prefix) = cli.opt("s3-prefix") {
        target = target.with_key_prefix(prefix).map_err(|e| dr_failure(&e))?;
    }
    if let Some(days) = cli.opt("s3-retain-days") {
        let days = days
            .parse::<u32>()
            .map_err(|_| format!("--s3-retain-days {days:?} is not a number"))?;
        target = target.with_retain_days(days).map_err(|e| dr_failure(&e))?;
    }
    Ok(DrExportTarget::S3(target))
}

fn backup_once(cli: &Cli, target: &DrExportTarget, version: &str) -> Result<(), String> {
    let report = dr_backup(
        &cli.state_root,
        &DrLayout::appliance_default(),
        target,
        now_unix_ms(),
        version,
    )
    .map_err(|e| dr_failure(&e))?;
    match &report.receipt.location {
        DrExportLocation::File(path) => {
            println!(
                "exported {} ({} bytes)",
                path.display(),
                report.receipt.bytes
            );
        }
        DrExportLocation::S3Object {
            bucket,
            key,
            retain_until,
        } => println!(
            "exported s3://{bucket}/{key} ({} bytes, locked until {retain_until})",
            report.receipt.bytes
        ),
        other => println!("exported {other:?} ({} bytes)", report.receipt.bytes),
    }
    Ok(())
}

fn backup(cli: &Cli) -> Result<(), String> {
    cli.check_known(&[
        "to",
        "s3-endpoint",
        "s3-bucket",
        "s3-region",
        "s3-access-key-id",
        "s3-prefix",
        "s3-retain-days",
        S3_INSECURE_HTTP,
        "interval-secs",
        "source-version",
    ])?;
    let target = export_target(cli)?;
    let version = cli
        .opt("source-version")
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .to_owned();
    let Some(interval) = cli.opt("interval-secs") else {
        return backup_once(cli, &target, &version);
    };
    let secs = interval
        .parse::<u64>()
        .ok()
        .filter(|s| *s >= MIN_INTERVAL_SECS)
        .ok_or_else(|| format!("--interval-secs must be a number >= {MIN_INTERVAL_SECS}"))?;
    loop {
        // A failed run is recorded in the DR status; the schedule keeps going.
        if let Err(message) = backup_once(cli, &target, &version) {
            eprintln!("{message}");
        }
        std::thread::sleep(Duration::from_secs(secs));
    }
}

fn restore(cli: &Cli) -> Result<(), String> {
    cli.check_known(&["archive", "key", "target"])?;
    let archive = Path::new(cli.required("archive")?);
    let key =
        read_recovery_key_file(Path::new(cli.required("key")?)).map_err(|e| dr_failure(&e))?;
    let target = cli
        .opt("target")
        .map_or_else(|| cli.state_root.clone(), PathBuf::from);
    let report = restore_zdr(archive, &key, &target, &DrLayout::appliance_default())
        .map_err(|e| dr_failure(&e))?;
    println!(
        "restored {} (created {}, source {})",
        target.display(),
        report.header.created_at_utc,
        report.header.source_version
    );
    println!(
        "ledger verified: {} entries, {} sealed",
        report.ledger_entries, report.sealed_entries
    );
    println!("files restored: {}", report.restored_files);
    if let Some(previous) = &report.previous_state {
        println!("previous state kept at {}", previous.display());
    }
    println!("fresh node identity written; re-bind the license to the new Hardware Fingerprint");
    println!("elapsed: {} ms", report.elapsed.as_millis());
    Ok(())
}

fn status(cli: &Cli) -> Result<(), String> {
    cli.check_known(&[])?;
    let status = load_dr_status(&cli.state_root).map_err(|e| dr_failure(&e))?;
    let health = match status.health() {
        DrHealth::Healthy => "healthy".to_owned(),
        DrHealth::Degraded { reason } => format!("degraded: {reason}"),
        DrHealth::Failing { reason } => format!("failing: {reason}"),
        DrHealth::NotConfigured => "not configured".to_owned(),
        other => format!("{other:?}"),
    };
    println!("health: {health}");
    let key = load_dr_public_key(&cli.state_root)
        .map_or_else(|_| "none".to_owned(), |k| k.key_id().to_owned());
    println!("recovery key: {key}");
    let show =
        |v: Option<i64>| v.map_or_else(|| "never".to_owned(), zetik_edge::format_unix_ms_rfc3339);
    println!("last attempt: {}", show(status.last_attempt_unix_ms));
    println!("last success: {}", show(status.last_success_unix_ms));
    if let Some(target) = &status.last_target {
        println!("last target: {target}");
    }
    if let Some(archive) = &status.last_archive {
        println!("last archive: {archive}");
    }
    if let Some(digest) = &status.last_archive_sha512 {
        println!("last archive sha512: {digest}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = match Cli::parse(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("error: {message}");
            }
            eprint!("{USAGE}");
            return if message.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            };
        }
    };
    let result = match cli.command.as_str() {
        "keygen" => keygen(&cli),
        "verify-key" => verify_key(&cli),
        "backup" => backup(&cli),
        "restore" => restore(&cli),
        "status" => status(&cli),
        other => Err(format!("error: unknown command {other:?}\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
