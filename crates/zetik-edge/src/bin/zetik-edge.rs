//! Standalone CLI daemon, assist controller, and ledger verifier for `zetik-edge`.
//!
//! Serves the embedded `edge-ui` Fleet Supervision Cockpit, REST/SSE APIs,
//! transactional Watched Folders, MQTT UNS bridges, and optional loopback or
//! external `zetik-relay` tele-maintenance.

// Rust guideline compliant 2026-12-12

use std::fs::OpenOptions;
use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use rcgen::{CertificateParams, SigningKey};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_assist::{
    AssistTlsConfig, HttpProxyConfig, REPLAY_CLI_USAGE, RelayEndpoint, ReplayCliArgs,
};
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId};
use zetik_edge::{
    ADMIN_SESSION_COOKIE_NAME, CloudTunnelConfig, CloudTunnelTlsConfig,
    CommunityEntitlementProvider, DEFAULT_ASSIST_SESSION_DURATION_MS,
    DEFAULT_CLOUD_TUNNEL_INITIAL_BACKOFF, DEFAULT_CLOUD_TUNNEL_MAX_BACKOFF,
    DEFAULT_FALLBACK_SCAN_INTERVAL, DEFAULT_SHADOW_PURGE_DELAY, DEFAULT_STABILITY_WINDOW,
    EdgeAssistRuntimeConfig, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    LegacyBatchImportRequest, LegacyImportRequest, RfidLockSecret, SystemClock,
    WatchedFolderConfig, default_rfid_lock_key_path, import_legacy_file, import_legacy_folder,
};
use zetik_http_guard::{
    ZetikEnv, parse_bool_flag, trusted_proxy_from_env, validate_listener_exposure,
    validate_production_token,
};
use zetik_migrate::Equivalence;
use zetik_relay::{RelayConfig, RelayServer, RelayServerHandle, RelayTlsConfig};

/// Default HTTP/SSE bind address for the local `zetik-edge` daemon.
const DEFAULT_BIND_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4175);

/// Default base URL targeted by `zetik-edge assist ...` CLI subcommands.
const DEFAULT_DAEMON_URL: &str = "http://127.0.0.1:4175";

/// Default SQLite WAL database filename when `--db` is not supplied.
const DEFAULT_DB_PATH: &str = "zetik-edge.db";

/// Ephemeral X.509 serial number used for self-signed loopback relay certificates.
const LOOPBACK_CERT_SERIAL: u64 = 101;

/// Byte length of the persisted `CompositeSigningKey` seed on disk.
const SIGNING_KEY_SEED_LEN: usize = 64;

enum Command {
    Help,
    Serve(Box<ServeOptions>),
    VerifyLedger {
        db_path: PathBuf,
        signing_key_path: Option<PathBuf>,
    },
    Assist(AssistCliCommand),
    AssistReplay(ReplayCliArgs),
    Import(LegacyImportRequest),
    ImportBatch(LegacyBatchImportRequest),
}

struct ServeOptions {
    bind_addr: SocketAddr,
    db_path: PathBuf,
    signing_key_path: Option<PathBuf>,
    rfid_lock_key_path: Option<PathBuf>,
    watched_folder_scan_ms: Option<u64>,
    watched_folder_stability_ms: Option<u64>,
    shadow_purge_delay_days: Option<u64>,
    shadow_drop_root: Option<PathBuf>,
    loopback_relay: bool,
    relay_url: Option<String>,
    relay_ca_der: Option<PathBuf>,
    proxy_url: Option<String>,
    node_id: Option<String>,
    public_edge_url: Option<String>,
    cloud_tunnel_url: Option<String>,
    cloud_tunnel_token: Option<String>,
    cloud_relay_public_url: Option<String>,
    zdiag_operator_recipient: Option<String>,
}

enum AssistAction {
    Start {
        level: String,
        printer_id: Option<String>,
    },
    Status,
    Kill,
}

struct AssistCliCommand {
    action: AssistAction,
    url: String,
    api_key: Option<String>,
    session_cookie: Option<String>,
}

fn default_signing_key_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".key");
    PathBuf::from(os)
}

fn parse_args<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().peekable();
    let Some(first) = iter.peek().cloned() else {
        return Ok(Command::Serve(Box::default()));
    };

    match first.as_str() {
        "-h" | "--help" => return Ok(Command::Help),
        "verify-ledger" => {
            let _ = iter.next();
            return parse_verify_ledger_args(iter);
        }
        "assist" => {
            let _ = iter.next();
            return parse_assist_args(iter);
        }
        "import" => {
            let _ = iter.next();
            return parse_import_args(iter);
        }
        "import-batch" => {
            let _ = iter.next();
            return parse_import_batch_args(iter);
        }
        "serve" => {
            let _ = iter.next();
        }
        _ => {}
    }

    parse_serve_args(iter)
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            bind_addr: DEFAULT_BIND_ADDR,
            db_path: PathBuf::from(DEFAULT_DB_PATH),
            signing_key_path: None,
            rfid_lock_key_path: None,
            watched_folder_scan_ms: None,
            watched_folder_stability_ms: None,
            shadow_purge_delay_days: None,
            shadow_drop_root: None,
            loopback_relay: false,
            relay_url: None,
            relay_ca_der: None,
            proxy_url: None,
            node_id: None,
            public_edge_url: None,
            cloud_tunnel_url: None,
            cloud_tunnel_token: std::env::var("ZETIK_CLOUD_TUNNEL_TOKEN")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            cloud_relay_public_url: None,
            zdiag_operator_recipient: std::env::var(zetik_edge::ZDIAG_OPERATOR_RECIPIENT_ENV)
                .ok()
                .filter(|v| !v.trim().is_empty()),
        }
    }
}

