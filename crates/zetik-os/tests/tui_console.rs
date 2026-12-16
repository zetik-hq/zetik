//! `zetik-tui` console driven by keystrokes against a loopback edge and a simulated host.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

// Rust guideline compliant 2026-12-12

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use rcgen::{CertificateParams, SigningKey};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use zetik_assist::{AssistTlsConfig, RelayEndpoint};
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    DEFAULT_ASSIST_SESSION_DURATION_MS, EdgeAssistRuntimeConfig, EdgeServer, EdgeServerConfig,
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, SystemClock,
};
use zetik_os::{
    ApplianceHost, BootEntry, Console, ConsoleConfig, ConsoleScreen, DrLayout, EDGE_DATABASE_FILE,
    EDGE_TOKEN_FILE, EdgeClient, EdgeEndpoint, FileApplianceHost, FileHostConfig, NetworkForm,
    OsArch, OsEdition, OsUpdateManifest, PendingUpdate, RebootReason, SlotId, ZosPayloads,
    apply_network_form, collect_dr_bundle, dr_keygen, license_banner, load_dr_public_key,
    network_dropin_name, seal_zdr, seal_zos,
};
use zetik_relay::{RelayConfig, RelayServer, RelayServerHandle, RelayTlsConfig};

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const RUNNING: &str = "2026.12.0";
const RELEASE: &str = "2027.1.0";
/// 2026-12-12T10:00:00.000Z
const NOW_MS: i64 = 1_797_069_600_000;

const ROOTFS: &[u8] = &[0x11; 9_000];
const VERITY: &[u8] = &[0x22; 1_500];
const UKI: &[u8] = &[0x33; 3_000];

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root key")
    })
}

/// Sealed once: SLH-DSA signing takes seconds.
fn zos_bundle() -> Vec<u8> {
    static CELL: OnceLock<Vec<u8>> = OnceLock::new();
    CELL.get_or_init(|| {
        let payloads = ZosPayloads {
            rootfs: ROOTFS,
            verity: VERITY,
            uki: UKI,
        };
        let manifest =
            OsUpdateManifest::for_payloads(RELEASE, OsArch::X86_64, vec![0xAB; 32], 3, &payloads)
                .expect("manifest");
        seal_zos(&manifest, &payloads, cold_root()).expect("seal")
    })
    .clone()
}

/// Sealed once for Enterprise edition tests.
fn enterprise_zos_bundle() -> Vec<u8> {
    static CELL: OnceLock<Vec<u8>> = OnceLock::new();
    CELL.get_or_init(|| {
        let payloads = ZosPayloads {
            rootfs: ROOTFS,
            verity: VERITY,
            uki: UKI,
        };
        let manifest =
            OsUpdateManifest::for_payloads(RELEASE, OsArch::X86_64, vec![0xAB; 32], 3, &payloads)
                .expect("manifest")
                .with_edition(OsEdition::Enterprise);
        seal_zos(&manifest, &payloads, cold_root()).expect("seal")
    })
    .clone()
}

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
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

/// Spawns a TLS relay on loopback and returns its handle and client endpoint.
async fn spawn_relay() -> (RelayServerHandle, RelayEndpoint) {
    let key = Ed25519TlsKey::generate().expect("ed25519 keygen");
    let signer = TestEd25519Signer {
        pub_bytes: key.public_key_bytes(),
        key,
    };
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(161_u64));
    let cert = params.self_signed(&signer).expect("self-signed");
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();
    let tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes())
        .expect("relay tls");
    let handle = RelayServer::new(RelayConfig::default(), tls)
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn relay");
    let endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: handle.local_addr().port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()])
            .expect("client tls"),
        proxy: None,
    };
    (handle, endpoint)
}

/// A simulated appliance running a real loopback zetik-edge.
struct Appliance {
    _relay: Option<RelayServerHandle>,
    _edge: EdgeServerHandle,
    _runtime: Runtime,
    host: Arc<FileApplianceHost>,
    admin_key: String,
    dir: TempDir,
}

impl Appliance {
    fn start() -> Self {
        Self::start_with(false)
    }

    fn start_with_assist() -> Self {
        Self::start_with(true)
    }

