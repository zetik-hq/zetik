//! Integration tests for persistent ERP node tunnels on `zetik-relay`.

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect and exercise multi-step end-to-end scenarios"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rcgen::{CertificateParams, SigningKey};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use zetik_crypto::Ed25519TlsKey;
use zetik_relay::{NODE_TUNNEL_TOKEN_HEADER, RelayConfig, RelayServer, RelayTlsConfig};

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Signer {
    fn generate() -> Self {
        let key = Ed25519TlsKey::generate().expect("ed25519 keygen");
        let pub_bytes = key.public_key_bytes();
        Self { key, pub_bytes }
    }
}

impl rcgen::PublicKeyData for TestEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for TestEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

fn make_localhost_tls() -> (RelayTlsConfig, Arc<ClientConfig>) {
    let signer = TestEd25519Signer::generate();
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(77_u64));
    let cert = params.self_signed(&signer).expect("self-signed cert");
    let cert_der = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();

    let server_tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_der), pkcs8.as_bytes())
        .expect("server TLS");

    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(cert_der))
        .expect("add root cert");
    let client_cfg = ClientConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();

    (server_tls, Arc::new(client_cfg))
}

async fn send_https_request(
    addr: SocketAddr,
    client_cfg: Arc<ClientConfig>,
    raw_request: &str,
) -> (u16, String, String) {
    let tcp = TcpStream::connect(addr).await.expect("tcp connect");
    let connector = TlsConnector::from(client_cfg);
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let mut tls = connector.connect(sni, tcp).await.expect("tls connect");

    tls.write_all(raw_request.as_bytes())
        .await
        .expect("write request");
    tls.flush().await.expect("flush request");

    let mut raw = Vec::new();
    let _ = tls.read_to_end(&mut raw).await;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (headers, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, headers.to_owned(), body.to_owned())
}

