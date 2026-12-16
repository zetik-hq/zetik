//! Local `zetik-tui` console: dashboard, network, assist, update, and restore screens.
//!
//! The console is a plain state machine: [`Console::handle_key`] applies one key
//! press and [`Console::render`] draws into any ratatui backend, so the same code
//! drives the tty1 terminal and `TestBackend` integration tests. No key, menu
//! action, or error path starts a process or a shell. The edge Admin API key is
//! only read from [`EDGE_TOKEN_FILE`](crate::EDGE_TOKEN_FILE), never written or
//! displayed.

// Rust guideline compliant 2026-12-12

use std::fmt;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Wrap};
use serde_json::Value;
use zetik_crypto::{CompositeVerifyingKey, SecretString};
use zetik_edge::format_unix_ms_rfc3339;

use crate::assess::{EDGE_HEALTHZ_PATH, read_edge_token};
use crate::bundle::{OsArch, OsEdition};
use crate::dr::archive::{read_zdr_file, read_zdr_header};
use crate::dr::key::{DrRecoveryKey, read_recovery_key_file};
use crate::dr::restore::restore_zdr;
use crate::dr::snapshot::DrLayout;
use crate::edge::{EdgeClient, EdgeResponse};
use crate::error::OsError;
use crate::host::{ApplianceHost, RebootReason};
use crate::network::{
    AddressingMode, MAX_NETWORK_FIELD_BYTES, NetworkForm, apply_network_form, network_dropin_name,
};
use crate::paths::{confine_path, validate_file_name};
use crate::slot::SlotId;
use crate::status::SlotStatus;
use crate::update::OsUpdater;

/// Console I/O timeout for zetik-edge calls, long enough for an assist rendezvous.
pub const CONSOLE_EDGE_TIMEOUT: Duration = Duration::from_secs(15);

const LICENSE_PATH: &str = "/api/v1/license";
const POOLS_PATH: &str = "/api/v1/pools";
const ASSIST_START_PATH: &str = "/api/v1/assist/start";
const ASSIST_KILL_PATH: &str = "/api/v1/assist/kill";
const JSON: &str = "application/json";

/// Static settings the console needs besides the host.
#[derive(Debug, Clone)]
pub struct ConsoleConfig {
    /// Network interface the network screen manages, e.g. `eth0`.
    pub interface: String,
    /// Directory holding operator-supplied `.zos`, `.zdr`, and recovery key files.
    pub inbox: PathBuf,
    /// Cold trust root that must sign every `.zos` release.
    pub trust_root: CompositeVerifyingKey,
    /// Architecture of the running appliance.
    pub arch: OsArch,
    /// Appliance edition enforced when verifying `.zos` update bundles.
    pub edition: OsEdition,
    /// Directory a `.zdr` restore replaces; `None` means the host state root.
    pub restore_target: Option<PathBuf>,
}

/// Screen the console currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleScreen {
    /// Appliance health overview.
    Dashboard,
    /// Static/DHCP, DNS, and HTTP proxy settings.
    Network,
    /// zetik-assist session control and Kill Switch.
    Assist,
    /// Confirmed `.zos` update.
    Update,
    /// Confirmed `.zdr` restore.
    Restore,
}

impl ConsoleScreen {
    fn title(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::Network => "Network",
            Self::Assist => "Remote assistance",
            Self::Update => "Zetik OS update (.zos)",
            Self::Restore => "Disaster recovery restore (.zdr)",
        }
    }
}

/// Network screen fields, in focus order.
const NETWORK_FIELDS: usize = 5;

/// Assist levels the console can start; Level 2 needs a printer picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssistChoice {
    Level1,
    Level3,
}

impl AssistChoice {
    fn wire(self) -> &'static str {
        match self {
            Self::Level1 => "level1",
            Self::Level3 => "level3",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Level1 => "Level 1 (read-only diagnostics)",
            Self::Level3 => "Level 3 (tele-maintenance)",
        }
    }

    fn toggled(self) -> Self {
        match self {
            Self::Level1 => Self::Level3,
            Self::Level3 => Self::Level1,
        }
    }
}