    fn start_with(assist: bool) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("inbox")).expect("inbox");
        let host = open_host(dir.path(), EdgeEndpoint::default());
        host.write_boot_entry(&BootEntry::new(SlotId::A, RUNNING).expect("entry"))
            .expect("entry a");
        host.write_boot_entry(&BootEntry::new(SlotId::B, "2026.11.0").expect("entry"))
            .expect("entry b");
        let store = open_store(&host);
        let pool = store
            .create_printer_pool(CreatePrinterPoolInput {
                id: None,
                site_id: "site-1".to_owned(),
                name: "Line A".to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 4,
            })
            .expect("pool");
        store
            .create_printer_endpoint(CreatePrinterEndpointInput {
                id: None,
                pool_id: pool.id,
                name: "Zebra-01".to_owned(),
                host: "127.0.0.1".to_owned(),
                port: 9100,
                protocol: "ZPL".to_owned(),
                role: zetik_spool::PoolRole::Primary,
                dpi: 203,
                head_max_um: 50_000_000_000,
            })
            .expect("printer");
        let admin_key = store
            .create_api_key("zetik-tui", ApiKeyScope::Admin, None, "test-bootstrap")
            .expect("admin key")
            .api_key;
        let token = host
            .state_path(Path::new(EDGE_TOKEN_FILE))
            .expect("token path");
        fs::write(token, format!("{admin_key}\n")).expect("token file");

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        let (edge, relay) = runtime.block_on(async {
            let mut config = EdgeServerConfig::default();
            let mut relay = None;
            if assist {
                let (handle, endpoint) = spawn_relay().await;
                let support =
                    CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support key");
                config.assist = Some(EdgeAssistRuntimeConfig {
                    relay: endpoint,
                    edge_signing_key: Arc::new(
                        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key"),
                    ),
                    authorized_support_keys: vec![support.verifying_key()],
                    max_session_duration_ms: DEFAULT_ASSIST_SESSION_DURATION_MS,
                    appliance: None,
                });
                relay = Some(handle);
            }
            let edge = EdgeServer::new(store, Arc::new(SystemClock), config)
                .expect("server")
                .spawn(SocketAddr::new(LOOPBACK, 0))
                .await
                .expect("spawn edge");
            (edge, relay)
        });
        let endpoint = EdgeEndpoint::new(edge.local_addr()).expect("endpoint");
        let host = Arc::new(open_host(dir.path(), endpoint));
        Self {
            _relay: relay,
            _edge: edge,
            _runtime: runtime,
            host,
            admin_key,
            dir,
        }
    }

    fn inbox(&self) -> PathBuf {
        self.dir.path().join("inbox")
    }

    fn config(&self) -> ConsoleConfig {
        ConsoleConfig {
            interface: "eth0".to_owned(),
            inbox: self.inbox(),
            trust_root: cold_root().verifying_key(),
            arch: OsArch::X86_64,
            edition: OsEdition::Community,
            restore_target: None,
        }
    }

    fn console(&self) -> Console {
        let host: Arc<dyn ApplianceHost> = self.host.clone();
        Console::new(host, self.config()).expect("console")
    }

    fn network_dropin(&self) -> Option<String> {
        self.host
            .read_network_dropin(&network_dropin_name("eth0").expect("name"))
            .ok()
            .map(|bytes| String::from_utf8(bytes).expect("utf-8"))
    }

    fn assist_status(&self) -> serde_json::Value {
        let client = EdgeClient::new(self.host.edge_endpoint());
        let response = client
            .get("/api/v1/assist/status", Some(&self.admin_key))
            .expect("status");
        assert!(response.is_success(), "assist status: {}", response.status);
        serde_json::from_slice(&response.body).expect("json")
    }
}

fn open_host(dir: &Path, edge_endpoint: EdgeEndpoint) -> FileApplianceHost {
    FileApplianceHost::create(
        dir.join("machine"),
        FileHostConfig {
            slot_capacity_bytes: 64 * 1024,
            edge_endpoint,
        },
    )
    .expect("host")
}

fn open_store(host: &FileApplianceHost) -> EdgeStore {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[161_u8; 64]).expect("key");
    EdgeStore::open(
        &EdgeStoreConfig::new(host.state_root().join(EDGE_DATABASE_FILE)),
        key,
        Arc::new(SystemClock),
    )
    .expect("edge store")
}

