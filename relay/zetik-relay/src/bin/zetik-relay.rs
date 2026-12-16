//! Standalone CLI binary for the stateless blind `zetik-relay` HTTPS 443 server.

// Rust guideline compliant 2026-10-09

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use rcgen::{CertificateParams, SigningKey};
use zetik_crypto::Ed25519TlsKey;
use zetik_http_guard::{ZetikEnv, validate_production_token};
use zetik_relay::{RelayConfig, RelayServer, RelayTlsConfig};

/// Default loopback bind address for `zetik-relay`.
const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8443";

struct DevEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl DevEd25519Signer {
    fn generate() -> Result<Self, String> {
        let key = Ed25519TlsKey::generate().map_err(|err| format!("ed25519 keygen: {err}"))?;
        let pub_bytes = key.public_key_bytes();
        Ok(Self { key, pub_bytes })
    }
}

impl rcgen::PublicKeyData for DevEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for DevEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

fn print_usage() {
    println!(
        "zetik-relay — Stateless blind HTTPS 443 relay for Zetik remote support & ERP cloud tunnels\n\
         \n\
         USAGE:\n\
         \x20 zetik-relay [--bind <addr>] (--self-signed-dev | --cert-der <path> --key-der <path>) [--node-token <node_id=token>]\n\
         \n\
         OPTIONS:\n\
         \x20 --bind <addr>               TCP socket address to bind (default: {DEFAULT_BIND_ADDR})\n\
         \x20 --cert-der <path>           Path to DER-encoded X.509 certificate\n\
         \x20 --key-der <path>            Path to PKCS#8 DER-encoded private key\n\
         \x20 --self-signed-dev           Generate an ephemeral self-signed localhost TLS 1.3 cert\n\
         \x20 --node-token <id=token>     Register a persistent ERP node tunnel credential (repeatable;\n\
         \x20                             also reads comma-separated entries from ZETIK_RELAY_NODE_TOKENS)\n\
         \x20 -h, --help                  Show this help message"
    );
}

struct CliArgs {
    bind: SocketAddr,
    cert_der: Option<PathBuf>,
    key_der: Option<PathBuf>,
    self_signed_dev: bool,
    node_tokens: Vec<(String, String)>,
    show_help: bool,
}

fn parse_node_token_pair(raw: &str) -> Result<(String, String), String> {
    let Some((node_id, token)) = raw.split_once('=') else {
        return Err(format!(
            "invalid --node-token `{raw}`: expected `<node_id>=<token>`"
        ));
    };
    let node_id = node_id.trim();
    let token = token.trim();
    if node_id.is_empty() || token.is_empty() {
        return Err(format!(
            "invalid --node-token `{raw}`: both node_id and token must be non-empty"
        ));
    }
    Ok((node_id.to_owned(), token.to_owned()))
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs, String> {
    let mut iter = args.into_iter().skip(1);
    let mut bind: SocketAddr = DEFAULT_BIND_ADDR
        .parse()
        .map_err(|err| format!("invalid default bind addr: {err}"))?;
    let mut cert_der = None;
    let mut key_der = None;
    let mut self_signed_dev = false;
    let mut node_tokens = Vec::new();

    if let Ok(env_tokens) = std::env::var("ZETIK_RELAY_NODE_TOKENS") {
        for entry in env_tokens
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            node_tokens.push(parse_node_token_pair(entry)?);
        }
    }

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                return Ok(CliArgs {
                    bind,
                    cert_der,
                    key_der,
                    self_signed_dev,
                    node_tokens,
                    show_help: true,
                });
            }
            "--bind" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --bind".to_owned())?;
                bind = raw
                    .parse()
                    .map_err(|err| format!("invalid --bind address `{raw}`: {err}"))?;
            }
            "--cert-der" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --cert-der".to_owned())?;
                cert_der = Some(PathBuf::from(raw));
            }
            "--key-der" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --key-der".to_owned())?;
                key_der = Some(PathBuf::from(raw));
            }
            "--self-signed-dev" => {
                self_signed_dev = true;
            }
            "--node-token" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --node-token".to_owned())?;
                node_tokens.push(parse_node_token_pair(&raw)?);
            }
            other => {
                return Err(format!("unknown argument `{other}`"));
            }
        }
    }

    Ok(CliArgs {
        bind,
        cert_der,
        key_der,
        self_signed_dev,
        node_tokens,
        show_help: false,
    })
}

fn build_tls_config(cli: &CliArgs) -> Result<RelayTlsConfig, String> {
    if cli.self_signed_dev {
        let signer = DevEd25519Signer::generate()?;
        let mut params = CertificateParams::new(vec!["localhost".to_owned()])
            .map_err(|err| format!("cert params: {err}"))?;
        params.serial_number = Some(rcgen::SerialNumber::from(1_u64));
        let cert = params
            .self_signed(&signer)
            .map_err(|err| format!("self-signed cert: {err}"))?;
        let pkcs8 = signer.key.to_pkcs8_der();
        return RelayTlsConfig::from_der(&[cert.der().to_vec()], pkcs8.as_bytes())
            .map_err(|err| format!("relay TLS config: {err}"));
    }

    let cert_path = cli.cert_der.as_ref().ok_or_else(|| {
        "either --self-signed-dev or --cert-der + --key-der is required".to_owned()
    })?;
    let key_path = cli
        .key_der
        .as_ref()
        .ok_or_else(|| "both --cert-der and --key-der must be provided".to_owned())?;

    let cert_bytes = std::fs::read(cert_path)
        .map_err(|err| format!("failed to read {}: {err}", cert_path.display()))?;
    let key_bytes = std::fs::read(key_path)
        .map_err(|err| format!("failed to read {}: {err}", key_path.display()))?;

    RelayTlsConfig::from_der(&[cert_bytes], &key_bytes)
        .map_err(|err| format!("relay TLS config: {err}"))
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match parse_args(std::env::args()) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}");
            eprintln!("run `zetik-relay --help` for usage");
            return ExitCode::FAILURE;
        }
    };

    if cli.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let env = match ZetikEnv::from_env() {
        Ok(env) => env,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if env.is_production() {
        if cli.self_signed_dev {
            eprintln!(
                "error: ZETIK_ENV=production forbids --self-signed-dev (provide --cert-der and --key-der)"
            );
            return ExitCode::FAILURE;
        }
        for (node_id, token) in &cli.node_tokens {
            if let Err(err) =
                validate_production_token(env, token, &format!("node tunnel token for `{node_id}`"))
            {
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        }
    }

    let tls_config = match build_tls_config(&cli) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let server = RelayServer::new(RelayConfig::default(), tls_config);
    for (node_id, token) in &cli.node_tokens {
        if let Err(err) = server.register_node_credential(node_id.clone(), token) {
            eprintln!("failed to register node credential for `{node_id}`: {err}");
            return ExitCode::FAILURE;
        }
    }
    let handle = match server.spawn(cli.bind).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("failed to bind relay server: {err}");
            return ExitCode::FAILURE;
        }
    };

    println!("zetik-relay listening on https://{}", handle.local_addr());
    let _ = tokio::signal::ctrl_c().await;
    handle.shutdown().await;
    ExitCode::SUCCESS
}