fn parse_verify_ledger_args<I: Iterator<Item = String>>(mut iter: I) -> Result<Command, String> {
    let mut db_path = PathBuf::from(DEFAULT_DB_PATH);
    let mut signing_key_path = None;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--db" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --db".to_owned())?;
                db_path = PathBuf::from(raw);
            }
            "--signing-key" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --signing-key".to_owned())?;
                signing_key_path = Some(PathBuf::from(raw));
            }
            other => return Err(format!("unknown verify-ledger argument '{other}'")),
        }
    }
    Ok(Command::VerifyLedger {
        db_path,
        signing_key_path,
    })
}

fn parse_assist_args<I: Iterator<Item = String>>(mut iter: I) -> Result<Command, String> {
    let Some(sub) = iter.next() else {
        return Err("missing assist subcommand (expected: start, status, kill, replay)".to_owned());
    };
    if sub == "-h" || sub == "--help" {
        return Ok(Command::Help);
    }
    if sub == "replay" {
        return ReplayCliArgs::parse(iter).map(Command::AssistReplay);
    }

    let mut url = DEFAULT_DAEMON_URL.to_owned();
    let mut api_key = None;
    let mut session_cookie = None;
    let mut level = "level1".to_owned();
    let mut printer_id = None;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--url" => {
                url = iter
                    .next()
                    .ok_or_else(|| "missing value for --url".to_owned())?;
            }
            "--api-key" => {
                api_key = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --api-key".to_owned())?,
                );
            }
            "--session-cookie" => {
                session_cookie = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --session-cookie".to_owned())?,
                );
            }
            "--level" => {
                level = iter
                    .next()
                    .ok_or_else(|| "missing value for --level".to_owned())?;
            }
            "--printer-id" => {
                printer_id = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --printer-id".to_owned())?,
                );
            }
            other => return Err(format!("unknown assist argument '{other}'")),
        }
    }

    let action = match sub.as_str() {
        "start" => AssistAction::Start { level, printer_id },
        "status" => AssistAction::Status,
        "kill" => AssistAction::Kill,
        other => {
            return Err(format!(
                "unknown assist subcommand '{other}' (expected: start, status, kill, replay)"
            ));
        }
    };

    Ok(Command::Assist(AssistCliCommand {
        action,
        url,
        api_key,
        session_cookie,
    }))
}

/// Takes the value that follows `flag`, or reports it as missing.
fn require_value<I: Iterator<Item = String>>(iter: &mut I, flag: &str) -> Result<String, String> {
    iter.next()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_import_args<I: Iterator<Item = String>>(mut iter: I) -> Result<Command, String> {
    let mut input: Option<PathBuf> = None;
    let mut dpi: Option<u16> = None;
    let mut ir_path: Option<PathBuf> = None;
    let mut report_path: Option<PathBuf> = None;
    let mut strict = false;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dpi" => {
                let raw = require_value(&mut iter, &arg)?;
                dpi = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid value '{raw}' for --dpi"))?,
                );
            }
            "--out-ir" => ir_path = Some(PathBuf::from(require_value(&mut iter, &arg)?)),
            "--out-report" => report_path = Some(PathBuf::from(require_value(&mut iter, &arg)?)),
            "--strict" => strict = true,
            other if other.starts_with("--") => return Err(format!("unknown argument '{other}'")),
            _ if input.is_some() => return Err("import takes a single input file".to_owned()),
            _ => input = Some(PathBuf::from(arg)),
        }
    }

    let input = input.ok_or_else(|| "import requires an input file".to_owned())?;
    let mut request = LegacyImportRequest::new(input).with_strict(strict);
    if let Some(dpi) = dpi {
        request = request.with_dpi(dpi);
    }
    if let Some(path) = ir_path {
        request = request.with_ir_path(path);
    }
    if let Some(path) = report_path {
        request = request.with_report_path(path);
    }
    Ok(Command::Import(request))
}

fn parse_import_batch_args<I: Iterator<Item = String>>(mut iter: I) -> Result<Command, String> {
    let mut input: Option<PathBuf> = None;
    let mut dpi: Option<u16> = None;
    let mut output: Option<PathBuf> = None;
    let mut strict = false;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dpi" => {
                let raw = require_value(&mut iter, &arg)?;
                dpi = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid value '{raw}' for --dpi"))?,
                );
            }
            "--out" => output = Some(PathBuf::from(require_value(&mut iter, &arg)?)),
            "--strict" => strict = true,
            other if other.starts_with("--") => return Err(format!("unknown argument '{other}'")),
            _ if input.is_some() => return Err("import-batch takes a single folder".to_owned()),
            _ => input = Some(PathBuf::from(arg)),
        }
    }

    let input = input.ok_or_else(|| "import-batch requires a folder".to_owned())?;
    let mut request = LegacyBatchImportRequest::new(input).with_strict(strict);
    if let Some(dpi) = dpi {
        request = request.with_dpi(dpi);
    }
    if let Some(path) = output {
        request = request.with_output_dir(path);
    }
    Ok(Command::ImportBatch(request))
}