fn press(console: &mut Console, code: KeyCode) {
    console.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(console: &mut Console, text: &str) {
    for ch in text.chars() {
        press(console, KeyCode::Char(ch));
    }
}

/// Renders the console into a test terminal and returns its text, one line per row.
fn screen(console: &Console) -> String {
    let mut terminal = Terminal::new(TestBackend::new(110, 32)).expect("terminal");
    terminal.draw(|frame| console.render(frame)).expect("draw");
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_shows(text: &str, needle: &str) {
    assert!(text.contains(needle), "screen lacks `{needle}`:\n{text}");
}

fn assert_hides(text: &str, needle: &str) {
    assert!(!text.contains(needle), "screen leaks `{needle}`:\n{text}");
}

#[test]
fn dashboard_shows_ip_edge_fleet_license_slot_and_assessment() {
    let appliance = Appliance::start();
    let mut form = NetworkForm::dhcp("eth0");
    form.mode = zetik_os::AddressingMode::Static;
    form.address = "192.168.10.5/24".to_owned();
    form.gateway = "192.168.10.1".to_owned();
    apply_network_form(appliance.host.as_ref(), &form).expect("apply");

    let console = appliance.console();
    assert_eq!(console.screen(), ConsoleScreen::Dashboard);
    let text = screen(&console);

    assert_shows(&text, "IP address: 192.168.10.5/24 (static, eth0)");
    assert_shows(&text, "zetik-edge: healthy");
    assert_shows(&text, "Printers: 1 online, 0 degraded, 0 offline (1 pool)");
    assert_shows(&text, "License: Community edition");
    assert_shows(&text, "Active slot: A");
    assert_shows(&text, "slot A: 2026.12.0 (blessed) [running]");
    assert_shows(&text, "Boot assessment: no update pending");
    assert_hides(&text, &appliance.admin_key);
    assert!(!format!("{console:?}").contains(&appliance.admin_key));
}

#[test]
fn dashboard_reports_dhcp_and_an_unreachable_edge() {
    let appliance = Appliance::start();
    let closed = TcpListener::bind(SocketAddr::new(LOOPBACK, 0))
        .expect("bind")
        .local_addr()
        .expect("addr");
    let host: Arc<dyn ApplianceHost> = Arc::new(open_host(
        appliance.dir.path(),
        EdgeEndpoint::new(closed).expect("endpoint"),
    ));
    let console = Console::new(host, appliance.config()).expect("console");
    let text = screen(&console);

    assert_shows(&text, "IP address: not configured (eth0)");
    assert_shows(&text, "zetik-edge: unreachable");
    assert_shows(&text, "Printers: unknown");
}

#[test]
fn license_banner_shows_valid_grace_and_expired_states() {
    let grace = format!(
        r#"{{"status":"grace","grace_ends_at_unix_ms":{NOW_MS},"grace_reason":"heartbeat_overdue"}}"#
    );
    assert_eq!(
        license_banner(grace.as_bytes()),
        "License: GRACE PERIOD until 2026-12-12T10:00:00.000Z (heartbeat_overdue)"
    );
    let valid = format!(r#"{{"status":"valid","expires_at_unix_ms":{NOW_MS}}}"#);
    assert_eq!(
        license_banner(valid.as_bytes()),
        "License: valid until 2026-12-12T10:00:00.000Z"
    );
    let expired = format!(r#"{{"status":"expired","expired_at_unix_ms":{NOW_MS}}}"#);
    assert_eq!(
        license_banner(expired.as_bytes()),
        "License: EXPIRED since 2026-12-12T10:00:00.000Z; enterprise features locked"
    );
    assert_eq!(
        license_banner(br#"{"status":"community"}"#),
        "License: Community edition"
    );
    assert_eq!(license_banner(b"not json"), "License: unknown");
}

#[test]
fn function_keys_switch_screens_and_escape_returns_to_the_dashboard() {
    let appliance = Appliance::start();
    let mut console = appliance.console();
    for (key, expected) in [
        (KeyCode::F(2), ConsoleScreen::Network),
        (KeyCode::F(3), ConsoleScreen::Assist),
        (KeyCode::F(4), ConsoleScreen::Update),
        (KeyCode::F(5), ConsoleScreen::Restore),
        (KeyCode::F(1), ConsoleScreen::Dashboard),
    ] {
        press(&mut console, key);
        assert_eq!(console.screen(), expected);
    }
    press(&mut console, KeyCode::F(2));
    press(&mut console, KeyCode::Esc);
    assert_eq!(console.screen(), ConsoleScreen::Dashboard);
}

#[test]
fn network_screen_writes_static_dns_and_proxy_dropins_from_keystrokes() {
    let appliance = Appliance::start();
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(2));
    press(&mut console, KeyCode::Char(' '));
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "192.168.10.5/24");
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "192.168.10.1");
    press(&mut console, KeyCode::Down);
    type_text(&mut console, "1.1.1.1, 9.9.9.9");
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "http://proxy.lan:3128");
    press(&mut console, KeyCode::Enter);

    let text = screen(&console);
    assert_shows(&text, "Network settings saved for eth0");
    let network = appliance.network_dropin().expect("network drop-in");
    assert!(network.contains("Address=192.168.10.5/24\n"), "{network}");
    assert!(network.contains("Gateway=192.168.10.1\n"), "{network}");
    assert!(network.contains("DNS=1.1.1.1\nDNS=9.9.9.9\n"), "{network}");
    let proxy = String::from_utf8(
        appliance
            .host
            .read_unit_dropin(zetik_os::PROXY_UNIT, zetik_os::PROXY_DROPIN_NAME)
            .expect("proxy drop-in"),
    )
    .expect("utf-8");
    assert!(
        proxy.contains("HTTPS_PROXY=http://proxy.lan:3128"),
        "{proxy}"
    );

    press(&mut console, KeyCode::F(1));
    assert_shows(
        &screen(&console),
        "IP address: 192.168.10.5/24 (static, eth0)",
    );
}

#[test]
fn network_screen_rejects_invalid_input_and_keeps_the_existing_dropin() {
    let appliance = Appliance::start();
    apply_network_form(appliance.host.as_ref(), &NetworkForm::dhcp("eth0")).expect("dhcp");
    let before = appliance.network_dropin().expect("drop-in");

    let mut console = appliance.console();
    press(&mut console, KeyCode::F(2));
    press(&mut console, KeyCode::Right);
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "300.1.1.1/24");
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "192.168.10.1");
    press(&mut console, KeyCode::Enter);

    let text = screen(&console);
    assert_shows(&text, "invalid address");
    assert_eq!(appliance.network_dropin().expect("drop-in"), before);

    press(&mut console, KeyCode::Up);
    for _ in 0.."300.1.1.1/24".len() {
        press(&mut console, KeyCode::Backspace);
    }
    type_text(&mut console, "192.168.10.5/24");
    press(&mut console, KeyCode::Down);
    for _ in 0.."192.168.10.1".len() {
        press(&mut console, KeyCode::Backspace);
    }
    type_text(&mut console, "10.0.0.1");
    press(&mut console, KeyCode::Enter);
    assert_shows(&screen(&console), "invalid gateway");
    assert_eq!(appliance.network_dropin().expect("drop-in"), before);
}