/// A verified `.zos` release awaiting the operator's confirmation.
struct UpdatePreview {
    name: String,
    version: String,
    slot: SlotId,
}

/// A readable `.zdr` archive and its matching key awaiting confirmation.
struct RestorePreview {
    archive: PathBuf,
    key: DrRecoveryKey,
    created_at: String,
    source_version: String,
}

/// Keyboard-driven appliance console, rendered with any ratatui backend.
pub struct Console {
    host: Arc<dyn ApplianceHost>,
    client: EdgeClient,
    config: ConsoleConfig,
    screen: ConsoleScreen,
    dashboard: Vec<String>,
    form: NetworkForm,
    network_focus: usize,
    assist_level: AssistChoice,
    assist_session: Vec<String>,
    update_name: String,
    update_preview: Option<UpdatePreview>,
    restore_archive: String,
    restore_key: String,
    restore_focus: usize,
    restore_preview: Option<RestorePreview>,
    status: String,
}

impl fmt::Debug for Console {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Console")
            .field("screen", &self.screen)
            .field("interface", &self.config.interface)
            .finish_non_exhaustive()
    }
}

impl Console {
    /// Creates the console and loads the dashboard.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] when the configured interface name is invalid.
    pub fn new(host: Arc<dyn ApplianceHost>, config: ConsoleConfig) -> Result<Self, OsError> {
        network_dropin_name(&config.interface)?;
        let client = EdgeClient::new(host.edge_endpoint()).with_timeout(CONSOLE_EDGE_TIMEOUT);
        let mut console = Self {
            form: NetworkForm::dhcp(&config.interface),
            host,
            client,
            config,
            screen: ConsoleScreen::Dashboard,
            dashboard: Vec::new(),
            network_focus: 0,
            assist_level: AssistChoice::Level1,
            assist_session: Vec::new(),
            update_name: String::new(),
            update_preview: None,
            restore_archive: String::new(),
            restore_key: String::new(),
            restore_focus: 0,
            restore_preview: None,
            status: String::new(),
        };
        console.refresh();
        Ok(console)
    }

    /// Returns the screen currently shown.
    #[must_use]
    pub fn screen(&self) -> ConsoleScreen {
        self.screen
    }

    /// Reloads the dashboard data from the host and zetik-edge.
    pub fn refresh(&mut self) {
        let mut lines = vec![self.ip_line()];
        match self.client.get(EDGE_HEALTHZ_PATH, None) {
            Ok(response) if response.is_success() => {
                lines.push("zetik-edge: healthy".to_owned());
                let token = read_edge_token(self.host.as_ref()).map(SecretString::new);
                lines.push(self.fleet_line(token.as_ref()));
                lines.push(self.license_line(token.as_ref()));
            }
            Ok(response) => {
                lines.push(format!("zetik-edge: unhealthy (HTTP {})", response.status));
                lines.push("Printers: unknown".to_owned());
                lines.push("License: unknown".to_owned());
            }
            Err(err) => {
                lines.push(format!("zetik-edge: unreachable ({err})"));
                lines.push("Printers: unknown".to_owned());
                lines.push("License: unknown".to_owned());
            }
        }
        lines.push(String::new());
        lines.extend(self.slot_lines());
        self.dashboard = lines;
    }

