//! `zetik-hub` multi-site central control plane binary entrypoint.

// Rust guideline compliant 2026-12-11

use std::env;
use std::fs;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use zetik_crypto::CompositeVerifyingKey;
use zetik_hub::{
    DEFAULT_HUB_BIND_ADDR, HubConfig, HubGrpcSyncConfig, HubGrpcSyncServer, HubLicense,
    HubLicenseConfig, HubMtlsServer, HubServer, HubStore, ObjectLockMode, PgTlsMode, S3WormClient,
    S3WormConfig, spawn_hub_license_upkeep,
};
use zetik_license::{LicenseVerifier, SystemLicenseClock};

const DEFAULT_S3_REGION: &str = "us-east-1";
const S3_OUTBOX_POLL_INTERVAL: Duration = Duration::from_secs(5);
const S3_OUTBOX_BATCH_LIMIT: usize = 64;
/// Hex License Cold Root verifying key; enables the `.zlic` license runtime when set.
const LICENSE_COLD_ROOT_ENV: &str = "ZETIK_LICENSE_COLD_ROOT";
const LICENSE_UPKEEP_INTERVAL: Duration = Duration::from_secs(60);

fn parse_hex_32(raw: &str, var_name: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 {
        return Err(format!(
            "{var_name} must be 64 hexadecimal characters (32 bytes)"
        ));
    }
    let mut out = [0_u8; 32];
    for (idx, chunk) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let hex_pair = std::str::from_utf8(chunk)
            .map_err(|_| format!("{var_name} contains non-UTF-8 characters"))?;
        out[idx] = u8::from_str_radix(hex_pair, 16)
            .map_err(|_| format!("{var_name} contains invalid hexadecimal characters"))?;
    }
    Ok(out)
}

fn decode_hex_bytes(raw: &str, var_name: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(format!(
            "{var_name} must hold an even number of hex characters"
        ));
    }
    trimmed
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| {
            std::str::from_utf8(chunk)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| format!("{var_name} contains invalid hexadecimal characters"))
        })
        .collect()
}

/// Opens the `.zlic` license runtime when the License Cold Root is configured.
async fn open_license_from_env(store: &HubStore) -> Result<Option<Arc<HubLicense>>, String> {
    let Some(raw) = env::var(LICENSE_COLD_ROOT_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(None);
    };
    let bytes = decode_hex_bytes(&raw, LICENSE_COLD_ROOT_ENV)?;
    let cold_root = CompositeVerifyingKey::from_bytes(bytes)
        .map_err(|err| format!("invalid License Cold Root verifying key: {err}"))?;
    let verifier = LicenseVerifier::with_cold_root(cold_root)
        .map_err(|err| format!("invalid License Cold Root: {err}"))?;
    let config = HubLicenseConfig::new(verifier, Arc::new(SystemLicenseClock));
    HubLicense::open(store, config)
        .await
        .map(Some)
        .map_err(|err| format!("cannot open the hub license state: {err}"))
}