#[test]
fn proxy_credentials_are_masked_on_screen_and_refused() {
    let appliance = Appliance::start();
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(2));
    for _ in 0..4 {
        press(&mut console, KeyCode::Tab);
    }
    type_text(&mut console, "http://alice:s3cr3t-pw@proxy.lan:3128");
    let typing = screen(&console);
    assert_hides(&typing, "s3cr3t-pw");
    assert_hides(&typing, "alice");
    assert_shows(&typing, "http://***@proxy.lan:3128");

    press(&mut console, KeyCode::Enter);
    let text = screen(&console);
    assert_shows(&text, "proxy credentials are not supported");
    assert_hides(&text, "s3cr3t-pw");
    assert!(appliance.network_dropin().is_none());
    assert!(!format!("{console:?}").contains("s3cr3t-pw"));
}

#[test]
fn assist_start_shows_the_support_code_and_the_kill_switch_ends_the_session() {
    let appliance = Appliance::start_with_assist();
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(3));
    assert_shows(&screen(&console), "Level 1");
    press(&mut console, KeyCode::Enter);

    let status = appliance.assist_status();
    assert_eq!(status["active"], true);
    let code = status["code"].as_str().expect("code").to_owned();
    assert!(code.starts_with("ZTK-"), "{code}");
    let text = screen(&console);
    assert_shows(&text, &format!("Support code: {code}"));
    assert_hides(&text, &appliance.admin_key);

    press(&mut console, KeyCode::F(1));
    press(&mut console, KeyCode::F(12));
    assert_eq!(appliance.assist_status()["active"], false);
    assert_shows(&screen(&console), "Kill Switch: assist session terminated");

    press(&mut console, KeyCode::F(3));
    press(&mut console, KeyCode::Char('k'));
    assert_shows(&screen(&console), "Kill Switch: no active assist session");
}