#[tokio::test]
async fn disconnected_and_unknown_nodes_return_502_and_assist_is_isolated() {
    let (server_tls, client_cfg) = make_localhost_tls();
    let server = RelayServer::new(RelayConfig::default(), server_tls);
    server
        .register_node_credential("warehouse-lyon-1", "ztk_tunnel_secret_alpha")
        .expect("register node credential");
    let handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");
    let addr = handle.local_addr();

    // 1. Unknown node_id returns clean 502 Bad Gateway.
    let (status, _, body) = send_https_request(
        addr,
        client_cfg.clone(),
        "GET /nodes/unknown-node/api/v1/pools HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(
        status, 502,
        "unknown node must return 502, got body: {body}"
    );
    assert!(body.contains("edge_node_disconnected"));

    // 2. Registered but disconnected node_id returns clean 502 Bad Gateway.
    let (status, _, body) = send_https_request(
        addr,
        client_cfg.clone(),
        "GET /nodes/warehouse-lyon-1/api/v1/pools HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(
        status, 502,
        "disconnected node must return 502, got body: {body}"
    );

    // 3. Assist API paths are blocked on the ERP proxy route with 403 Forbidden.
    let (status, _, body) = send_https_request(
        addr,
        client_cfg.clone(),
        "POST /nodes/warehouse-lyon-1/api/v1/assist/start HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
    )
    .await;
    assert_eq!(
        status, 403,
        "assist endpoints must be blocked on ERP proxy route, got body: {body}"
    );

    // 4. Node tunnel credential cannot open an assist rendezvous endpoint.
    let tcp = TcpStream::connect(addr).await.expect("tcp connect");
    let connector = TlsConnector::from(client_cfg.clone());
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let tls = connector.connect(sni, tcp).await.expect("tls connect");
    let mut req = format!(
        "wss://localhost:{}/v1/relay/host/warehouse-lyon-1",
        addr.port()
    )
    .into_client_request()
    .expect("ws req");
    req.headers_mut().insert(
        NODE_TUNNEL_TOKEN_HEADER,
        HeaderValue::from_static("ztk_tunnel_secret_alpha"),
    );
    assert!(
        tokio_tungstenite::client_async(req, tls).await.is_err(),
        "node tunnel credentials must never access /v1/relay/host/*"
    );

    // 5. Wrong node tunnel token is rejected on /v1/nodes/{node_id}/tunnel.
    let tcp = TcpStream::connect(addr).await.expect("tcp connect");
    let connector = TlsConnector::from(client_cfg.clone());
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let tls = connector.connect(sni, tcp).await.expect("tls connect");
    let mut req = format!(
        "wss://localhost:{}/v1/nodes/warehouse-lyon-1/tunnel",
        addr.port()
    )
    .into_client_request()
    .expect("ws req");
    req.headers_mut().insert(
        NODE_TUNNEL_TOKEN_HEADER,
        HeaderValue::from_static("wrong_secret"),
    );
    assert!(
        tokio_tungstenite::client_async(req, tls).await.is_err(),
        "wrong node tunnel token must be rejected"
    );

    // 6. Valid node tunnel token connects and marks node as connected.
    let tcp = TcpStream::connect(addr).await.expect("tcp connect");
    let connector = TlsConnector::from(client_cfg.clone());
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let tls = connector.connect(sni, tcp).await.expect("tls connect");
    let mut req = format!(
        "wss://localhost:{}/v1/nodes/warehouse-lyon-1/tunnel",
        addr.port()
    )
    .into_client_request()
    .expect("ws req");
    req.headers_mut().insert(
        NODE_TUNNEL_TOKEN_HEADER,
        HeaderValue::from_static("ztk_tunnel_secret_alpha"),
    );
    let (_ws, _resp) = tokio_tungstenite::client_async(req, tls)
        .await
        .expect("valid node tunnel upgrade must succeed");

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        server.is_node_connected("warehouse-lyon-1"),
        "node must report connected after valid WSS tunnel upgrade"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn stalled_node_tunnel_returns_504_gateway_timeout() {
    use std::future::poll_fn;
    use std::io;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use futures_util::io::{AsyncRead, AsyncWrite};
    use futures_util::{Sink as _, Stream as _};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use yamux::{Config as YamuxConfig, Connection as YamuxConnection, Mode as YamuxMode};

    struct TestWsBytes<S>(WebSocketStream<S>);
    impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> AsyncRead for TestWsBytes<S> {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            loop {
                match Pin::new(&mut self.0).poll_next(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(None | Some(Ok(Message::Close(_)))) => return Poll::Ready(Ok(0)),
                    Poll::Ready(Some(Err(e))) => {
                        return Poll::Ready(Err(io::Error::other(e.to_string())));
                    }
                    Poll::Ready(Some(Ok(Message::Binary(b)))) => {
                        let n = b.len().min(buf.len());
                        buf[..n].copy_from_slice(&b[..n]);
                        return Poll::Ready(Ok(n));
                    }
                    Poll::Ready(Some(Ok(_))) => {}
                }
            }
        }
    }
    impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> AsyncWrite for TestWsBytes<S> {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            match Pin::new(&mut self.0).poll_ready(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(io::Error::other(e.to_string()))),
                Poll::Ready(Ok(())) => {}
            }
            Pin::new(&mut self.0)
                .start_send(Message::Binary(buf.to_vec().into()))
                .map_err(|e| io::Error::other(e.to_string()))?;
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.0)
                .poll_flush(cx)
                .map_err(|e| io::Error::other(e.to_string()))
        }
        fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.0)
                .poll_close(cx)
                .map_err(|e| io::Error::other(e.to_string()))
        }
    }

    let (server_tls, client_cfg) = make_localhost_tls();
    let cfg = RelayConfig {
        node_proxy_timeout_ms: 200,
        ..RelayConfig::default()
    };
    let server = RelayServer::new(cfg, server_tls);
    server
        .register_node_credential("stalled-node", "ztk_stalled_secret")
        .expect("register node");
    let handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");
    let addr = handle.local_addr();

    let tcp = TcpStream::connect(addr).await.expect("tcp connect");
    let connector = TlsConnector::from(client_cfg.clone());
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let tls = connector.connect(sni, tcp).await.expect("tls connect");
    let mut req = format!(
        "wss://localhost:{}/v1/nodes/stalled-node/tunnel",
        addr.port()
    )
    .into_client_request()
    .expect("ws req");
    req.headers_mut().insert(
        NODE_TUNNEL_TOKEN_HEADER,
        HeaderValue::from_static("ztk_stalled_secret"),
    );
    let (ws, _) = tokio_tungstenite::client_async(req, tls)
        .await
        .expect("upgrade");

    // Accept the Yamux stream on the node side but never write any HTTP response bytes.
    let node_task = tokio::spawn(async move {
        let mut conn =
            YamuxConnection::new(TestWsBytes(ws), YamuxConfig::default(), YamuxMode::Server);
        let _stream = poll_fn(|cx| conn.poll_next_inbound(cx)).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    });

    tokio::time::sleep(Duration::from_millis(40)).await;
    let (status, _, body) = send_https_request(
        addr,
        client_cfg,
        "GET /nodes/stalled-node/api/v1/pools HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(status, 504, "stalled upstream must return 504, got: {body}");
    assert!(body.contains("edge_node_timeout"));

    node_task.abort();
    handle.shutdown().await;
}
