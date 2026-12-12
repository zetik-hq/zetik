//! Commercial `zetik-edge-enterprise` daemon with enrollment, PQC Hub sync, and Edge HA Cluster.

// Rust guideline compliant 2026-10-09

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;

use std::time::Duration;

use zetik_assist::{REPLAY_CLI_USAGE, ReplayCliArgs};
use zetik_crypto::CompositeVerifyingKey;
use zetik_edge::{
    EdgeCapability, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, EntitlementProvider,
    SystemClock, ZDIAG_OPERATOR_RECIPIENT_ENV, ZdiagRecipient, parse_zdiag_recipient_spec,
};
use zetik_edge_enterprise::{
    EdgeEnterpriseError, EnrollOptions, EnterpriseEntitlementProvider, EnterpriseMutationHook,
    EnterpriseSerialPoolPolicy, EntitledService, HaEnterpriseConfig, HaEnterpriseNode,
    HubSyncConfig, HubSyncHandle, HubSyncSession, LicenseUpkeep, ZlicLicenseConfig,
    ZlicLicensePort, enroll_edge_node, load_or_generate_signing_key, newest_ledger_unix_ms,
    spawn_license_upkeep,
};
use zetik_edge_ha::{HaNodeConfig, LanLeaderProxy, LanLeaderProxyConfig, NodeRole, PeerInfo};
use zetik_license::{LicenseVerifier, SystemLicenseClock};

/// Default loopback HTTP/SSE bind address for `zetik-edge-enterprise`.
const DEFAULT_BIND_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4175);

/// Default loopback Raft RPC bind address for Edge HA Cluster mode.
const DEFAULT_RAFT_BIND_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4190);

/// Default logical Edge HA Cluster name.
const DEFAULT_HA_CLUSTER_NAME: &str = "zetik-ha-cluster";

/// Default SQLite WAL database filename.
const DEFAULT_DB_PATH: &str = "zetik-edge-enterprise.db";

/// Environment variable holding the hex License Cold Root verifying key.
const LICENSE_COLD_ROOT_ENV: &str = "ZETIK_LICENSE_COLD_ROOT";

/// Period of the license upkeep task (host drift check and ledger flush).
const LICENSE_UPKEEP_PERIOD: Duration = Duration::from_secs(60);

struct HaCliOptions {
    role: NodeRole,
    cluster_name: String,
    node_id: u64,
    raft_bind_addr: SocketAddr,
    advertised_http_url: Option<String>,
    peers: Vec<PeerInfo>,
    bootstrap: bool,
    proxy_bind_addr: Option<SocketAddr>,
    cluster_auth_secret: Option<[u8; 32]>,
}

struct ServeCliOptions {
    bind_addr: SocketAddr,
    db_path: PathBuf,
    root_dir: PathBuf,
    credentials_path: PathBuf,
    cursor_path: PathBuf,
    hub_grpc_addr: Option<SocketAddr>,
    hub_server_name: String,
    cnsa_mode: bool,
    hub_kem_ek_hex: Option<String>,
    zfix_cold_root: Option<CompositeVerifyingKey>,
    license_dir: Option<PathBuf>,
    license_cold_root: Option<CompositeVerifyingKey>,
    zdiag_operator_recipient: Option<ZdiagRecipient>,
    ha: Option<HaCliOptions>,
}

enum CliCommand {
    Help,
    Enroll {
        hub_url: String,
        token: String,
        root_dir: PathBuf,
        credentials_path: PathBuf,
        hostname: String,
        display_name: String,
    },
    Serve(Box<ServeCliOptions>),
    AssistReplay(ReplayCliArgs),
}

fn parse_args<I>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().peekable();
    let Some(subcmd) = iter.next() else {
        return Ok(CliCommand::Help);
    };

    match subcmd.as_str() {
        "-h" | "--help" | "help" => Ok(CliCommand::Help),
        "enroll" => parse_enroll_args(iter),
        "serve" => parse_serve_args(iter),
        "assist" => match iter.next().as_deref() {
            Some("replay") => ReplayCliArgs::parse(iter).map(CliCommand::AssistReplay),
            Some(other) => Err(format!(
                "unknown assist subcommand `{other}` (use `replay`)"
            )),
            None => Err("missing assist subcommand (use `replay`)".to_owned()),
        },
        other => Err(format!(
            "unknown subcommand `{other}` (use `enroll`, `serve`, or `assist replay`)"
        )),
    }
}