#[test]
fn assist_start_reports_an_edge_without_assist_runtime() {
    let appliance = Appliance::start();
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(3));
    press(&mut console, KeyCode::Enter);
    let text = screen(&console);
    assert_shows(&text, "Assist start refused (400)");
    assert_shows(&text, "not configured");
}

#[test]
fn update_requires_confirmation_and_escape_changes_nothing() {
    let appliance = Appliance::start();
    fs::write(appliance.inbox().join("update.zos"), zos_bundle()).expect("bundle");
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(4));
    type_text(&mut console, "update.zos");
    press(&mut console, KeyCode::Enter);

    let preview = screen(&console);
    assert_shows(&preview, "Install Zetik OS 2027.1.0 into slot B?");
    assert_shows(&preview, "[y] confirm");
    press(&mut console, KeyCode::Esc);
    assert_shows(&screen(&console), "Update cancelled; nothing was changed");
    assert_eq!(console.screen(), ConsoleScreen::Update);
    assert!(
        PendingUpdate::load(appliance.host.as_ref())
            .expect("journal")
            .is_none()
    );
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );

    press(&mut console, KeyCode::Enter);
    press(&mut console, KeyCode::Char('n'));
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );

    press(&mut console, KeyCode::Enter);
    press(&mut console, KeyCode::Char('y'));
    assert_shows(
        &screen(&console),
        "Staged 2027.1.0 into slot B; rebooting into it",
    );
    let pending = PendingUpdate::load(appliance.host.as_ref())
        .expect("journal")
        .expect("pending update");
    assert_eq!(pending.version, RELEASE);
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        vec![RebootReason::UpdateStaged]
    );
}

#[test]
fn update_reports_a_missing_or_forged_bundle_without_staging() {
    let appliance = Appliance::start();
    let mut forged = zos_bundle();
    // Header: 9-byte magic, u32 manifest length, manifest, u32 signature length, signature.
    let manifest_len = u32::from_be_bytes(forged[9..13].try_into().expect("manifest length"));
    let ed25519_byte = 13 + usize::try_from(manifest_len).expect("usize") + 4 + 1 + 10;
    forged[ed25519_byte] ^= 0x01;
    fs::write(appliance.inbox().join("forged.zos"), forged).expect("bundle");
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(4));
    type_text(&mut console, "missing.zos");
    press(&mut console, KeyCode::Enter);
    assert_shows(&screen(&console), "Update rejected:");

    for _ in 0.."missing.zos".len() {
        press(&mut console, KeyCode::Backspace);
    }
    type_text(&mut console, "../forged.zos");
    press(&mut console, KeyCode::Enter);
    assert_shows(&screen(&console), "Update rejected:");

    for _ in 0.."../forged.zos".len() {
        press(&mut console, KeyCode::Backspace);
    }
    type_text(&mut console, "forged.zos");
    press(&mut console, KeyCode::Enter);
    press(&mut console, KeyCode::Char('y'));
    assert_shows(&screen(&console), "Update rejected:");
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );
}

#[test]
fn enterprise_console_accepts_enterprise_bundle_and_rejects_community_bundle() {
    let appliance = Appliance::start();
    fs::write(appliance.inbox().join("community.zos"), zos_bundle()).expect("community bundle");
    fs::write(
        appliance.inbox().join("enterprise.zos"),
        enterprise_zos_bundle(),
    )
    .expect("enterprise bundle");

    let mut config = appliance.config();
    config.edition = OsEdition::Enterprise;
    let host: Arc<dyn ApplianceHost> = appliance.host.clone();
    let mut console = Console::new(host, config).expect("enterprise console");

    press(&mut console, KeyCode::F(4));
    type_text(&mut console, "community.zos");
    press(&mut console, KeyCode::Enter);
    let rejected = screen(&console);
    assert_shows(&rejected, "Update rejected:");
    assert_shows(&rejected, "image targets community edition");
    assert_shows(&rejected, "appliance is enterprise");
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );

    for _ in 0.."community.zos".len() {
        press(&mut console, KeyCode::Backspace);
    }
    type_text(&mut console, "enterprise.zos");
    press(&mut console, KeyCode::Enter);
    let preview = screen(&console);
    assert_shows(&preview, "Install Zetik OS 2027.1.0 into slot B?");
    press(&mut console, KeyCode::Char('y'));
    assert_shows(
        &screen(&console),
        "Staged 2027.1.0 into slot B; rebooting into it",
    );
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        vec![RebootReason::UpdateStaged]
    );
}

