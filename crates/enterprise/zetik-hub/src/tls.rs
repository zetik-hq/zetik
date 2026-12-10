//! Pure-Rust TLS 1.3 connector construction for PostgreSQL using `rustls-pure`.

// Rust guideline compliant 2026-10-09

use std::io::Cursor;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::error::HubError;

/// Summary of the active pure-Rust TLS provider configured for `zetik-hub`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PureRustTlsSummary {
    /// Human-readable name of the active crypto provider.
    pub provider_name: String,
    /// Number of cipher suites offered by the provider.
    pub cipher_suite_count: usize,
    /// Number of key-exchange groups offered by the provider.
    pub kx_group_count: usize,
}

/// Inspects and validates the pure-Rust `rustls-pure` TLS crypto provider.
///
/// # Errors
///
/// Returns [`HubError::Tls`] if the pure-Rust client TLS configuration cannot be built.
pub fn verify_pure_rust_tls_provider() -> Result<PureRustTlsSummary, HubError> {
    let provider = rustls_pure::provider();
    let cipher_suite_count = provider.cipher_suites.len();
    let kx_group_count = provider.kx_groups.len();
    let _connector = build_pg_tls_connector(None)?;

    Ok(PureRustTlsSummary {
        provider_name: "rustls-pure".to_owned(),
        cipher_suite_count,
        kx_group_count,
    })
}

/// Parses one or more PEM-encoded X.509 certificates into a `rustls::RootCertStore`.
///
/// # Errors
///
/// Returns [`HubError::Tls`] if the PEM bundle is malformed, contains a rejected certificate,
/// or yields zero certificates.
pub(crate) fn parse_pem_root_store(pem: &str) -> Result<RootCertStore, HubError> {
    let mut root_store = RootCertStore::empty();
    let mut reader = Cursor::new(pem.as_bytes());
    let mut parsed_count = 0_usize;
    for cert_res in rustls_pki_types::pem::PemObject::pem_reader_iter(&mut reader) {
        let cert: CertificateDer<'static> =
            cert_res.map_err(|err| HubError::Tls(format!("invalid PEM CA certificate: {err}")))?;
        root_store
            .add(cert)
            .map_err(|err| HubError::Tls(format!("rejected CA certificate: {err}")))?;
        parsed_count += 1;
    }
    if parsed_count == 0 {
        return Err(HubError::Tls(
            "no certificates found in CA PEM bundle".to_owned(),
        ));
    }
    Ok(root_store)
}

/// Builds a strict pure-Rust `rustls::ClientConfig` that always verifies server certificates.
///
/// Never disables certificate verification: returns [`HubError::Tls`] if `ca_pem` is `None`.
///
/// # Errors
///
/// Returns [`HubError::Tls`] if `ca_pem` is `None`, contains no valid PEM certificates, or if
/// `rustls` rejects the client configuration.
pub(crate) fn build_strict_https_client_config(
    ca_pem: Option<&str>,
) -> Result<ClientConfig, HubError> {
    let pem = ca_pem.ok_or_else(|| {
        HubError::Tls(
            "strict HTTPS verification over rustls-pure requires a configured ca_pem trust anchor"
                .to_owned(),
        )
    })?;
    let root_store = parse_pem_root_store(pem)?;
    let provider = Arc::new(rustls_pure::provider());
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| HubError::Tls(format!("rustls protocol version error: {err}")))
        .map(|b| b.with_root_certificates(root_store).with_no_client_auth())
}

/// Builds a `tokio-postgres-rustls` connector backed exclusively by `rustls-pure`.
///
/// When `ca_pem` is provided, server certificates are verified against those trust anchors.
/// When `ca_pem` is `None`, opportunistic encrypted transport (`prefer`/`require` without
/// CA pinning) is negotiated using `rustls-pure` without requiring system OpenSSL stores.
///
/// # Errors
///
/// Returns [`HubError::Tls`] if `ca_pem` contains no valid PEM certificates or if `rustls`
/// rejects the client configuration.
pub(crate) fn build_pg_tls_connector(ca_pem: Option<&str>) -> Result<MakeRustlsConnect, HubError> {
    let client_config = if let Some(pem) = ca_pem {
        build_strict_https_client_config(Some(pem))?
    } else {
        let provider = Arc::new(rustls_pure::provider());
        ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|err| HubError::Tls(format!("rustls protocol version error: {err}")))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(RequireEncryptionVerifier {
                supported_schemes: provider
                    .signature_verification_algorithms
                    .supported_schemes(),
            }))
            .with_no_client_auth()
    };
    Ok(MakeRustlsConnect::new(client_config))
}

/// Verifier used for PostgreSQL `prefer`/`require` modes when no CA PEM is configured.
///
/// Mirrors libpq's `sslmode=require` semantics: enforces encrypted TLS transport via
/// `rustls-pure` without requiring a custom CA bundle. Operators wanting CA verification
/// supply `HubConfig::pg_ca_pem`.
#[derive(Debug)]
struct RequireEncryptionVerifier {
    supported_schemes: Vec<SignatureScheme>,
}

impl ServerCertVerifier for RequireEncryptionVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported_schemes.clone()
    }
}