const fn verdict_label(verdict: Equivalence) -> &'static str {
    match verdict {
        Equivalence::Equivalent => "equivalent",
        Equivalence::NotEquivalent => "not equivalent",
        Equivalence::Incomplete => "incomplete",
    }
}

/// Runs a batch import under the license policy of this binary.
///
/// The binary carries the Community policy until a license provider is wired in, so
/// the command is refused with the name of the edition it needs.
fn run_import_batch(request: &LegacyBatchImportRequest) -> ExitCode {
    let outcome = match import_legacy_folder(request, &CommunityEntitlementProvider) {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("batch import failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "batch import: {} stream(s), {} label structure(s), {} failed",
        outcome.sources.len(),
        outcome.groups.len(),
        outcome.failures.len()
    );
    for group in &outcome.groups {
        let variables = group
            .report
            .fields
            .iter()
            .filter(|field| field.variable.is_some())
            .count();
        println!(
            "template: {} ({} stream(s), {} field(s), {variables} variable(s))",
            group.ir_path.display(),
            group.files.len(),
            group.report.fields.len()
        );
        for (file, stream) in group.files.iter().zip(&group.report.streams) {
            let verdict = stream
                .report
                .verdict
                .as_ref()
                .map_or(Equivalence::Incomplete, |verdict| verdict.outcome);
            println!("  {}: {}", file.display(), verdict_label(verdict));
        }
        for note in &group.report.notes {
            println!("  note: {note}");
        }
        println!("  group report: {}", group.report_path.display());
    }
    for failure in &outcome.failures {
        println!("failed: {}: {}", failure.file.display(), failure.error);
    }
    println!("batch report: {}", outcome.report_path.display());
    ExitCode::SUCCESS
}

fn run_import(request: &LegacyImportRequest) -> ExitCode {
    match import_legacy_file(request) {
        Ok(outcome) => {
            let status = if outcome.incomplete {
                "incomplete"
            } else {
                "complete"
            };
            println!(
                "import {status} ({}): {} native element(s), {} raster fallback(s), {} skipped command(s)",
                outcome.language,
                outcome.native_elements,
                outcome.raster_fallbacks,
                outcome.skipped_commands
            );
            println!("verdict: {}", verdict_label(outcome.verdict));
            println!("ir document: {}", outcome.ir_path.display());
            println!("import report: {}", outcome.report_path.display());
            if let Some(assets_dir) = &outcome.assets_dir {
                println!(
                    "image assets: {} file(s) in {}",
                    outcome.asset_files,
                    assets_dir.display()
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("import failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn parse_serve_args<I: Iterator<Item = String>>(mut iter: I) -> Result<Command, String> {
    let mut opts = ServeOptions::default();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--bind" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --bind".to_owned())?;
                opts.bind_addr = raw
                    .parse()
                    .map_err(|err| format!("invalid --bind '{raw}': {err}"))?;
            }
            "--db" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --db".to_owned())?;
                opts.db_path = PathBuf::from(raw);
            }
            "--signing-key" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --signing-key".to_owned())?;
                opts.signing_key_path = Some(PathBuf::from(raw));
            }
            "--rfid-lock-key" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --rfid-lock-key".to_owned())?;
                opts.rfid_lock_key_path = Some(PathBuf::from(raw));
            }
            "--watched-folder-scan-ms" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --watched-folder-scan-ms".to_owned())?;
                let ms = raw
                    .parse::<u64>()
                    .map_err(|err| format!("invalid --watched-folder-scan-ms '{raw}': {err}"))?;
                opts.watched_folder_scan_ms = Some(ms.max(10));
            }
            "--shadow-purge-delay-days" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --shadow-purge-delay-days".to_owned())?;
                let days = raw
                    .parse::<u64>()
                    .map_err(|err| format!("invalid --shadow-purge-delay-days '{raw}': {err}"))?;
                opts.shadow_purge_delay_days = Some(days);
            }
            "--shadow-drop-root" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --shadow-drop-root".to_owned())?;
                let root = PathBuf::from(raw);
                if !root.is_absolute() {
                    return Err(format!(
                        "invalid --shadow-drop-root '{}': the path must be absolute",
                        root.display()
                    ));
                }
                opts.shadow_drop_root = Some(root);
            }
            "--watched-folder-stability-ms" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --watched-folder-stability-ms".to_owned())?;
                let ms = raw.parse::<u64>().map_err(|err| {
                    format!("invalid --watched-folder-stability-ms '{raw}': {err}")
                })?;
                opts.watched_folder_stability_ms = Some(ms.max(10));
            }
            "--loopback-relay" => {
                opts.loopback_relay = true;
            }
            "--relay-url" => opts.relay_url = Some(require_value(&mut iter, &arg)?),
            "--relay-ca-der" => {
                opts.relay_ca_der = Some(PathBuf::from(require_value(&mut iter, &arg)?));
            }
            "--proxy-url" => opts.proxy_url = Some(require_value(&mut iter, &arg)?),
            "--node-id" => opts.node_id = Some(require_value(&mut iter, &arg)?),
            "--public-edge-url" => opts.public_edge_url = Some(require_value(&mut iter, &arg)?),
            "--cloud-tunnel-url" => opts.cloud_tunnel_url = Some(require_value(&mut iter, &arg)?),
            "--cloud-tunnel-token" => {
                opts.cloud_tunnel_token = Some(require_value(&mut iter, &arg)?);
            }
            "--cloud-relay-public-url" => {
                opts.cloud_relay_public_url = Some(require_value(&mut iter, &arg)?);
            }
            "--zdiag-operator-recipient" => {
                let raw = require_value(&mut iter, &arg)?;
                zetik_edge::parse_zdiag_recipient_spec(&raw)?;
                opts.zdiag_operator_recipient = Some(raw);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }

    Ok(Command::Serve(Box::new(opts)))
}

