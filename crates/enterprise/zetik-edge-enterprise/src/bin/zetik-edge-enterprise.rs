//! Commercial `zetik-edge-enterprise` daemon with one-command enrollment and PQC Hub sync.

// Rust guideline compliant 2026-10-09

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, SystemClock};
use zetik_edge_enterprise::{
    EnrollOptions, EnterpriseEntitlementProvider, EnterpriseMutationHook,
    EnterpriseSerialPoolPolicy, HubSyncConfig, HubSyncSession, enroll_edge_node,
};

/// Default loopback HTTP/SSE bind address for `zetik-edge-enterprise`.
const DEFAULT_BIND_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4175);

/// Default SQLite WAL database filename.
const DEFAULT_DB_PATH: &str = "zetik-edge-enterprise.db";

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
    Serve {
        bind_addr: SocketAddr,
        db_path: PathBuf,
        root_dir: PathBuf,
        credentials_path: PathBuf,
        cursor_path: PathBuf,
        hub_grpc_addr: SocketAddr,
        hub_server_name: String,
        cnsa_mode: bool,
        hub_kem_ek_hex: Option<String>,
    },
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
        other => Err(format!(
            "unknown subcommand `{other}` (use `enroll` or `serve`)"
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
            other => return Err(format!("unknown serve flag `{other}`")),
        }
    }

    Ok(CliCommand::Serve {
        bind_addr,
        db_path,
        root_dir,
        credentials_path,
        cursor_path,
        hub_grpc_addr: hub_grpc_addr.ok_or("--hub-grpc is required")?,
        hub_server_name,
        cnsa_mode,
        hub_kem_ek_hex,
    })
}

fn load_or_generate_signing_key(db_path: &Path) -> Result<CompositeSigningKey, String> {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".key");
    let key_path = PathBuf::from(os);
    if key_path.exists() {
        let bytes = std::fs::read(&key_path)
            .map_err(|err| format!("read signing key `{}`: {err}", key_path.display()))?;
        let seed: [u8; 64] = bytes
            .try_into()
            .map_err(|_| "signing key seed file must be exactly 64 bytes".to_owned())?;
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
            .map_err(|err| format!("derive composite signing key: {err}"))
    } else {
        let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
            .map_err(|err| format!("generate composite signing key: {err}"))?;
        Ok(key)
    }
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

fn print_usage() {
    println!("zetik-edge-enterprise — Commercial Edge runtime with PQC mTLS Hub sync");
    println!();
    println!("USAGE:");
    println!(
        "  zetik-edge-enterprise enroll --hub-url <url> --token <token> --credentials <path> [--root <dir>] [--hostname <name>] [--display-name <name>]"
    );
    println!(
        "  zetik-edge-enterprise serve --hub-grpc <addr> --credentials <path> [--db <path>] [--bind 127.0.0.1:4175] [--root <dir>] [--cursor-file <path>] [--cnsa-mode --hub-kem-ek-hex <hex>]"
    );
}

#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "CLI entrypoint dispatches enroll and serve subcommands cleanly"
)]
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
        CliCommand::Serve {
            bind_addr,
            db_path,
            root_dir,
            credentials_path,
            cursor_path,
            hub_grpc_addr,
            hub_server_name,
            cnsa_mode,
            hub_kem_ek_hex,
        } => {
            let signing_key = match load_or_generate_signing_key(&db_path) {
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

            let mut sync_cfg =
                HubSyncConfig::new(hub_grpc_addr, &root_dir, &credentials_path, &cursor_path);
            sync_cfg.hub_server_name = hub_server_name;
            sync_cfg.cnsa_mode = cnsa_mode;
            if let Some(hex) = hub_kem_ek_hex {
                match decode_hex_bytes(&hex) {
                    Ok(bytes) => sync_cfg.hub_kem_ek_bytes = Some(bytes),
                    Err(err) => {
                        eprintln!("invalid --hub-kem-ek-hex: {err}");
                        return ExitCode::from(2);
                    }
                }
            }

            let sync_handle =
                match HubSyncSession::start(sync_cfg, store.clone(), pool_policy, mutation_hook) {
                    Ok(h) => h,
                    Err(err) => {
                        eprintln!("error starting Hub sync session: {err}");
                        return ExitCode::FAILURE;
                    }
                };

            let server_cfg = EdgeServerConfig {
                entitlement: Arc::new(EnterpriseEntitlementProvider),
                ..Default::default()
            };

            let edge_server =
                match EdgeServer::new(store.clone(), Arc::new(SystemClock), server_cfg) {
                    Ok(s) => s,
                    Err(err) => {
                        eprintln!("error initializing EdgeServer: {err}");
                        sync_handle.stop().await;
                        return ExitCode::FAILURE;
                    }
                };
            let server_handle = match edge_server.spawn(bind_addr).await {
                Ok(h) => h,
                Err(err) => {
                    eprintln!("error binding EdgeServer: {err}");
                    sync_handle.stop().await;
                    return ExitCode::FAILURE;
                }
            };

            println!(
                "zetik-edge-enterprise listening on {} (Hub gRPC {})",
                server_handle.local_addr(),
                hub_grpc_addr
            );

            let _ = tokio::signal::ctrl_c().await;
            sync_handle.stop().await;
            server_handle.shutdown().await;
            let _ = store.shutdown();
            ExitCode::SUCCESS
        }
    }
}