/// Seals a `.zdr` of a populated source appliance into the inbox, with its recovery key.
fn seal_backup(appliance: &Appliance) -> String {
    let source = appliance.dir.path().join("source-state");
    fs::create_dir(&source).expect("source");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(source.join(EDGE_DATABASE_FILE)),
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key"),
        Arc::new(SystemClock),
    )
    .expect("source store");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("restored-pool".to_owned()),
            site_id: "site-dr".to_owned(),
            name: "Restored line".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 2,
        })
        .expect("pool");
    drop(store);
    let key_file = appliance.inbox().join("recovery-key.txt");
    dr_keygen(&source, &key_file).expect("keygen");
    let bundle = collect_dr_bundle(&source, &DrLayout::appliance_default()).expect("bundle");
    let archive = seal_zdr(
        &bundle,
        &load_dr_public_key(&source).expect("public key"),
        NOW_MS,
        "1.4.0",
    )
    .expect("seal");
    fs::write(appliance.inbox().join("backup.zdr"), archive).expect("archive");
    fs::read_to_string(key_file).expect("key text")
}

#[test]
fn restore_requires_confirmation_then_replaces_state_and_reboots() {
    let appliance = Appliance::start();
    let key_text = seal_backup(&appliance);
    let mut console = appliance.console();
    press(&mut console, KeyCode::F(5));
    type_text(&mut console, "backup.zdr");
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "recovery-key.txt");
    press(&mut console, KeyCode::Enter);

    let preview = screen(&console);
    assert_shows(
        &preview,
        "Backup taken 2026-12-12T10:00:00.000Z by Zetik 1.4.0",
    );
    assert_shows(&preview, "Replace ALL appliance state with this backup?");
    for line in key_text.lines().filter(|line| line.len() > 16) {
        assert_hides(&preview, line);
    }
    press(&mut console, KeyCode::Esc);
    assert_shows(&screen(&console), "Restore cancelled; nothing was changed");
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );
    assert!(appliance.host.state_root().join(EDGE_TOKEN_FILE).exists());

    press(&mut console, KeyCode::Enter);
    press(&mut console, KeyCode::Char('y'));
    let done = screen(&console);
    assert_shows(
        &done,
        "Restored backup from 2026-12-12T10:00:00.000Z; rebooting",
    );
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        vec![RebootReason::Operator]
    );
    let restored = EdgeStore::open(
        &EdgeStoreConfig::new(appliance.host.state_root().join(EDGE_DATABASE_FILE)),
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key"),
        Arc::new(SystemClock),
    )
    .expect("restored store");
    assert!(
        restored
            .list_printer_pools()
            .expect("pools")
            .iter()
            .any(|pool| pool.id == "restored-pool")
    );
}

#[test]
fn restore_refuses_a_recovery_key_that_does_not_match_the_backup() {
    let appliance = Appliance::start();
    let _ = seal_backup(&appliance);
    let other = appliance.dir.path().join("other-state");
    fs::create_dir(&other).expect("other");
    dr_keygen(&other, &appliance.inbox().join("other-key.txt")).expect("keygen");

    let mut console = appliance.console();
    press(&mut console, KeyCode::F(5));
    type_text(&mut console, "backup.zdr");
    press(&mut console, KeyCode::Tab);
    type_text(&mut console, "other-key.txt");
    press(&mut console, KeyCode::Enter);
    assert_shows(
        &screen(&console),
        "Restore rejected: the recovery key does not match this backup",
    );
    press(&mut console, KeyCode::Char('y'));
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots"),
        Vec::<RebootReason>::new()
    );
}

#[test]
fn console_sources_never_spawn_processes_or_shells() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in ["src/console.rs", "src/bin/zetik-tui.rs"] {
        let source = fs::read_to_string(root.join(file)).expect("source");
        for forbidden in [
            "std::process",
            "Command::new",
            "/bin/sh",
            "/bin/bash",
            "exec(",
        ] {
            assert!(
                !source.contains(forbidden),
                "{file} must not contain `{forbidden}`"
            );
        }
    }
}
