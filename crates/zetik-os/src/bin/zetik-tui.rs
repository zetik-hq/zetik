//! `zetik-tui`: local appliance console on tty1.
//!
//! ```text
//! zetik-tui --machine <dir> --trust-root <key-file> --inbox <dir>
//!           [--edge <addr:port>] [--interface <name>] [--edition <community|enterprise>]
//! ```
//!
//! The console runs until the machine powers off: there is no quit key and no
//! shell escape. systemd restarts it on tty1 if it ever exits.

// Rust guideline compliant 2026-12-12

use std::fmt;
use std::io::{self, Stdout};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use zetik_crypto::CompositeVerifyingKey;
use zetik_os::{
    Console, ConsoleConfig, ConsoleScreen, EdgeEndpoint, FileApplianceHost, FileHostConfig, OsArch,
    OsEdition, OsError, read_bounded,
};

const USAGE: &str = "usage: zetik-tui --machine <dir> --trust-root <key-file> --inbox <dir> \
[--edge <addr:port>] [--interface <name>] [--edition <community|enterprise>]";

/// Largest accepted trust root key file.
const MAX_TRUST_ROOT_BYTES: u64 = 64 * 1024;

/// Appliance edition marker installed by `os/scripts/build.sh`.
const EDITION_FILE: &str = "/usr/lib/zetik/edition";

/// Largest accepted edition marker file.
const MAX_EDITION_BYTES: u64 = 64;

/// Interface managed when `--interface` is absent.
const DEFAULT_INTERFACE: &str = "eth0";

/// How often the dashboard reloads while it is shown.
const DASHBOARD_REFRESH: Duration = Duration::from_secs(5);

/// Startup or terminal failure, printed as a plain message.
struct CliError(String);

impl fmt::Debug for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "zetik-tui: {}", self.0)
    }
}

impl From<OsError> for CliError {
    fn from(err: OsError) -> Self {
        Self(err.to_string())
    }
}

impl From<io::Error> for CliError {
    fn from(err: io::Error) -> Self {
        Self(format!("terminal: {err}"))
    }
}

struct Cli {
    machine: PathBuf,
    edge: Option<SocketAddr>,
    trust_root: PathBuf,
    inbox: PathBuf,
    interface: String,
    edition: Option<OsEdition>,
}

fn main() -> Result<(), CliError> {
    let cli = parse(std::env::args().skip(1)).map_err(|msg| CliError(format!("{msg}\n{USAGE}")))?;
    let mut console = build_console(cli)?;
    let mut guard = TerminalGuard::enter()?;
    run(&mut console, &mut guard.terminal)
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut machine = None;
    let mut edge = None;
    let mut trust_root = None;
    let mut inbox = None;
    let mut interface = None;
    let mut edition = None;
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--machine" => machine = Some(PathBuf::from(value("--machine")?)),
            "--edge" => {
                let raw = value("--edge")?;
                edge = Some(
                    raw.parse::<SocketAddr>()
                        .map_err(|err| format!("--edge `{raw}`: {err}"))?,
                );
            }
            "--trust-root" => trust_root = Some(PathBuf::from(value("--trust-root")?)),
            "--inbox" => inbox = Some(PathBuf::from(value("--inbox")?)),
            "--interface" => interface = Some(value("--interface")?),
            "--edition" => {
                let raw = value("--edition")?;
                edition =
                    Some(OsEdition::parse(&raw).ok_or_else(|| {
                        format!("--edition `{raw}` is not community or enterprise")
                    })?);
            }
            "-h" | "--help" => return Err("help requested".to_owned()),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    Ok(Cli {
        machine: machine.ok_or("--machine is required")?,
        edge,
        trust_root: trust_root.ok_or("--trust-root is required")?,
        inbox: inbox.ok_or("--inbox is required")?,
        interface: interface.unwrap_or_else(|| DEFAULT_INTERFACE.to_owned()),
        edition,
    })
}

fn build_console(cli: Cli) -> Result<Console, CliError> {
    let mut host_config = FileHostConfig::default();
    if let Some(addr) = cli.edge {
        host_config.edge_endpoint = EdgeEndpoint::new(addr)?;
    }
    let host = FileApplianceHost::create(&cli.machine, host_config)?;
    let raw = read_bounded(&cli.trust_root, MAX_TRUST_ROOT_BYTES, "trust root")?;
    let trust_root =
        CompositeVerifyingKey::from_bytes(&raw).map_err(|err| OsError::InvalidValue {
            what: "trust root",
            reason: err.to_string(),
        })?;
    let arch = OsArch::current().ok_or_else(|| OsError::InvalidValue {
        what: "architecture",
        reason: format!("{} has no Zetik OS images", std::env::consts::ARCH),
    })?;
    let edition = match cli.edition {
        Some(edition) => edition,
        None => detect_edition(Path::new(EDITION_FILE))?,
    };
    let config = ConsoleConfig {
        interface: cli.interface,
        inbox: cli.inbox,
        trust_root,
        arch,
        edition,
        restore_target: None,
    };
    Ok(Console::new(Arc::new(host), config)?)
}

fn detect_edition(path: &Path) -> Result<OsEdition, OsError> {
    let raw = match read_bounded(path, MAX_EDITION_BYTES, "edition file") {
        Ok(bytes) => bytes,
        Err(OsError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            return Ok(OsEdition::Community);
        }
        Err(err) => return Err(err),
    };
    let text = std::str::from_utf8(&raw).map_err(|err| OsError::InvalidValue {
        what: "edition file",
        reason: err.to_string(),
    })?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(OsEdition::Community);
    }
    OsEdition::parse(trimmed).ok_or_else(|| OsError::InvalidValue {
        what: "edition file",
        reason: format!("`{trimmed}` is not community or enterprise"),
    })
}

fn run(
    console: &mut Console,
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
) -> Result<(), CliError> {
    let mut refreshed = Instant::now();
    loop {
        terminal.draw(|frame| console.render(frame))?;
        let wait = DASHBOARD_REFRESH.saturating_sub(refreshed.elapsed());
        if event::poll(wait)? {
            if let Event::Key(key) = event::read()? {
                console.handle_key(key);
            }
            continue;
        }
        if console.screen() == ConsoleScreen::Dashboard {
            console.refresh();
        }
        refreshed = Instant::now();
    }
}

/// Raw-mode alternate screen, restored on drop.
struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> Result<Self, CliError> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
    }
}