    /// Applies one key press.
    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        match key.code {
            KeyCode::F(1) => self.show_dashboard(),
            KeyCode::F(2) => self.screen = ConsoleScreen::Network,
            KeyCode::F(3) => self.screen = ConsoleScreen::Assist,
            KeyCode::F(4) => self.screen = ConsoleScreen::Update,
            KeyCode::F(5) => self.screen = ConsoleScreen::Restore,
            KeyCode::F(12) => self.kill_assist(),
            KeyCode::Esc => self.escape(),
            _ => match self.screen {
                ConsoleScreen::Dashboard => {}
                ConsoleScreen::Network => self.network_key(key),
                ConsoleScreen::Assist => self.assist_key(key),
                ConsoleScreen::Update => self.update_key(key),
                ConsoleScreen::Restore => self.restore_key(key),
            },
        }
    }

    /// Draws the current screen into `frame`.
    pub fn render(&self, frame: &mut Frame<'_>) {
        let [menu, body, status] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(4),
        ])
        .areas(frame.area());
        frame.render_widget(
            Paragraph::new(
                "F1 Dashboard  F2 Network  F3 Assist  F4 Update  F5 Restore  F12 Kill Switch",
            ),
            menu,
        );
        let lines: Vec<Line<'_>> = self.body_lines().into_iter().map(Line::from).collect();
        frame.render_widget(
            Paragraph::new(lines)
                .block(Block::bordered().title(format!(" Zetik OS - {} ", self.screen.title())))
                .wrap(Wrap { trim: false }),
            body,
        );
        frame.render_widget(
            Paragraph::new(self.status.as_str())
                .block(Block::bordered().title(" Status "))
                .wrap(Wrap { trim: false }),
            status,
        );
    }

    fn show_dashboard(&mut self) {
        self.screen = ConsoleScreen::Dashboard;
        self.refresh();
    }

    fn escape(&mut self) {
        match self.screen {
            ConsoleScreen::Update if self.update_preview.is_some() => self.cancel_update(),
            ConsoleScreen::Restore if self.restore_preview.is_some() => self.cancel_restore(),
            _ => self.show_dashboard(),
        }
    }

    fn body_lines(&self) -> Vec<String> {
        match self.screen {
            ConsoleScreen::Dashboard => self.dashboard.clone(),
            ConsoleScreen::Network => self.network_lines(),
            ConsoleScreen::Assist => self.assist_lines(),
            ConsoleScreen::Update => self.update_lines(),
            ConsoleScreen::Restore => self.restore_lines(),
        }
    }

    // ---- dashboard -------------------------------------------------------

    fn ip_line(&self) -> String {
        let iface = &self.config.interface;
        let dropin = network_dropin_name(iface)
            .and_then(|name| self.host.read_network_dropin(&name))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let Some(text) = dropin else {
            return format!("IP address: not configured ({iface})");
        };
        if let Some(address) = text.lines().find_map(|line| line.strip_prefix("Address=")) {
            format!("IP address: {address} (static, {iface})")
        } else if text.lines().any(|line| line == "DHCP=yes") {
            format!("IP address: DHCP ({iface})")
        } else {
            format!("IP address: unknown ({iface})")
        }
    }

    fn fleet_line(&self, token: Result<&SecretString, &OsError>) -> String {
        let token = match token {
            Ok(token) => token,
            Err(err) => return format!("Printers: unknown (edge token unavailable: {err})"),
        };
        let response = match self.client.get(POOLS_PATH, Some(token.as_str())) {
            Ok(response) if response.is_success() => response,
            Ok(response) => return format!("Printers: unknown ({})", edge_failure(&response)),
            Err(err) => return format!("Printers: unknown ({err})"),
        };
        let Ok(Value::Array(pools)) = serde_json::from_slice::<Value>(&response.body) else {
            return "Printers: unknown (unreadable pool list)".to_owned();
        };
        let (mut online, mut degraded, mut offline) = (0_usize, 0_usize, 0_usize);
        for endpoint in pools
            .iter()
            .filter_map(|pool| pool.get("endpoints").and_then(Value::as_array))
            .flatten()
        {
            match endpoint.get("status").and_then(Value::as_str) {
                Some("ONLINE") => online += 1,
                Some("DEGRADED") => degraded += 1,
                _ => offline += 1,
            }
        }
        let plural = if pools.len() == 1 { "" } else { "s" };
        format!(
            "Printers: {online} online, {degraded} degraded, {offline} offline ({} pool{plural})",
            pools.len()
        )
    }

    fn license_line(&self, token: Result<&SecretString, &OsError>) -> String {
        let bearer = token.ok().map(SecretString::as_str);
        match self.client.get(LICENSE_PATH, bearer) {
            Ok(response) if response.is_success() => license_banner(&response.body),
            Ok(response) => format!("License: unknown ({})", edge_failure(&response)),
            Err(err) => format!("License: unknown ({err})"),
        }
    }

    fn slot_lines(&self) -> Vec<String> {
        let status = match SlotStatus::read(self.host.as_ref()) {
            Ok(status) => status,
            Err(err) => return vec![format!("A/B slots: unreadable ({err})")],
        };
        let mut lines = vec![format!("Active slot: {}", status.active)];
        lines.extend(
            status
                .render()
                .lines()
                .filter(|line| line.starts_with("slot "))
                .map(str::to_owned),
        );
        let assessment = match &status.pending {
            None => "no update pending".to_owned(),
            Some(pending) => match &pending.failure {
                Some(failure) => format!(
                    "update {} on slot {} failed: {failure}",
                    pending.version, pending.slot
                ),
                None => format!(
                    "update {} on slot {} awaiting assessment",
                    pending.version, pending.slot
                ),
            },
        };
        lines.push(format!("Boot assessment: {assessment}"));
        lines
    }

    // ---- network ---------------------------------------------------------

    fn network_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                self.network_focus = (self.network_focus + 1) % NETWORK_FIELDS;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.network_focus = (self.network_focus + NETWORK_FIELDS - 1) % NETWORK_FIELDS;
            }
            KeyCode::Enter => self.apply_network(),
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.network_focus == 0 => {
                self.form.mode = match self.form.mode {
                    AddressingMode::Dhcp => AddressingMode::Static,
                    AddressingMode::Static => AddressingMode::Dhcp,
                };
            }
            KeyCode::Backspace => {
                if let Some(field) = self.network_field_mut() {
                    field.pop();
                }
            }
            KeyCode::Char(ch) if is_typed(key.modifiers) => {
                if let Some(field) = self.network_field_mut() {
                    push_capped(field, ch);
                }
            }
            _ => {}
        }
    }

    fn network_field_mut(&mut self) -> Option<&mut String> {
        match self.network_focus {
            1 => Some(&mut self.form.address),
            2 => Some(&mut self.form.gateway),
            3 => Some(&mut self.form.dns),
            4 => Some(&mut self.form.proxy),
            _ => None,
        }
    }

    fn apply_network(&mut self) {
        self.status = match apply_network_form(self.host.as_ref(), &self.form) {
            Ok(settings) => format!(
                "Network settings saved for {}; systemd-networkd applies them on reload.",
                settings.interface()
            ),
            Err(err) => format!("Network settings not saved: {err}"),
        };
    }

    fn network_lines(&self) -> Vec<String> {
        let mode = match self.form.mode {
            AddressingMode::Dhcp => "[DHCP]  Static ",
            AddressingMode::Static => " DHCP  [Static]",
        };
        let fields = [
            ("Mode", mode.to_owned()),
            ("Address (CIDR)", self.form.address.clone()),
            ("Gateway", self.form.gateway.clone()),
            ("DNS servers", self.form.dns.clone()),
            ("HTTP proxy", mask_credentials(&self.form.proxy)),
        ];
        let mut lines = vec![
            format!("Interface: {}", self.config.interface),
            String::new(),
        ];
        for (index, (label, value)) in fields.iter().enumerate() {
            let marker = if index == self.network_focus {
                '>'
            } else {
                ' '
            };
            lines.push(format!("{marker} {label:<15} {value}"));
        }
        lines.push(String::new());
        lines.push(
            "Tab/Up/Down move  Space/Left/Right switch DHCP/Static  Enter save  Esc back"
                .to_owned(),
        );
        lines.push("Proxy format: http://host:port (credentials are not supported)".to_owned());
        lines
    }

    // ---- assist ----------------------------------------------------------

    fn assist_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Left | KeyCode::Right => self.assist_level = self.assist_level.toggled(),
            KeyCode::Enter => self.start_assist(),
            KeyCode::Char('k' | 'K') => self.kill_assist(),
            _ => {}
        }
    }

    fn start_assist(&mut self) {
        let token = match read_edge_token(self.host.as_ref()) {
            Ok(token) => SecretString::new(token),
            Err(err) => {
                self.status = format!("Assist start failed: edge token unavailable: {err}");
                return;
            }
        };
        let body = serde_json::json!({ "level": self.assist_level.wire(), "printer_id": null });
        let response = match self.client.post(
            ASSIST_START_PATH,
            JSON,
            body.to_string().as_bytes(),
            Some(token.as_str()),
        ) {
            Ok(response) => response,
            Err(err) => {
                self.status = format!("Assist start failed: {err}");
                return;
            }
        };
        if !response.is_success() {
            self.status = format!(
                "Assist start refused ({}): {}",
                response.status,
                edge_message(&response)
            );
            return;
        }
        let parsed: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        let field = |name: &str| {
            parsed
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_owned()
        };
        self.assist_session = vec![
            format!("Support code: {}", field("code")),
            format!("Session expires at: {}", field("expires_at")),
            "Read the code to Zetik support. Press k or F12 to end the session.".to_owned(),
        ];
        self.status = format!("Assist session started ({}).", self.assist_level.label());
    }

    fn kill_assist(&mut self) {
        let token = match read_edge_token(self.host.as_ref()) {
            Ok(token) => SecretString::new(token),
            Err(err) => {
                self.status = format!("Kill Switch failed: edge token unavailable: {err}");
                return;
            }
        };
        self.status = match self
            .client
            .post(ASSIST_KILL_PATH, JSON, b"{}", Some(token.as_str()))
        {
            Ok(response) if response.is_success() => {
                self.assist_session.clear();
                "Kill Switch: assist session terminated.".to_owned()
            }
            Ok(response) if response.status == 404 => {
                self.assist_session.clear();
                "Kill Switch: no active assist session.".to_owned()
            }
            Ok(response) => format!("Kill Switch failed: {}", edge_failure(&response)),
            Err(err) => format!("Kill Switch failed: {err}"),
        };
    }

    fn assist_lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Level: {}", self.assist_level.label()),
            "Left/Right change level  Enter start session  k or F12 Kill Switch".to_owned(),
            String::new(),
        ];
        if self.assist_session.is_empty() {
            lines.push("No assist session started from this console.".to_owned());
        } else {
            lines.extend(self.assist_session.iter().cloned());
        }
        lines
    }

    // ---- update ----------------------------------------------------------

    fn update_key(&mut self, key: KeyEvent) {
        if self.update_preview.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') => self.confirm_update(),
                KeyCode::Char('n' | 'N') => self.cancel_update(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Enter => self.preview_update(),
            KeyCode::Backspace => {
                self.update_name.pop();
            }
            KeyCode::Char(ch) if is_typed(key.modifiers) => push_capped(&mut self.update_name, ch),
            _ => {}
        }
    }

    fn updater(&self) -> OsUpdater<'_> {
        OsUpdater::new(
            self.host.as_ref(),
            self.config.trust_root.clone(),
            self.config.arch,
        )
        .with_edition(self.config.edition)
    }

    fn preview_update(&mut self) {
        let result = validate_file_name(&self.update_name, &[".zos"]).and_then(|()| {
            let verified = self
                .updater()
                .verify(&self.config.inbox, Path::new(&self.update_name))?;
            let slot = self.host.active_slot()?.other();
            Ok((verified.manifest().version.clone(), slot))
        });
        match result {
            Ok((version, slot)) => {
                self.update_preview = Some(UpdatePreview {
                    name: self.update_name.clone(),
                    version,
                    slot,
                });
                self.status = String::from("Signature verified. Confirm the update.");
            }
            Err(err) => self.status = format!("Update rejected: {err}"),
        }
    }

    fn confirm_update(&mut self) {
        let Some(preview) = self.update_preview.take() else {
            return;
        };
        self.status = match self
            .updater()
            .stage(&self.config.inbox, Path::new(&preview.name))
        {
            Ok(staged) => format!(
                "Staged {} into slot {}; rebooting into it.",
                staged.version, staged.slot
            ),
            Err(err) => format!("Update rejected: {err}"),
        };
    }

    fn cancel_update(&mut self) {
        self.update_preview = None;
        self.status = String::from("Update cancelled; nothing was changed.");
    }

    fn update_lines(&self) -> Vec<String> {
        match &self.update_preview {
            Some(preview) => vec![
                format!("Bundle: {}", preview.name),
                format!(
                    "Install Zetik OS {} into slot {}?",
                    preview.version, preview.slot
                ),
                "The appliance reboots into the new slot; a failed boot rolls back.".to_owned(),
                String::new(),
                "[y] confirm   [n] or Esc cancel".to_owned(),
            ],
            None => vec![
                format!("Inbox: {}", self.config.inbox.display()),
                format!("> Bundle file name: {}", self.update_name),
                String::new(),
                "Type the .zos file name, then Enter to verify it.".to_owned(),
            ],
        }
    }

    // ---- restore ---------------------------------------------------------

    fn restore_key(&mut self, key: KeyEvent) {
        if self.restore_preview.is_some() {
            match key.code {
                KeyCode::Char('y' | 'Y') => self.confirm_restore(),
                KeyCode::Char('n' | 'N') => self.cancel_restore(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                self.restore_focus = 1 - self.restore_focus;
            }
            KeyCode::Enter => self.preview_restore(),
            KeyCode::Backspace => {
                self.restore_field_mut().pop();
            }
            KeyCode::Char(ch) if is_typed(key.modifiers) => {
                push_capped(self.restore_field_mut(), ch);
            }
            _ => {}
        }
    }

    fn restore_field_mut(&mut self) -> &mut String {
        if self.restore_focus == 0 {
            &mut self.restore_archive
        } else {
            &mut self.restore_key
        }
    }

    fn preview_restore(&mut self) {
        match self.load_restore() {
            Ok(preview) => {
                self.restore_preview = Some(preview);
                self.status = String::from("Backup and recovery key match. Confirm the restore.");
            }
            Err(reason) => self.status = format!("Restore rejected: {reason}"),
        }
    }

    fn load_restore(&self) -> Result<RestorePreview, String> {
        validate_file_name(&self.restore_archive, &[".zdr"]).map_err(|err| err.to_string())?;
        validate_file_name(&self.restore_key, &[]).map_err(|err| err.to_string())?;
        let archive = confine_path(&self.config.inbox, Path::new(&self.restore_archive))
            .map_err(|err| err.to_string())?;
        let key_path = confine_path(&self.config.inbox, Path::new(&self.restore_key))
            .map_err(|err| err.to_string())?;
        let bytes = read_zdr_file(&archive).map_err(|err| err.to_string())?;
        let header = read_zdr_header(&bytes).map_err(|err| err.to_string())?;
        let key = read_recovery_key_file(&key_path).map_err(|err| err.to_string())?;
        if key.public_key().key_id() != header.recovery_key_id {
            return Err("the recovery key does not match this backup".to_owned());
        }
        Ok(RestorePreview {
            archive,
            key,
            created_at: header.created_at_utc,
            source_version: header.source_version,
        })
    }

    fn restore_target(&self) -> PathBuf {
        self.config
            .restore_target
            .clone()
            .unwrap_or_else(|| self.host.state_root().to_path_buf())
    }

    fn confirm_restore(&mut self) {
        let Some(preview) = self.restore_preview.take() else {
            return;
        };
        let target = self.restore_target();
        let restored = restore_zdr(
            &preview.archive,
            &preview.key,
            &target,
            &DrLayout::appliance_default(),
        );
        self.status = match restored {
            Ok(report) => match self.host.request_reboot(RebootReason::Operator) {
                Ok(()) => format!(
                    "Restored backup from {}; rebooting ({} ledger entries restored).",
                    report.header.created_at_utc, report.ledger_entries
                ),
                Err(err) => format!(
                    "Restored backup from {}, but the reboot request failed: {err}",
                    report.header.created_at_utc
                ),
            },
            Err(err) => format!("Restore rejected: {err}"),
        };
    }

    fn cancel_restore(&mut self) {
        self.restore_preview = None;
        self.status = String::from("Restore cancelled; nothing was changed.");
    }

    fn restore_lines(&self) -> Vec<String> {
        if let Some(preview) = &self.restore_preview {
            let mut aside = self.restore_target().into_os_string();
            aside.push(crate::dr::restore::PRE_RESTORE_SUFFIX);
            return vec![
                format!(
                    "Backup taken {} by Zetik {}",
                    preview.created_at, preview.source_version
                ),
                "Replace ALL appliance state with this backup?".to_owned(),
                format!(
                    "The current state is kept aside in {}; the appliance then reboots.",
                    Path::new(&aside).display()
                ),
                String::new(),
                "[y] confirm   [n] or Esc cancel".to_owned(),
            ];
        }
        let marker = |index: usize| {
            if index == self.restore_focus {
                '>'
            } else {
                ' '
            }
        };
        vec![
            format!("Inbox: {}", self.config.inbox.display()),
            format!(
                "{} Backup file (.zdr):  {}",
                marker(0),
                self.restore_archive
            ),
            format!("{} Recovery key file:   {}", marker(1), self.restore_key),
            String::new(),
            "Tab switch field  Enter check the backup  Esc back".to_owned(),
        ]
    }
}