fn parse_enroll_args<I>(mut iter: I) -> Result<CliCommand, String>
where
    I: Iterator<Item = String>,
{
    let mut hub_url: Option<String> = None;
    let mut token: Option<String> = None;
    let mut root_dir = PathBuf::from(".");
    let mut credentials_path = PathBuf::from("edge-credentials.json");
    let mut hostname = "edge-enterprise".to_owned();
    let mut display_name = "Zetik Edge Enterprise".to_owned();

    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--hub-url" => {
                hub_url = Some(iter.next().ok_or("--hub-url requires a value")?);
            }
            "--token" => {
                token = Some(iter.next().ok_or("--token requires a value")?);
            }
            "--root" => {
                root_dir = PathBuf::from(iter.next().ok_or("--root requires a value")?);
            }
            "--credentials" => {
                credentials_path =
                    PathBuf::from(iter.next().ok_or("--credentials requires a value")?);
            }
            "--hostname" => {
                hostname = iter.next().ok_or("--hostname requires a value")?;
            }
            "--display-name" => {
                display_name = iter.next().ok_or("--display-name requires a value")?;
            }
            other => return Err(format!("unknown enroll flag `{other}`")),
        }
    }

    Ok(CliCommand::Enroll {
        hub_url: hub_url.ok_or("--hub-url is required")?,
        token: token.ok_or("--token is required")?,
        root_dir,
        credentials_path,
        hostname,
        display_name,
    })
}