fn print_help() {
    println!(
        "zetik-edge - Autonomous factory edge printing daemon & Fleet Supervision Cockpit\n\
         \n\
         USAGE:\n\
           zetik-edge [serve] [OPTIONS]\n\
           zetik-edge verify-ledger --db <PATH> [--signing-key <PATH>]\n\
           zetik-edge assist <start|status|kill> [ASSIST OPTIONS]\n\
           zetik-edge {REPLAY_CLI_USAGE}\n\
           zetik-edge import <FILE.zpl|FILE.tspl|FILE.prn> [--dpi <203|300|600>] [--out-ir <PATH>] [--out-report <PATH>] [--strict]\n\
           zetik-edge import-batch <DIR> [--dpi <203|300|600>] [--out <DIR>] [--strict]   (Pro edition)\n\
         \n\
         SERVE OPTIONS:\n\
           --bind <IP:PORT>                    HTTP/SSE listen address (default: 127.0.0.1:4175)\n\
           --db <PATH>                         SQLite WAL database path (default: zetik-edge.db)\n\
           --signing-key <PATH>                Persistent PQC signing key seed path (default: <db>.key)\n\
           --rfid-lock-key <PATH>              RFID tag access password key path (default: <db>.rfid-lock.key)\n\
           --watched-folder-scan-ms <MS>       Fallback watched folder scan interval in ms\n\
           --watched-folder-stability-ms <MS>  Minimum file stability window in ms\n\
           --shadow-purge-delay-days <DAYS>    Days raw shadow captures are kept after a campaign closes (default: 30)\n\
           --shadow-drop-root <DIR>            Only directory shadow watched folders may sit under (default: none, watched folders refused)\n\
           --loopback-relay                    Spawn an in-process loopback zetik-relay for zetik-assist\n\
           --relay-url <URL>                   External zetik-relay WSS/HTTPS URL (e.g. wss://relay.zetik.io:443)\n\
           --relay-ca-der <PATH>               Optional DER root CA certificate for --relay-url\n\
           --proxy-url <URL>                   Optional corporate HTTP CONNECT proxy (e.g. http://127.0.0.1:8080)\n\
           --node-id <ID>                      Stable edge node identifier for Pairing Keys and Cloud tunnel\n\
           --public-edge-url <URL>             Advertised LAN base URL embedded in Pairing Keys\n\
           --cloud-tunnel-url <URL>            Outbound Cloud relay URL (defaults to --relay-url when token is set)\n\
           --cloud-tunnel-token <TOKEN>        Persistent node tunnel token (or set ZETIK_CLOUD_TUNNEL_TOKEN)\n\
           --cloud-relay-public-url <URL>      Optional public HTTPS relay base URL advertised in Pairing Keys\n\
           --zdiag-operator-recipient <ID=HEX> Operator .zdiag recipient key (or set ZETIK_ZDIAG_OPERATOR_RECIPIENT)\n\
         \n\
         IMPORT-BATCH OUTPUT (in --out, default <DIR>/zetik-import):\n\
           structure-<n>.ir.json               One template per label structure: streams with the same\n\
                                               commands and parameters, different field data\n\
           structure-<n>.report.json           Fields, variables and one verdict per stream of the group\n\
           batch.report.json                   Source files, groups and failed streams\n\
         \n\
         IMPORT OUTPUT:\n\
           <stem>.ir.json                      IR document, next to the input (or --out-ir)\n\
           <stem>.report.json                  Import report with the verdict (or --out-report)\n\
           <stem>.ir.assets/legacy/<id>.pbm    One binary PBM per embedded graphic or raster fallback;\n\
                                               the IR references it as asset `legacy/<id>`. The directory\n\
                                               is the IR path with its extension replaced by `assets`.\n\
         \n\
         ASSIST OPTIONS:\n\
           --url <URL>                         Daemon base URL (default: http://127.0.0.1:4175)\n\
           --api-key <KEY>                     Admin bearer API key (ztk_...)\n\
           --session-cookie <TOKEN>            Admin session cookie token\n\
           --level <level1|level2>             Assist level for `assist start` (default: level1)\n\
           --printer-id <ID>                   Target printer ID for `assist start --level level2`\n\
         \n\
         ASSIST REPLAY (offline Support digital twin for a .zdiag bundle):\n\
           --key <PATH>                        Support decapsulation key: 64-byte seed, raw or hex\n\
           --out-dir <DIR>                     Receives preview PNGs, recompiled payloads, replay-summary.json\n\
           --json                              Print the JSON summary instead of the text one\n\
           -h, --help                          Show this help message"
    );
}