/// Renders the Offline PQC License banner from a `GET /api/v1/license` body.
#[must_use]
pub fn license_banner(body: &[u8]) -> String {
    let Ok(view) = serde_json::from_slice::<Value>(body) else {
        return "License: unknown".to_owned();
    };
    let time = |name: &str| {
        view.get(name)
            .and_then(Value::as_i64)
            .map_or_else(|| "unknown".to_owned(), format_unix_ms_rfc3339)
    };
    match view.get("status").and_then(Value::as_str) {
        Some("community") => "License: Community edition".to_owned(),
        Some("valid") => format!("License: valid until {}", time("expires_at_unix_ms")),
        Some("grace") => {
            let mut banner = format!(
                "License: GRACE PERIOD until {}",
                time("grace_ends_at_unix_ms")
            );
            if let Some(reason) = view.get("grace_reason").and_then(Value::as_str) {
                let _ = write!(banner, " ({reason})");
            }
            banner
        }
        Some("expired") => format!(
            "License: EXPIRED since {}; enterprise features locked",
            time("expired_at_unix_ms")
        ),
        _ => "License: unknown".to_owned(),
    }
}

/// True for a key press that should insert its character.
fn is_typed(modifiers: KeyModifiers) -> bool {
    !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// Appends `ch` while the field stays within [`MAX_NETWORK_FIELD_BYTES`].
fn push_capped(field: &mut String, ch: char) {
    if !ch.is_control() && field.len() + ch.len_utf8() <= MAX_NETWORK_FIELD_BYTES {
        field.push(ch);
    }
}

/// Hides any `user:password@` part of a proxy URL being typed.
fn mask_credentials(proxy: &str) -> String {
    let Some(at) = proxy.rfind('@') else {
        return proxy.to_owned();
    };
    let start = proxy.find("://").map_or(0, |index| index + 3).min(at);
    format!("{}***{}", &proxy[..start], &proxy[at..])
}

/// Status and message of a failed edge response.
fn edge_failure(response: &EdgeResponse) -> String {
    format!("HTTP {}: {}", response.status, edge_message(response))
}

/// The `message` of an edge error body; the status pane clips long text.
fn edge_message(response: &EdgeResponse) -> String {
    let parsed: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    parsed
        .get("message")
        .or_else(|| parsed.get("error"))
        .and_then(Value::as_str)
        .unwrap_or("no details")
        .to_owned()
}