fn parse_peer_spec(raw: &str) -> Result<PeerInfo, String> {
    let parts: Vec<&str> = raw.split('=').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return Err(format!(
            "invalid --ha-peer `{raw}` (expected `<id>=<raft_addr>[=<http_url>|witness]`)"
        ));
    }
    let node_id = parts[0]
        .parse::<u64>()
        .map_err(|err| format!("invalid peer node id `{}`: {err}", parts[0]))?;
    let raft_addr = parts[1].to_owned();
    let (role, http_url) = match parts.get(2).copied() {
        Some("witness") => (NodeRole::Witness, None),
        Some(url) if !url.is_empty() => (NodeRole::Edge, Some(url.to_owned())),
        _ => (NodeRole::Edge, None),
    };
    Ok(PeerInfo {
        node_id,
        raft_addr,
        http_url,
        role,
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "CLI flag parser covers standalone and HA cluster serve options"
)]
fn parse_serve_args<I>(mut iter: I) -> Result<CliCommand, String>
where
    I: Iterator<Item = String>,
{
    let mut bind_addr = DEFAULT_BIND_ADDR;
    let mut db_path = PathBuf::from(DEFAULT_DB_PATH);
    let mut root_dir = PathBuf::from(".");
    let mut credentials_path = PathBuf::from("edge-credentials.json");
    let mut cursor_path = PathBuf::from("edge-sync-cursors.json");
    let mut hub_grpc_addr: Option<SocketAddr> = None;
    let mut hub_server_name = "localhost".to_owned();
    let mut cnsa_mode = false;
    let mut hub_kem_ek_hex: Option<String> = None;
    let mut zfix_cold_root_hex: Option<String> = std::env::var("ZETIK_ZFIX_COLD_ROOT")
        .ok()
        .filter(|v| !v.trim().is_empty());

    let mut license_dir: Option<PathBuf> = None;
    let mut license_cold_root_hex: Option<String> = std::env::var(LICENSE_COLD_ROOT_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut zdiag_operator_recipient: Option<String> = std::env::var(ZDIAG_OPERATOR_RECIPIENT_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty());

    let mut ha_role: Option<NodeRole> = None;
    let mut ha_cluster = DEFAULT_HA_CLUSTER_NAME.to_owned();
    let mut ha_node_id: Option<u64> = None;
    let mut ha_raft_bind = DEFAULT_RAFT_BIND_ADDR;
    let mut ha_advertised_url: Option<String> = None;
    let mut ha_peers: Vec<PeerInfo> = Vec::new();
    let mut ha_bootstrap = false;
    let mut ha_proxy_bind: Option<SocketAddr> = None;
    let mut ha_cluster_secret_hex: Option<String> = std::env::var("ZETIK_HA_CLUSTER_SECRET")
        .ok()
        .filter(|v| !v.trim().is_empty());

    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--bind" => {
                let raw = iter.next().ok_or("--bind requires a value")?;
                bind_addr = raw
                    .parse()
                    .map_err(|err| format!("invalid --bind `{raw}`: {err}"))?;
            }
            "--db" => {
                db_path = PathBuf::from(iter.next().ok_or("--db requires a value")?);
            }
            "--root" => {
                root_dir = PathBuf::from(iter.next().ok_or("--root requires a value")?);
            }
            "--credentials" => {
                credentials_path =
                    PathBuf::from(iter.next().ok_or("--credentials requires a value")?);
            }
            "--cursor-file" => {
                cursor_path = PathBuf::from(iter.next().ok_or("--cursor-file requires a value")?);
            }
            "--hub-grpc" => {
                let raw = iter.next().ok_or("--hub-grpc requires a value")?;
                hub_grpc_addr = Some(
                    raw.parse()
                        .map_err(|err| format!("invalid --hub-grpc `{raw}`: {err}"))?,
                );
            }
            "--hub-server-name" => {
                hub_server_name = iter.next().ok_or("--hub-server-name requires a value")?;
            }
            "--cnsa-mode" => {
                cnsa_mode = true;
            }
            "--hub-kem-ek-hex" => {
                hub_kem_ek_hex = Some(iter.next().ok_or("--hub-kem-ek-hex requires a value")?);
            }
            "--zfix-cold-root-hex" => {
                zfix_cold_root_hex =
                    Some(iter.next().ok_or("--zfix-cold-root-hex requires a value")?);
            }
            "--license-dir" => {
                license_dir = Some(PathBuf::from(
                    iter.next().ok_or("--license-dir requires a value")?,
                ));
            }
            "--license-cold-root-hex" => {
                license_cold_root_hex = Some(
                    iter.next()
                        .ok_or("--license-cold-root-hex requires a value")?,
                );
            }
            "--zdiag-operator-recipient" => {
                zdiag_operator_recipient = Some(
                    iter.next()
                        .ok_or("--zdiag-operator-recipient requires a value")?,
                );
            }
            "--ha-role" => {
                let raw = iter
                    .next()
                    .ok_or("--ha-role requires `edge` or `witness`")?;
                ha_role = Some(match raw.as_str() {
                    "edge" => NodeRole::Edge,
                    "witness" => NodeRole::Witness,
                    other => {
                        return Err(format!(
                            "invalid --ha-role `{other}` (expected `edge` or `witness`)"
                        ));
                    }
                });
            }
            "--ha-cluster" => {
                ha_cluster = iter.next().ok_or("--ha-cluster requires a value")?;
            }
            "--ha-node-id" => {
                let raw = iter.next().ok_or("--ha-node-id requires a value")?;
                ha_node_id = Some(
                    raw.parse()
                        .map_err(|err| format!("invalid --ha-node-id `{raw}`: {err}"))?,
                );
            }
            "--ha-raft-bind" => {
                let raw = iter.next().ok_or("--ha-raft-bind requires a value")?;
                ha_raft_bind = raw
                    .parse()
                    .map_err(|err| format!("invalid --ha-raft-bind `{raw}`: {err}"))?;
            }
            "--ha-advertised-url" => {
                ha_advertised_url =
                    Some(iter.next().ok_or("--ha-advertised-url requires a value")?);
            }
            "--ha-peer" => {
                let raw = iter.next().ok_or("--ha-peer requires a value")?;
                ha_peers.push(parse_peer_spec(&raw)?);
            }
            "--ha-bootstrap" => {
                ha_bootstrap = true;
            }
            "--ha-proxy-bind" => {
                let raw = iter.next().ok_or("--ha-proxy-bind requires a value")?;
                ha_proxy_bind = Some(
                    raw.parse()
                        .map_err(|err| format!("invalid --ha-proxy-bind `{raw}`: {err}"))?,
                );
            }
            "--ha-cluster-secret-hex" => {
                ha_cluster_secret_hex = Some(
                    iter.next()
                        .ok_or("--ha-cluster-secret-hex requires a 64-char hex value")?,
                );
            }
            other => return Err(format!("unknown serve flag `{other}`")),
        }
    }

    let ha = if let Some(role) = ha_role {
        let node_id = ha_node_id.ok_or("--ha-node-id is required when --ha-role is set")?;
        if role == NodeRole::Witness && hub_grpc_addr.is_some() {
            return Err("--hub-grpc cannot be used with --ha-role witness".to_owned());
        }
        if role == NodeRole::Witness && ha_proxy_bind.is_some() {
            return Err("--ha-proxy-bind cannot be used with --ha-role witness".to_owned());
        }
        let cluster_auth_secret = match ha_cluster_secret_hex {
            Some(hex_str) => {
                let bytes = decode_hex_bytes(&hex_str)?;
                let arr: [u8; 32] = bytes.try_into().map_err(|_| {
                    "HA cluster secret must be exactly 32 bytes (64 hex chars)".to_owned()
                })?;
                Some(arr)
            }
            None => None,
        };
        Some(HaCliOptions {
            role,
            cluster_name: ha_cluster,
            node_id,
            raft_bind_addr: ha_raft_bind,
            advertised_http_url: ha_advertised_url,
            peers: ha_peers,
            bootstrap: ha_bootstrap,
            proxy_bind_addr: ha_proxy_bind,
            cluster_auth_secret,
        })
    } else {
        if hub_grpc_addr.is_none() && license_dir.is_none() {
            return Err(
                "standalone serve mode needs --hub-grpc, --license-dir (air-gap), or both"
                    .to_owned(),
            );
        }
        None
    };
    let license_cold_root = license_cold_root_hex
        .as_deref()
        .map(parse_license_cold_root)
        .transpose()?;
    if license_dir.is_some() && license_cold_root.is_none() {
        return Err(format!(
            "--license-dir needs the License Cold Root (--license-cold-root-hex or {LICENSE_COLD_ROOT_ENV})"
        ));
    }

    Ok(CliCommand::Serve(Box::new(ServeCliOptions {
        bind_addr,
        db_path,
        root_dir,
        credentials_path,
        cursor_path,
        hub_grpc_addr,
        hub_server_name,
        cnsa_mode,
        hub_kem_ek_hex,
        zfix_cold_root: zfix_cold_root_hex
            .as_deref()
            .map(parse_zfix_cold_root)
            .transpose()?,
        license_dir,
        license_cold_root,
        zdiag_operator_recipient: zdiag_operator_recipient
            .as_deref()
            .map(parse_zdiag_recipient_spec)
            .transpose()?,
        ha,
    })))
}