/// Replays a `.zdiag` bundle offline; succeeds only when every frame is accepted.
async fn run_assist_replay(args: &ReplayCliArgs) -> ExitCode {
    match args.run().await {
        Ok(summary) => {
            println!("{}", args.render(&summary));
            if summary.all_accepted() {
                ExitCode::SUCCESS
            } else {
                eprintln!("error: the virtual printer refused at least one frame");
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("error: assist replay failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn load_or_create_signing_key(path: &Path) -> Result<CompositeSigningKey, String> {
    if path.exists() {
        return load_existing_signing_key(path);
    }

    let mut seed = [0_u8; SIGNING_KEY_SEED_LEN];
    getrandom::fill(&mut seed).map_err(|err| format!("CSPRNG seed failure: {err}"))?;
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
        .map_err(|err| format!("composite key derivation failed: {err}"))?;

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create key directory {}: {err}", parent.display()))?;
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|err| format!("failed to create signing key {}: {err}", path.display()))?;
    file.write_all(&seed)
        .map_err(|err| format!("failed to write signing key {}: {err}", path.display()))?;
    file.sync_all()
        .map_err(|err| format!("failed to sync signing key {}: {err}", path.display()))?;

    Ok(key)
}

fn load_existing_signing_key(path: &Path) -> Result<CompositeSigningKey, String> {
    let bytes = std::fs::read(path)
        .map_err(|err| format!("failed to read signing key {}: {err}", path.display()))?;
    let seed: [u8; SIGNING_KEY_SEED_LEN] = bytes.try_into().map_err(|v: Vec<u8>| {
        format!(
            "invalid signing key length in {}: expected {SIGNING_KEY_SEED_LEN} bytes, found {}",
            path.display(),
            v.len()
        )
    })?;
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
        .map_err(|err| format!("invalid composite signing key seed: {err}"))
}

struct LoopbackEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl LoopbackEd25519Signer {
    fn generate() -> Result<Self, String> {
        let key = Ed25519TlsKey::generate().map_err(|err| format!("ed25519 keygen: {err}"))?;
        let pub_bytes = key.public_key_bytes();
        Ok(Self { key, pub_bytes })
    }
}

impl rcgen::PublicKeyData for LoopbackEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for LoopbackEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

fn parse_proxy_url(raw: &str) -> Result<HttpProxyConfig, String> {
    let stripped = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw);
    let host_port = stripped.split('/').next().unwrap_or(stripped);
    let addr: SocketAddr = host_port
        .parse()
        .map_err(|err| format!("invalid --proxy-url socket address '{raw}': {err}"))?;
    Ok(HttpProxyConfig {
        addr,
        basic_auth_header: None,
    })
}

fn parse_relay_url(raw: &str) -> Result<(String, u16, String), String> {
    let stripped = raw
        .strip_prefix("wss://")
        .or_else(|| raw.strip_prefix("https://"))
        .or_else(|| raw.strip_prefix("ws://"))
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let authority = stripped.split('/').next().unwrap_or(stripped);
    if authority.is_empty() {
        return Err(format!("empty --relay-url '{raw}'"));
    }
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        let parsed_port = p
            .parse::<u16>()
            .map_err(|err| format!("invalid port in --relay-url '{raw}': {err}"))?;
        (h.to_owned(), parsed_port)
    } else {
        (authority.to_owned(), 443)
    };
    let sni = host.clone();
    Ok((host, port, sni))
}

fn build_external_relay_config(
    relay_url: &str,
    relay_ca_der: Option<&Path>,
    proxy_url: Option<&str>,
    edge_signing_key: Arc<CompositeSigningKey>,
) -> Result<EdgeAssistRuntimeConfig, String> {
    let (host, port, tls_server_name) = parse_relay_url(relay_url)?;
    let proxy = proxy_url.map(parse_proxy_url).transpose()?;

    let root_bytes =
        match relay_ca_der {
            Some(path) => vec![std::fs::read(path).map_err(|err| {
                format!("failed to read --relay-ca-der {}: {err}", path.display())
            })?],
            None => Vec::new(),
        };
    let root_slices: Vec<&[u8]> = root_bytes.iter().map(Vec::as_slice).collect();
    let client_tls = AssistTlsConfig::from_root_certs_der(&root_slices)
        .map_err(|err| format!("client TLS config: {err}"))?;

    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
        .map_err(|err| format!("support signing key: {err}"))?;

    Ok(EdgeAssistRuntimeConfig {
        relay: RelayEndpoint {
            host,
            port,
            tls_server_name,
            tls_config: client_tls,
            proxy,
        },
        edge_signing_key,
        authorized_support_keys: vec![support_sk.verifying_key()],
        max_session_duration_ms: DEFAULT_ASSIST_SESSION_DURATION_MS,
        appliance: None,
    })
}

async fn spawn_loopback_relay(
    proxy_url: Option<&str>,
    edge_signing_key: Arc<CompositeSigningKey>,
) -> Result<(RelayServerHandle, EdgeAssistRuntimeConfig), String> {
    let signer = LoopbackEd25519Signer::generate()?;
    let mut params = CertificateParams::new(vec!["localhost".to_owned()])
        .map_err(|err| format!("cert params: {err}"))?;
    params.serial_number = Some(rcgen::SerialNumber::from(LOOPBACK_CERT_SERIAL));
    let cert = params
        .self_signed(&signer)
        .map_err(|err| format!("self-signed cert: {err}"))?;
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();

    let relay_tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes())
        .map_err(|err| format!("relay TLS config: {err}"))?;
    let relay_handle = RelayServer::new(RelayConfig::default(), relay_tls)
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .map_err(|err| format!("spawn loopback relay: {err}"))?;
    let relay_addr = relay_handle.local_addr();

    let client_tls = AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()])
        .map_err(|err| format!("client TLS config: {err}"))?;
    let proxy = proxy_url.map(parse_proxy_url).transpose()?;

    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
        .map_err(|err| format!("support signing key: {err}"))?;

    let assist_cfg = EdgeAssistRuntimeConfig {
        relay: RelayEndpoint {
            host: "127.0.0.1".to_owned(),
            port: relay_addr.port(),
            tls_server_name: "localhost".to_owned(),
            tls_config: client_tls,
            proxy,
        },
        edge_signing_key,
        authorized_support_keys: vec![support_sk.verifying_key()],
        max_session_duration_ms: DEFAULT_ASSIST_SESSION_DURATION_MS,
        appliance: None,
    };

    Ok((relay_handle, assist_cfg))
}

