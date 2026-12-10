//! `zetik-hub` multi-site central control plane binary entrypoint.

// Rust guideline compliant 2026-10-09

use std::env;
use std::net::SocketAddr;
use std::process::ExitCode;

use zetik_hub::{DEFAULT_HUB_BIND_ADDR, HubConfig, HubServer, HubStore, PgTlsMode};

#[tokio::main]
async fn main() -> ExitCode {
    let Ok(database_url) = env::var("ZETIK_HUB_DATABASE_URL") else {
        eprintln!("ZETIK_HUB_DATABASE_URL is required");
        return ExitCode::FAILURE;
    };

    let mut config = HubConfig::new(database_url);
    if let Ok(raw_addr) = env::var("ZETIK_HUB_BIND_ADDR") {
        match raw_addr.parse::<SocketAddr>() {
            Ok(addr) => config.bind_addr = addr,
            Err(err) => {
                eprintln!("invalid ZETIK_HUB_BIND_ADDR `{raw_addr}`: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        config.bind_addr = DEFAULT_HUB_BIND_ADDR;
    }

    if let Ok(mode) = env::var("ZETIK_HUB_PG_TLS_MODE") {
        match mode.to_ascii_lowercase().as_str() {
            "prefer" => config.pg_tls_mode = PgTlsMode::Prefer,
            "require" => config.pg_tls_mode = PgTlsMode::Require,
            "disable" => config.pg_tls_mode = PgTlsMode::Disable,
            other => {
                eprintln!("invalid ZETIK_HUB_PG_TLS_MODE `{other}` (use prefer|require|disable)");
                return ExitCode::FAILURE;
            }
        }
    }

    let store = match HubStore::connect(&config).await {
        Ok(s) => s,
        Err(err) => {
            eprintln!("failed to initialize zetik-hub store: {err}");
            return ExitCode::FAILURE;
        }
    };

    let handle = match HubServer::bind(&config, store).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("failed to bind zetik-hub server: {err}");
            return ExitCode::FAILURE;
        }
    };

    if tokio::signal::ctrl_c().await.is_ok() {
        handle.shutdown().await;
    }
    ExitCode::SUCCESS
}