/// Decodes the hex-encoded Cold Root composite verifying key that authorizes `.zfix` patches.
fn parse_zfix_cold_root(hex: &str) -> Result<CompositeVerifyingKey, String> {
    let bytes = decode_hex_bytes(hex)?;
    CompositeVerifyingKey::from_bytes(bytes)
        .map_err(|err| format!("invalid .zfix Cold Root verifying key: {err}"))
}

/// Decodes the hex-encoded License Cold Root verifying key (suite `0x22`, SLH-DSA).
fn parse_license_cold_root(hex: &str) -> Result<CompositeVerifyingKey, String> {
    let bytes = decode_hex_bytes(hex)?;
    CompositeVerifyingKey::from_bytes(bytes)
        .map_err(|err| format!("invalid License Cold Root verifying key: {err}"))
}

/// Opens the persistent `.zlic` license port, anchored on the newest ledger row.
fn open_license_port(
    state_dir: PathBuf,
    cold_root: CompositeVerifyingKey,
    store: &EdgeStore,
) -> Result<Arc<ZlicLicensePort>, String> {
    let verifier = LicenseVerifier::with_cold_root(cold_root)
        .map_err(|err| format!("invalid License Cold Root: {err}"))?;
    let mut config = ZlicLicenseConfig::new(state_dir, verifier, Arc::new(SystemLicenseClock));
    config.trusted_anchor_unix_ms =
        newest_ledger_unix_ms(store).map_err(|err| format!("cannot read the ledger: {err}"))?;
    ZlicLicensePort::open(config)
        .map(Arc::new)
        .map_err(|err| format!("cannot open the license state: {err}"))
}