fn parse_optional_socket_addr(var_name: &str) -> Result<Option<SocketAddr>, String> {
    match env::var(var_name) {
        Ok(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<SocketAddr>()
            .map(Some)
            .map_err(|err| format!("invalid {var_name} `{raw}`: {err}")),
        _ => Ok(None),
    }
}

fn build_s3_worm_client_from_env() -> Result<Option<S3WormClient>, String> {
    let endpoint = env::var("ZETIK_HUB_S3_ENDPOINT")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let bucket = env::var("ZETIK_HUB_S3_BUCKET")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let access_key_id = env::var("ZETIK_HUB_S3_ACCESS_KEY_ID")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let secret_access_key = env::var("ZETIK_HUB_S3_SECRET_ACCESS_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty());

    let configured_count = [
        endpoint.is_some(),
        bucket.is_some(),
        access_key_id.is_some(),
        secret_access_key.is_some(),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();

    if configured_count == 0 {
        return Ok(None);
    }

    let (Some(endpoint), Some(bucket), Some(access_key_id), Some(secret_access_key)) =
        (endpoint, bucket, access_key_id, secret_access_key)
    else {
        return Err(
            "partial S3 configuration: set ZETIK_HUB_S3_ENDPOINT, ZETIK_HUB_S3_BUCKET, \
             ZETIK_HUB_S3_ACCESS_KEY_ID, and ZETIK_HUB_S3_SECRET_ACCESS_KEY together"
                .to_owned(),
        );
    };

    let region = env::var("ZETIK_HUB_S3_REGION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_S3_REGION.to_owned());

    let mut s3_cfg =
        S3WormConfig::production(endpoint, region, bucket, access_key_id, secret_access_key);

    if let Ok(lock_mode) = env::var("ZETIK_HUB_S3_LOCK_MODE") {
        match lock_mode.trim().to_ascii_lowercase().as_str() {
            "" | "compliance" => s3_cfg.object_lock_mode = ObjectLockMode::Compliance,
            "governance" => s3_cfg.object_lock_mode = ObjectLockMode::Governance,
            other => {
                return Err(format!(
                    "invalid ZETIK_HUB_S3_LOCK_MODE `{other}` (use compliance|governance)"
                ));
            }
        }
    }

    if let Ok(ca_pem_path) = env::var("ZETIK_HUB_S3_CA_PEM_PATH") {
        let trimmed = ca_pem_path.trim();
        if !trimmed.is_empty() {
            let ca_pem = fs::read_to_string(trimmed).map_err(|err| {
                format!("failed to read ZETIK_HUB_S3_CA_PEM_PATH `{trimmed}`: {err}")
            })?;
            s3_cfg.ca_pem = Some(ca_pem);
        }
    }

    S3WormClient::new(s3_cfg)
        .map(Some)
        .map_err(|err| format!("failed to initialize S3 WORM client: {err}"))
}

fn load_hub_config_from_env() -> Result<HubConfig, String> {
    let database_url = env::var("ZETIK_HUB_DATABASE_URL")
        .map_err(|_| "ZETIK_HUB_DATABASE_URL is required".to_owned())?;
    let ca_master_key_raw = env::var("ZETIK_HUB_CA_MASTER_KEY")
        .map_err(|_| "ZETIK_HUB_CA_MASTER_KEY is required (64 hex chars)".to_owned())?;
    let ca_master_key = parse_hex_32(&ca_master_key_raw, "ZETIK_HUB_CA_MASTER_KEY")?;

    let mut config = HubConfig::new(database_url);
    config.ca_master_key = Some(ca_master_key);
    config.bind_addr =
        parse_optional_socket_addr("ZETIK_HUB_BIND_ADDR")?.unwrap_or(DEFAULT_HUB_BIND_ADDR);

    if let Ok(mode) = env::var("ZETIK_HUB_PG_TLS_MODE") {
        match mode.to_ascii_lowercase().as_str() {
            "prefer" => config.pg_tls_mode = PgTlsMode::Prefer,
            "require" => config.pg_tls_mode = PgTlsMode::Require,
            "disable" => config.pg_tls_mode = PgTlsMode::Disable,
            other => {
                return Err(format!(
                    "invalid ZETIK_HUB_PG_TLS_MODE `{other}` (use prefer|require|disable)"
                ));
            }
        }
    }

    Ok(config)
}

fn spawn_s3_outbox_worker(
    store: HubStore,
    client: S3WormClient,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(S3_OUTBOX_POLL_INTERVAL);
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if let Err(err) = store.drain_s3_outbox(&client, S3_OUTBOX_BATCH_LIMIT).await {
                        eprintln!("S3 WORM outbox drain error: {err}");
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let config = match load_hub_config_from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };

    let grpc_bind_addr = match parse_optional_socket_addr("ZETIK_HUB_GRPC_BIND_ADDR") {
        Ok(addr) => addr,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let mtls_bind_addr = match parse_optional_socket_addr("ZETIK_HUB_MTLS_BIND_ADDR") {
        Ok(addr) => addr,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let s3_client = match build_s3_worm_client_from_env() {
        Ok(client) => client,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };

    let mut store = match HubStore::connect(&config).await {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to initialize zetik-hub store: {err}");
            return ExitCode::FAILURE;
        }
    };
    let license_upkeep = match open_license_from_env(&store).await {
        Ok(Some(license)) => {
            store = store.with_license(Arc::clone(&license));
            Some(spawn_hub_license_upkeep(license, LICENSE_UPKEEP_INTERVAL))
        }
        Ok(None) => None,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };

    let http_handle = match HubServer::bind(&config, store.clone()).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("failed to bind zetik-hub HTTP server: {err}");
            return ExitCode::FAILURE;
        }
    };

    let grpc_handle = if let Some(addr) = grpc_bind_addr {
        match HubGrpcSyncServer::bind(addr, store.clone(), HubGrpcSyncConfig::default()).await {
            Ok(h) => Some(h),
            Err(err) => {
                eprintln!("failed to bind zetik-hub gRPC sync server on {addr}: {err}");
                http_handle.shutdown().await;
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let mtls_handle = if let Some(addr) = mtls_bind_addr {
        match HubMtlsServer::bind(addr, store.clone()).await {
            Ok(h) => Some(h),
            Err(err) => {
                eprintln!("failed to bind zetik-hub mTLS server on {addr}: {err}");
                if let Some(grpc) = grpc_handle {
                    grpc.shutdown().await;
                }
                http_handle.shutdown().await;
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let (outbox_shutdown_tx, outbox_shutdown_rx) = watch::channel(false);
    let outbox_worker =
        s3_client.map(|client| spawn_s3_outbox_worker(store.clone(), client, outbox_shutdown_rx));

    if tokio::signal::ctrl_c().await.is_ok() {
        if let Some(upkeep) = license_upkeep {
            upkeep.abort();
        }
        let _ = outbox_shutdown_tx.send(true);
        if let Some(worker) = outbox_worker {
            let _ = worker.await;
        }
        if let Some(mtls) = mtls_handle {
            mtls.shutdown().await;
        }
        if let Some(grpc) = grpc_handle {
            grpc.shutdown().await;
        }
        http_handle.shutdown().await;
    }
    ExitCode::SUCCESS
}