fn run_verify_ledger(db_path: PathBuf, signing_key_path: Option<PathBuf>) -> ExitCode {
    let clock = Arc::new(SystemClock);
    let resolved_key_path = signing_key_path.unwrap_or_else(|| default_signing_key_path(&db_path));
    let (signing_key, expected_vk) = if resolved_key_path.exists() {
        match load_existing_signing_key(&resolved_key_path) {
            Ok(key) => {
                let vk = key.verifying_key();
                (key, Some(vk))
            }
            Err(err) => {
                eprintln!("{err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        let Ok(key) = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65) else {
            eprintln!("failed to initialize composite signing key");
            return ExitCode::FAILURE;
        };
        (key, None)
    };

    let store = match EdgeStore::open(&EdgeStoreConfig::new(db_path), signing_key, clock) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to open edge store: {err}");
            return ExitCode::FAILURE;
        }
    };
    match store.verify_ledger(expected_vk.as_ref()) {
        Ok(report) => {
            let payload = serde_json::json!({
                "valid": true,
                "total_entries": report.total_entries,
                "sealed_entries": report.sealed_entries,
                "last_seq_no": report.last_seq_no,
                "last_sealed_seq_no": report.last_sealed_seq_no,
            });
            println!("{payload}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ledger verification failed: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run_assist_cli(cmd: AssistCliCommand) -> ExitCode {
    let stripped = cmd
        .url
        .strip_prefix("http://")
        .unwrap_or(cmd.url.as_str())
        .trim_end_matches('/');
    let (authority, base_path) = match stripped.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (stripped, String::new()),
    };

    let (method, path, body) = match cmd.action {
        AssistAction::Start { level, printer_id } => {
            let payload = serde_json::json!({
                "level": level,
                "allowed_printer_id": printer_id,
            });
            (
                "POST",
                format!("{base_path}/api/v1/assist/start"),
                Some(payload.to_string()),
            )
        }
        AssistAction::Status => ("GET", format!("{base_path}/api/v1/assist/status"), None),
        AssistAction::Kill => (
            "POST",
            format!("{base_path}/api/v1/assist/kill"),
            Some("{}".to_owned()),
        ),
    };

    let mut stream = match TcpStream::connect(authority).await {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to connect to zetik-edge at {authority}: {err}");
            return ExitCode::FAILURE;
        }
    };

    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n");
    if let Some(key) = &cmd.api_key {
        use std::fmt::Write as _;
        let _ = write!(req, "Authorization: Bearer {key}\r\n");
    } else if let Some(cookie) = &cmd.session_cookie {
        use std::fmt::Write as _;
        let _ = write!(req, "Cookie: {ADMIN_SESSION_COOKIE_NAME}={cookie}\r\n");
    }
    if let Some(ref b) = body {
        use std::fmt::Write as _;
        let _ = write!(
            req,
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        );
    } else {
        req.push_str("\r\n");
    }

    if let Err(err) = stream.write_all(req.as_bytes()).await {
        eprintln!("failed to send HTTP request: {err}");
        return ExitCode::FAILURE;
    }
    let _ = stream.flush().await;

    let mut raw = Vec::new();
    if let Err(err) = stream.read_to_end(&mut raw).await {
        eprintln!("failed to read HTTP response: {err}");
        return ExitCode::FAILURE;
    }
    let text = String::from_utf8_lossy(&raw);
    let Some((headers, resp_body)) = text.split_once("\r\n\r\n") else {
        eprintln!("malformed HTTP response from {authority}");
        return ExitCode::FAILURE;
    };
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(500);

    println!("{}", resp_body.trim());
    if (200..300).contains(&status) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "top-level daemon bootstrap, relay wiring, and graceful shutdown"
)]
async fn run_serve(opts: ServeOptions) -> ExitCode {
    let env = match ZetikEnv::from_env() {
        Ok(env) => env,
        Err(err) => {
            eprintln!("zetik-edge configuration error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let trusted_proxy = match trusted_proxy_from_env() {
        Ok(v) => v,
        Err(err) => {
            eprintln!("zetik-edge configuration error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let cookie_secure = match std::env::var("ZETIK_EDGE_COOKIE_SECURE") {
        Ok(raw) => match parse_bool_flag(&raw, "ZETIK_EDGE_COOKIE_SECURE") {
            Ok(v) => v,
            Err(err) => {
                eprintln!("zetik-edge configuration error: {err}");
                return ExitCode::FAILURE;
            }
        },
        Err(_) => env.is_production(),
    };
    if env.is_production() {
        if opts.loopback_relay {
            eprintln!(
                "zetik-edge production guard error: ZETIK_ENV=production forbids --loopback-relay (configure an external TLS relay via --relay-url)"
            );
            return ExitCode::FAILURE;
        }
        if !cookie_secure {
            eprintln!(
                "zetik-edge production guard error: ZETIK_ENV=production forbids non-Secure session cookies (set ZETIK_EDGE_COOKIE_SECURE=true)"
            );
            return ExitCode::FAILURE;
        }
        if let Err(err) = validate_listener_exposure(
            env,
            opts.bind_addr,
            false,
            trusted_proxy,
            "zetik-edge HTTP listener",
        ) {
            eprintln!("zetik-edge production guard error: {err}");
            return ExitCode::FAILURE;
        }
        if let Some(token) = opts.cloud_tunnel_token.as_deref()
            && let Err(err) = validate_production_token(env, token, "ZETIK_CLOUD_TUNNEL_TOKEN")
        {
            eprintln!("zetik-edge production guard error: {err}");
            return ExitCode::FAILURE;
        }
    }

    let clock = Arc::new(SystemClock);
    let key_path = opts
        .signing_key_path
        .clone()
        .unwrap_or_else(|| default_signing_key_path(&opts.db_path));

    let signing_key = match load_or_create_signing_key(&key_path) {
        Ok(k) => k,
        Err(err) => {
            eprintln!("failed to initialize persistent signing key: {err}");
            return ExitCode::FAILURE;
        }
    };
    let assist_signing_key = match load_existing_signing_key(&key_path) {
        Ok(k) => Arc::new(k),
        Err(err) => {
            eprintln!("failed to reload signing key for assist: {err}");
            return ExitCode::FAILURE;
        }
    };

    let rfid_lock_key_path = opts
        .rfid_lock_key_path
        .clone()
        .unwrap_or_else(|| default_rfid_lock_key_path(&opts.db_path));
    let rfid_lock_secret = match RfidLockSecret::load_or_create(&rfid_lock_key_path) {
        Ok(secret) => secret,
        Err(err) => {
            eprintln!(
                "failed to initialize RFID lock key {}: {err}",
                rfid_lock_key_path.display()
            );
            return ExitCode::FAILURE;
        }
    };

    let store = match EdgeStore::open(
        &EdgeStoreConfig::new(opts.db_path),
        signing_key,
        clock.clone(),
    ) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to open edge store: {err}");
            return ExitCode::FAILURE;
        }
    };

    let (relay_handle, assist_cfg, relay_display) = if let Some(ref url) = opts.relay_url {
        match build_external_relay_config(
            url,
            opts.relay_ca_der.as_deref(),
            opts.proxy_url.as_deref(),
            assist_signing_key,
        ) {
            Ok(cfg) => (None, Some(cfg), url.clone()),
            Err(err) => {
                eprintln!("failed to configure external relay: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else if opts.loopback_relay {
        match spawn_loopback_relay(opts.proxy_url.as_deref(), assist_signing_key).await {
            Ok((handle, cfg)) => {
                let addr = handle.local_addr().to_string();
                (Some(handle), Some(cfg), addr)
            }
            Err(err) => {
                eprintln!("failed to start loopback relay: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        (None, None, "disabled".to_owned())
    };

    let watched_folder = WatchedFolderConfig {
        fallback_scan_interval: opts
            .watched_folder_scan_ms
            .map_or(DEFAULT_FALLBACK_SCAN_INTERVAL, Duration::from_millis),
        stability_window: opts
            .watched_folder_stability_ms
            .map_or(DEFAULT_STABILITY_WINDOW, Duration::from_millis),
    };

    let cloud_tunnel_cfg = match (
        opts.cloud_tunnel_token.as_deref(),
        opts.cloud_tunnel_url
            .as_deref()
            .or(opts.relay_url.as_deref()),
    ) {
        (Some(token), Some(url)) => {
            let (host, port, tls_server_name) = match parse_relay_url(url) {
                Ok(parsed) => parsed,
                Err(err) => {
                    eprintln!("failed to parse cloud tunnel URL: {err}");
                    if let Some(relay) = relay_handle {
                        relay.shutdown().await;
                    }
                    return ExitCode::FAILURE;
                }
            };
            let proxy = match opts.proxy_url.as_deref().map(parse_proxy_url).transpose() {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("failed to parse --proxy-url: {err}");
                    if let Some(relay) = relay_handle {
                        relay.shutdown().await;
                    }
                    return ExitCode::FAILURE;
                }
            };
            let root_bytes = match opts.relay_ca_der.as_deref() {
                Some(path) => match std::fs::read(path) {
                    Ok(bytes) => vec![bytes],
                    Err(err) => {
                        eprintln!("failed to read --relay-ca-der {}: {err}", path.display());
                        if let Some(relay) = relay_handle {
                            relay.shutdown().await;
                        }
                        return ExitCode::FAILURE;
                    }
                },
                None => Vec::new(),
            };
            let root_slices: Vec<&[u8]> = root_bytes.iter().map(Vec::as_slice).collect();
            let tls_config = match CloudTunnelTlsConfig::from_root_certs_der(&root_slices) {
                Ok(tls) => tls,
                Err(err) => {
                    eprintln!("failed to build cloud tunnel TLS config: {err}");
                    if let Some(relay) = relay_handle {
                        relay.shutdown().await;
                    }
                    return ExitCode::FAILURE;
                }
            };
            Some(CloudTunnelConfig {
                host,
                port,
                tls_server_name,
                tls_config,
                proxy,
                tunnel_token: token.to_owned(),
                public_relay_url: opts.cloud_relay_public_url.clone(),
                initial_backoff: DEFAULT_CLOUD_TUNNEL_INITIAL_BACKOFF,
                max_backoff: DEFAULT_CLOUD_TUNNEL_MAX_BACKOFF,
            })
        }
        (Some(_), None) => {
            eprintln!(
                "error: --cloud-tunnel-token / ZETIK_CLOUD_TUNNEL_TOKEN requires --cloud-tunnel-url or --relay-url"
            );
            if let Some(relay) = relay_handle {
                relay.shutdown().await;
            }
            return ExitCode::FAILURE;
        }
        (None, _) => None,
    };

    let zdiag_operator_recipient = match opts
        .zdiag_operator_recipient
        .as_deref()
        .map(zetik_edge::parse_zdiag_recipient_spec)
        .transpose()
    {
        Ok(recipient) => recipient,
        Err(err) => {
            eprintln!("error: {err}");
            if let Some(relay) = relay_handle {
                relay.shutdown().await;
            }
            return ExitCode::FAILURE;
        }
    };

    let server_cfg = EdgeServerConfig {
        assist: assist_cfg,
        zdiag_operator_recipient,
        watched_folder,
        node_id: opts.node_id,
        public_edge_url: opts.public_edge_url,
        cloud_tunnel: cloud_tunnel_cfg,
        rfid_lock_secret: Some(rfid_lock_secret),
        shadow_purge_delay: opts
            .shadow_purge_delay_days
            .map_or(DEFAULT_SHADOW_PURGE_DELAY, |days| {
                Duration::from_secs(days.saturating_mul(24 * 60 * 60))
            }),
        shadow_drop_root: opts.shadow_drop_root,
        env,
        cookie_secure,
        trusted_proxy,
        ..EdgeServerConfig::default()
    };

    match store.printer_address_warnings() {
        Ok(warnings) => {
            for warning in warnings {
                eprintln!("warning: {warning}");
            }
        }
        Err(err) => eprintln!("warning: cannot check the printer addresses: {err}"),
    }

    let server = match EdgeServer::new(store, clock, server_cfg) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to initialize edge server: {err}");
            if let Some(relay) = relay_handle {
                relay.shutdown().await;
            }
            return ExitCode::FAILURE;
        }
    };

    let handle = match server.spawn(opts.bind_addr).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("failed to bind edge server: {err}");
            if let Some(relay) = relay_handle {
                relay.shutdown().await;
            }
            return ExitCode::FAILURE;
        }
    };

    println!(
        "zetik-edge listening: http={} relay={relay_display}",
        handle.local_addr(),
    );

    if let Err(err) = tokio::signal::ctrl_c().await {
        eprintln!("signal handler error: {err}");
    }

    handle.shutdown().await;
    if let Some(relay) = relay_handle {
        relay.shutdown().await;
    }
    ExitCode::SUCCESS
}

#[tokio::main]
async fn main() -> ExitCode {
    let cmd = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("error: {err}");
            print_help();
            return ExitCode::from(2);
        }
    };

    match cmd {
        Command::Help => {
            print_help();
            ExitCode::SUCCESS
        }
        Command::VerifyLedger {
            db_path,
            signing_key_path,
        } => run_verify_ledger(db_path, signing_key_path),
        Command::Assist(assist_cmd) => run_assist_cli(assist_cmd).await,
        Command::AssistReplay(args) => run_assist_replay(&args).await,
        Command::Import(request) => run_import(&request),
        Command::ImportBatch(request) => run_import_batch(&request),
        Command::Serve(opts) => run_serve(*opts).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_accepts_an_rfid_lock_key_path() {
        let cmd = parse_args([
            "serve".to_owned(),
            "--rfid-lock-key".to_owned(),
            "/k".to_owned(),
        ])
        .expect("parse");
        let Command::Serve(opts) = cmd else {
            panic!("expected the serve command");
        };
        assert_eq!(opts.rfid_lock_key_path, Some(PathBuf::from("/k")));
    }

    #[test]
    fn serve_accepts_only_an_absolute_shadow_drop_root() {
        let serve = |root: &str| {
            parse_args([
                "serve".to_owned(),
                "--shadow-drop-root".to_owned(),
                root.to_owned(),
            ])
        };
        let Command::Serve(opts) = serve("/srv/zetik-drop").expect("parse") else {
            panic!("expected the serve command");
        };
        assert_eq!(
            opts.shadow_drop_root,
            Some(PathBuf::from("/srv/zetik-drop"))
        );
        assert!(serve("zetik-drop").is_err(), "a relative root is refused");
    }
}