/// Opens the `.zlic` license port of an HA voter, before its store opens.
///
/// The voter store is not open yet, so the clock anchor relies on the persisted
/// high-water mark alone.
fn open_ha_license_port(
    state_dir: PathBuf,
    cold_root: CompositeVerifyingKey,
) -> Result<Arc<ZlicLicensePort>, String> {
    let verifier = LicenseVerifier::with_cold_root(cold_root)
        .map_err(|err| format!("invalid License Cold Root: {err}"))?;
    let config = ZlicLicenseConfig::new(state_dir, verifier, Arc::new(SystemLicenseClock));
    ZlicLicensePort::open(config)
        .map(Arc::new)
        .map_err(|err| format!("cannot open the license state: {err}"))
}

fn decode_hex_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let trimmed = hex.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err("hex string must have even length".to_owned());
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for chunk in trimmed.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(chunk).map_err(|_| "invalid UTF-8 in hex".to_owned())?;
        let byte = u8::from_str_radix(s, 16).map_err(|err| format!("invalid hex byte: {err}"))?;
        out.push(byte);
    }
    Ok(out)
}

fn build_hub_sync_config(
    hub_grpc_addr: SocketAddr,
    hub_server_name: String,
    root_dir: &Path,
    credentials_path: &Path,
    cursor_path: &Path,
    cnsa_mode: bool,
    hub_kem_ek_hex: Option<String>,
) -> Result<HubSyncConfig, String> {
    let mut sync_cfg = HubSyncConfig::new(hub_grpc_addr, root_dir, credentials_path, cursor_path);
    sync_cfg.hub_server_name = hub_server_name;
    sync_cfg.cnsa_mode = cnsa_mode;
    if let Some(hex) = hub_kem_ek_hex {
        sync_cfg.hub_kem_ek_bytes = Some(decode_hex_bytes(&hex)?);
    }
    Ok(sync_cfg)
}

/// Standalone Hub sync session, run only while the license grants `HubSync`.
struct HubSyncService {
    config: HubSyncConfig,
    store: EdgeStore,
    pool_policy: EnterpriseSerialPoolPolicy,
    mutation_hook: EnterpriseMutationHook,
    handle: Option<HubSyncHandle>,
}

impl EntitledService for HubSyncService {
    fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    fn start(&mut self) -> Result<(), EdgeEnterpriseError> {
        let handle = HubSyncSession::start(
            self.config.clone(),
            self.store.clone(),
            self.pool_policy.clone(),
            self.mutation_hook.clone(),
        )?;
        self.handle = Some(handle);
        Ok(())
    }

    fn stop(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let handle = self.handle.take();
        Box::pin(async move {
            if let Some(handle) = handle {
                handle.stop().await;
            }
        })
    }
}

fn print_usage() {
    println!(
        "zetik-edge-enterprise — Commercial Edge runtime with PQC mTLS Hub sync and HA Cluster"
    );
    println!();
    println!("USAGE:");
    println!(
        "  zetik-edge-enterprise enroll --hub-url <url> --token <token> --credentials <path> [--root <dir>] [--hostname <name>] [--display-name <name>]"
    );
    println!(
        "  zetik-edge-enterprise serve --hub-grpc <addr> --credentials <path> [--db <path>] [--bind 127.0.0.1:4175] [--root <dir>] [--cursor-file <path>] [--cnsa-mode --hub-kem-ek-hex <hex>] [--zfix-cold-root-hex <hex>] [--license-dir <dir> --license-cold-root-hex <hex>] [--zdiag-operator-recipient <id>=<hex>]"
    );
    println!(
        "  zetik-edge-enterprise serve --license-dir <dir> --license-cold-root-hex <hex> [--db <path>] [--bind 127.0.0.1:4175]   (air-gap, no Hub)"
    );
    println!(
        "  (the License Cold Root can also come from ZETIK_LICENSE_COLD_ROOT, the .zdiag operator recipient from ZETIK_ZDIAG_OPERATOR_RECIPIENT)"
    );
    println!(
        "  (the .zfix Cold Root verifying key can also come from ZETIK_ZFIX_COLD_ROOT; without it .zfix patches are refused)"
    );
    println!(
        "  zetik-edge-enterprise serve --ha-role edge|witness --ha-node-id <id> [--ha-cluster <name>] [--ha-raft-bind 127.0.0.1:4190] [--ha-peer <id>=<raft_addr>[=<http_url>|witness]] [--ha-bootstrap] [--ha-proxy-bind <addr>] [--hub-grpc <addr> --credentials <path>]"
    );
    println!("  zetik-edge-enterprise {REPLAY_CLI_USAGE}");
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

#[expect(
    clippy::too_many_lines,
    reason = "HA serve lifecycle wires node startup, bootstrap, optional LAN proxy, and graceful shutdown"
)]
async fn run_ha_serve(opts: ServeCliOptions, ha_opts: HaCliOptions) -> ExitCode {
    let mut ha_cfg = match ha_opts.role {
        NodeRole::Edge => HaNodeConfig::edge(ha_opts.cluster_name, ha_opts.node_id),
        NodeRole::Witness => HaNodeConfig::witness(ha_opts.cluster_name, ha_opts.node_id),
    };
    ha_cfg.raft_bind_addr = ha_opts.raft_bind_addr;
    ha_cfg.advertised_http_url = ha_opts.advertised_http_url;
    ha_cfg.cluster_auth_secret = ha_opts.cluster_auth_secret;

    let mut license_port: Option<Arc<ZlicLicensePort>> = None;
    let (enterprise_cfg, store_cfg, signing_key) = match ha_opts.role {
        NodeRole::Witness => (HaEnterpriseConfig::witness(ha_cfg), None, None),
        NodeRole::Edge => {
            let key = match load_or_generate_signing_key(&opts.root_dir, &opts.db_path) {
                Ok(k) => k,
                Err(err) => {
                    eprintln!("error loading signing key: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let hub_sync = match opts.hub_grpc_addr {
                Some(addr) => match build_hub_sync_config(
                    addr,
                    opts.hub_server_name,
                    &opts.root_dir,
                    &opts.credentials_path,
                    &opts.cursor_path,
                    opts.cnsa_mode,
                    opts.hub_kem_ek_hex,
                ) {
                    Ok(cfg) => Some(cfg),
                    Err(err) => {
                        eprintln!("invalid Hub sync configuration: {err}");
                        return ExitCode::from(2);
                    }
                },
                None => None,
            };
            let mut cfg = HaEnterpriseConfig::edge(ha_cfg, hub_sync);
            cfg.http_bind_addr = Some(opts.bind_addr);
            cfg.zfix_cold_root = opts.zfix_cold_root;
            cfg.zdiag_operator_recipient = opts.zdiag_operator_recipient;
            if let (Some(dir), Some(cold_root)) = (opts.license_dir, opts.license_cold_root) {
                match open_ha_license_port(dir, cold_root) {
                    Ok(port) => {
                        cfg.entitlement = Some(Arc::clone(&port) as Arc<dyn EntitlementProvider>);
                        cfg.license = Some(Arc::clone(&port) as Arc<dyn zetik_edge::LicensePort>);
                        license_port = Some(port);
                    }
                    Err(err) => {
                        eprintln!("error: {err}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            (cfg, Some(EdgeStoreConfig::new(&opts.db_path)), Some(key))
        }
    };

    let handle = match HaEnterpriseNode::start(
        enterprise_cfg,
        store_cfg,
        signing_key,
        Arc::new(SystemClock),
    )
    .await
    {
        Ok(h) => h,
        Err(err) => {
            eprintln!("error starting Edge HA node: {err}");
            return ExitCode::FAILURE;
        }
    };

    if ha_opts.bootstrap {
        let mut peers = ha_opts.peers;
        let self_info = handle.ha().peer_info();
        if !peers.iter().any(|p| p.node_id == self_info.node_id) {
            peers.push(self_info);
        }
        if let Err(err) = handle.ha().initialize_cluster(&peers).await {
            eprintln!("error bootstrapping Edge HA cluster: {err}");
            handle.shutdown().await;
            return ExitCode::FAILURE;
        }
    }

    let proxy_handle = if let Some(proxy_bind) = ha_opts.proxy_bind_addr {
        let proxy_cfg = LanLeaderProxyConfig {
            bind_addr: proxy_bind,
            ..LanLeaderProxyConfig::default()
        };
        match LanLeaderProxy::start(proxy_cfg, vec![handle.ha().subscribe_leadership()]).await {
            Ok(p) => {
                println!("HA LAN leader proxy listening on {}", p.local_addr());
                Some(p)
            }
            Err(err) => {
                eprintln!("error binding HA LAN leader proxy: {err}");
                handle.shutdown().await;
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    println!(
        "zetik-edge-enterprise HA voter {} ({:?}) listening on Raft {}{}",
        handle.ha().node_id(),
        ha_opts.role,
        handle.ha().raft_addr(),
        handle
            .edge_server_addr()
            .map_or_else(String::new, |addr| format!(" / HTTP {addr}"))
    );

    let upkeep = match (&license_port, handle.edge_server()) {
        (Some(port), Some(server)) => Some(spawn_license_upkeep(
            server.clone(),
            Arc::clone(port),
            LICENSE_UPKEEP_PERIOD,
        )),
        _ => None,
    };

    let _ = tokio::signal::ctrl_c().await;
    if let Some(task) = upkeep {
        task.abort();
    }
    if let Some(port) = &license_port {
        if let Some(server) = handle.edge_server() {
            let _ = server.flush_license_audit_events().await;
        }
        if let Err(err) = port.persist_high_water() {
            eprintln!("warning: cannot persist the license clock high-water mark: {err}");
        }
    }
    if let Some(proxy) = proxy_handle {
        proxy.shutdown().await;
    }
    handle.shutdown().await;
    ExitCode::SUCCESS
}

/// Serves one standalone Edge node, synced to a Hub, licensed by `.zlic`, or both.
#[expect(
    clippy::too_many_lines,
    reason = "standalone serve wires the store, optional Hub sync, optional .zlic license, and shutdown"
)]
async fn run_standalone_serve(opts: ServeCliOptions) -> ExitCode {
    let ServeCliOptions {
        bind_addr,
        db_path,
        root_dir,
        credentials_path,
        cursor_path,
        hub_grpc_addr,
        hub_server_name,
        cnsa_mode,
        hub_kem_ek_hex,
        zfix_cold_root,
        license_dir,
        license_cold_root,
        zdiag_operator_recipient,
        ha: _,
    } = opts;
    let signing_key = match load_or_generate_signing_key(&root_dir, &db_path) {
        Ok(k) => k,
        Err(err) => {
            eprintln!("error loading signing key: {err}");
            return ExitCode::FAILURE;
        }
    };
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();

    let mut store_cfg = EdgeStoreConfig::new(&db_path);
    store_cfg.serial_pool_policy = Arc::new(pool_policy.clone());
    store_cfg.mutation_hook = Arc::new(mutation_hook.clone());

    let store = match EdgeStore::open(&store_cfg, signing_key, Arc::new(SystemClock)) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error opening EdgeStore: {err}");
            return ExitCode::FAILURE;
        }
    };

    let license_port = match (license_dir, license_cold_root) {
        (Some(dir), Some(cold_root)) => match open_license_port(dir, cold_root, &store) {
            Ok(port) => Some(port),
            Err(err) => {
                eprintln!("error: {err}");
                let _ = store.shutdown();
                return ExitCode::FAILURE;
            }
        },
        _ => None,
    };
    let entitlement: Arc<dyn EntitlementProvider> = match &license_port {
        Some(port) => Arc::clone(port) as Arc<dyn EntitlementProvider>,
        None => Arc::new(EnterpriseEntitlementProvider),
    };

    // The license upkeep starts and stops Hub sync as the license grants or withdraws
    // HubSync; without a license port the Enterprise provider always grants it.
    let mut hub_sync = match hub_grpc_addr {
        Some(addr) => {
            let sync_cfg = match build_hub_sync_config(
                addr,
                hub_server_name,
                &root_dir,
                &credentials_path,
                &cursor_path,
                cnsa_mode,
                hub_kem_ek_hex,
            ) {
                Ok(cfg) => cfg,
                Err(err) => {
                    eprintln!("invalid Hub sync configuration: {err}");
                    let _ = store.shutdown();
                    return ExitCode::from(2);
                }
            };
            Some(HubSyncService {
                config: sync_cfg,
                store: store.clone(),
                pool_policy,
                mutation_hook,
                handle: None,
            })
        }
        None => None,
    };
    if let Some(service) = hub_sync.as_mut() {
        if entitlement.is_enabled(EdgeCapability::HubSync) {
            if let Err(err) = service.start() {
                eprintln!("error starting Hub sync session: {err}");
                let _ = store.shutdown();
                return ExitCode::FAILURE;
            }
        } else {
            eprintln!(
                "warning: the installed license does not grant HubSync; Hub sync stays off until it does"
            );
        }
    }

    let mut server_cfg = EdgeServerConfig {
        entitlement,
        zfix_cold_root,
        zdiag_operator_recipient,
        ..Default::default()
    };
    if let Some(port) = &license_port {
        server_cfg.license = Arc::clone(port) as Arc<dyn zetik_edge::LicensePort>;
    }

    let edge_server = match EdgeServer::new(store.clone(), Arc::new(SystemClock), server_cfg) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error initializing EdgeServer: {err}");
            if let Some(sync) = hub_sync.as_mut() {
                sync.stop().await;
            }
            let _ = store.shutdown();
            return ExitCode::FAILURE;
        }
    };
    let server_handle = match edge_server.spawn(bind_addr).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("error binding EdgeServer: {err}");
            if let Some(sync) = hub_sync.as_mut() {
                sync.stop().await;
            }
            let _ = store.shutdown();
            return ExitCode::FAILURE;
        }
    };
    let upkeep = match &license_port {
        Some(port) => {
            let mut upkeep = LicenseUpkeep::new(edge_server.clone(), Arc::clone(port));
            if let Some(service) = hub_sync.take() {
                upkeep = upkeep.with_service(EdgeCapability::HubSync, Box::new(service));
            }
            Some(upkeep.spawn(LICENSE_UPKEEP_PERIOD))
        }
        None => None,
    };

    let mode = match (hub_grpc_addr, &license_port) {
        (Some(addr), _) => format!("Hub gRPC {addr}"),
        (None, Some(_)) => "air-gap, .zlic license".to_owned(),
        (None, None) => "standalone".to_owned(),
    };
    println!(
        "zetik-edge-enterprise listening on {} ({mode})",
        server_handle.local_addr()
    );

    let _ = tokio::signal::ctrl_c().await;
    if let Some(upkeep) = upkeep {
        upkeep.shutdown().await;
    }
    if let Some(port) = &license_port {
        let _ = edge_server.flush_license_audit_events().await;
        if let Err(err) = port.persist_high_water() {
            eprintln!("warning: cannot persist the license clock high-water mark: {err}");
        }
    }
    if let Some(sync) = hub_sync.as_mut() {
        sync.stop().await;
    }
    server_handle.shutdown().await;
    let _ = store.shutdown();
    ExitCode::SUCCESS
}

#[tokio::main]
async fn main() -> ExitCode {
    let cmd = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            return ExitCode::from(2);
        }
    };

    match cmd {
        CliCommand::Help => {
            print_usage();
            ExitCode::SUCCESS
        }
        CliCommand::AssistReplay(args) => run_assist_replay(&args).await,
        CliCommand::Enroll {
            hub_url,
            token,
            root_dir,
            credentials_path,
            hostname,
            display_name,
        } => {
            let opts = EnrollOptions {
                hub_http_url: hub_url,
                enrollment_token: token,
                hostname,
                display_name,
            };
            match enroll_edge_node(&opts).await {
                Ok(creds) => {
                    if let Err(err) = creds.save_confined(&root_dir, &credentials_path) {
                        eprintln!("error saving credentials: {err}");
                        return ExitCode::FAILURE;
                    }
                    println!(
                        "enrolled edge node `{}` (tenant `{}`, site `{}`, valid until {})",
                        creds.edge_node_id, creds.tenant_id, creds.site_id, creds.not_after
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("enrollment failed: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        CliCommand::Serve(mut serve_opts) => {
            if let Some(ha_opts) = serve_opts.ha.take() {
                return run_ha_serve(*serve_opts, ha_opts).await;
            }
            run_standalone_serve(*serve_opts).await
        }
    }
}
