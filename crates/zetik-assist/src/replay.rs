//! `zetik assist replay`: the Support digital twin for `.zdiag` bundles.
//!
//! [`replay_zdiag`] opens a bundle with the Support decapsulation key, then for every
//! scrubbed Flight Recorder frame it rebuilds the template IR, re-renders 1-bit preview
//! PNGs with `zetik-render`, recompiles the thermal payload with `zetik-backends`, and
//! sends it to a loopback `zetik-spool` virtual printer.
//!
//! The replay fails closed. Every frame is validated, rendered, compiled, and accepted
//! by the simulator in memory before a single file is written, so a wrong key, a
//! tampered bundle, or a malformed frame leaves the output directory untouched. Files
//! are only created inside the output directory, under names the replay chooses, and a
//! symbolic link in their place is refused.

// Rust guideline compliant 2026-12-11

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_backends::{BackendTarget, PrintJobConfig, compile};
use zetik_crypto::{HybridDecapsulationKey, SuiteId};
use zetik_expr::{CivilDate, EvalContext, Value};
use zetik_ir::{LabelDocument, VariableSpec};
use zetik_render::{
    Bitmap1Bit, BuiltinAssetResolver, ThermalHeadProfile, prepare_label, rasterize,
};
use zetik_spool::{HostStatus, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

use crate::zdiag::{
    FlightRecorderFrame, MAX_ZDIAG_BUNDLE_BYTES, ZDIAG_SUITE, ZdiagError, open_zdiag,
};

/// Length of the raw seed a Support `.zdiag` decapsulation key is derived from.
pub const ZDIAG_KEY_SEED_LEN: usize = 64;

/// Name of the JSON replay summary written into the output directory.
pub const REPLAY_SUMMARY_FILE: &str = "replay-summary.json";

/// Largest key file [`load_zdiag_key_file`] reads: a hex seed plus whitespace.
const MAX_KEY_FILE_BYTES: u64 = 4 * 1024;

/// Time the virtual printer gets to answer the `~HS` query that closes a frame.
const SIMULATOR_REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Largest `~HS` reply read back from the virtual printer.
const MAX_SIMULATOR_REPLY_BYTES: usize = 4 * 1024;

/// Zebra `~HS` replies carry three ETX-terminated frames.
const HS_FRAME_COUNT: usize = 3;

/// ASCII end-of-text byte closing each `~HS` frame.
const ETX: u8 = 0x03;

/// Error raised by [`replay_zdiag`] and the key loaders.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReplayError {
    /// The bundle failed to open: wrong key, tampering, or a schema violation.
    #[error("the .zdiag bundle was refused: {0}")]
    Bundle(ZdiagError),
    /// The bundle carries frames that were not scrubbed on export.
    #[error("the .zdiag bundle is not marked as scrubbed")]
    NotScrubbed,
    /// The Support decapsulation key file is not a valid seed.
    #[error("invalid .zdiag decapsulation key: {0}")]
    InvalidKey(&'static str),
    /// A frame cannot be replayed: bad template IR, variables, DPI, or protocol.
    #[error("frame {index} is malformed: {reason}")]
    MalformedFrame {
        /// Zero-based frame position in the bundle.
        index: usize,
        /// What is wrong with the frame.
        reason: String,
    },
    /// Rendering or backend compilation of a frame failed.
    #[error("frame {index} failed to replay: {reason}")]
    Replay {
        /// Zero-based frame position in the bundle.
        index: usize,
        /// Why the frame failed.
        reason: String,
    },
    /// The virtual printer simulator failed.
    #[error("virtual printer simulator failed: {0}")]
    Simulator(String),
    /// An output path would leave the output directory or follow a symbolic link.
    #[error("refused output path: {0}")]
    OutputEscape(String),
    /// Reading the inputs or writing the outputs failed.
    #[error("replay I/O failed: {0}")]
    Io(String),
}

impl From<ZdiagError> for ReplayError {
    fn from(err: ZdiagError) -> Self {
        Self::Bundle(err)
    }
}

/// Outcome of replaying one Flight Recorder frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FrameReplay {
    /// Zero-based frame position in the bundle.
    pub index: usize,
    /// Capture instant as an RFC 3339 UTC timestamp.
    pub recorded_at_utc: String,
    /// Print job the frame belongs to, if any.
    pub job_id: Option<String>,
    /// Template IR commit the label was compiled from, if any.
    pub template_commit_id: Option<String>,
    /// Payload format such as `ZPL2`.
    pub protocol: String,
    /// Print density in dots per inch.
    pub dpi: u32,
    /// Fault kind recorded with the frame, if any.
    pub fault_kind: Option<String>,
    /// `recompiled` when the payload was rebuilt from the template IR, `captured` when
    /// the frame had no template and its scrubbed payload was replayed as recorded.
    pub payload_source: String,
    /// Payload file name, relative to the output directory.
    pub payload_file: String,
    /// Payload length in bytes.
    pub payload_bytes: usize,
    /// Preview PNG file names, one per label page, relative to the output directory.
    pub png_files: Vec<String>,
    /// Labels the virtual printer printed for this frame.
    pub simulator_labels: u64,
    /// The virtual printer printed the payload and reported a healthy status.
    pub simulator_accepted: bool,
}

/// Structured result of [`replay_zdiag`], also written as [`REPLAY_SUMMARY_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplaySummary {
    /// Key identifier the bundle was sealed for.
    pub recipient_key_id: String,
    /// Bundle creation instant as an RFC 3339 UTC timestamp.
    pub created_at_utc: String,
    /// Bundle schema version.
    pub schema_version: u64,
    /// Whether the bundle declares its frames as scrubbed; always `true` after a replay.
    pub scrubbed: bool,
    /// Number of frames in the bundle.
    pub frame_count: u64,
    /// One entry per frame, in bundle order.
    pub frames: Vec<FrameReplay>,
    /// Time spent replaying, in milliseconds.
    pub elapsed_ms: u64,
}

impl ReplaySummary {
    /// Returns `true` when the virtual printer accepted every frame.
    #[must_use]
    pub fn all_accepted(&self) -> bool {
        self.frames.iter().all(|frame| frame.simulator_accepted)
    }

    /// Serializes the summary as pretty-printed JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Renders a human-readable multi-line summary.
    #[must_use]
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        let accepted = self
            .frames
            .iter()
            .filter(|frame| frame.simulator_accepted)
            .count();
        let _ = writeln!(
            out,
            "replayed {} frame(s) in {} ms: {accepted} accepted by the virtual printer",
            self.frame_count, self.elapsed_ms
        );
        let _ = writeln!(
            out,
            "bundle: recipient {} created {}",
            self.recipient_key_id, self.created_at_utc
        );
        for frame in &self.frames {
            let verdict = if frame.simulator_accepted {
                "accepted"
            } else {
                "REFUSED"
            };
            let _ = writeln!(
                out,
                "  frame {} [{}] {} @ {} dpi, {} payload {} ({} bytes), {} page(s), {} label(s) {verdict}{}",
                frame.index,
                frame.recorded_at_utc,
                frame.protocol,
                frame.dpi,
                frame.payload_source,
                frame.payload_file,
                frame.payload_bytes,
                frame.png_files.len(),
                frame.simulator_labels,
                frame
                    .fault_kind
                    .as_deref()
                    .map(|kind| format!(", recorded fault {kind}"))
                    .unwrap_or_default(),
            );
        }
        out
    }
}

/// Derives the Support decapsulation key from a key file's bytes.
///
/// Accepts the raw [`ZDIAG_KEY_SEED_LEN`]-byte seed or its lowercase or uppercase
/// hexadecimal form, with surrounding whitespace.
///
/// # Errors
///
/// Returns [`ReplayError::InvalidKey`] for any other length or non-hex text.
pub fn load_zdiag_key(bytes: &[u8]) -> Result<HybridDecapsulationKey, ReplayError> {
    let seed = parse_seed(bytes)?;
    HybridDecapsulationKey::from_seed(ZDIAG_SUITE, &seed)
        .map_err(|_| ReplayError::InvalidKey("the .zdiag suite is not supported"))
}

/// Reads a key file and derives the Support decapsulation key from it.
///
/// # Errors
///
/// Returns [`ReplayError::Io`] when the file cannot be read or is too large, and
/// [`ReplayError::InvalidKey`] when it does not hold a valid seed.
pub fn load_zdiag_key_file(path: &Path) -> Result<HybridDecapsulationKey, ReplayError> {
    let bytes = read_capped(path, MAX_KEY_FILE_BYTES, "key file")?;
    load_zdiag_key(&bytes)
}

/// Reads a `.zdiag` bundle file, refusing files above [`MAX_ZDIAG_BUNDLE_BYTES`].
///
/// # Errors
///
/// Returns [`ReplayError::Io`] when the file cannot be read or is too large.
pub fn read_zdiag_file(path: &Path) -> Result<Vec<u8>, ReplayError> {
    let cap = u64::try_from(MAX_ZDIAG_BUNDLE_BYTES).unwrap_or(u64::MAX);
    read_capped(path, cap, "bundle")
}

/// Replays a `.zdiag` bundle against the digital twin and writes its outputs to `out_dir`.
///
/// `out_dir` is created when missing. It receives one preview PNG per label page
/// (`frame-NNNN-page-MM.png`), one payload file per frame (`frame-NNNN.<ext>`), and
/// [`REPLAY_SUMMARY_FILE`].
///
/// # Errors
///
/// - [`ReplayError::Bundle`] when the bundle does not open under `key`.
/// - [`ReplayError::NotScrubbed`] when the bundle is not marked as scrubbed.
/// - [`ReplayError::MalformedFrame`] when a frame's IR, variables, DPI, or protocol is invalid.
/// - [`ReplayError::Replay`] when rendering or compilation fails.
/// - [`ReplayError::Simulator`] when the virtual printer cannot be reached.
/// - [`ReplayError::OutputEscape`] when `out_dir` or an output file is a symbolic link.
/// - [`ReplayError::Io`] when writing fails.
///
/// Nothing is written unless every frame replays.
pub async fn replay_zdiag(
    bundle: &[u8],
    key: &HybridDecapsulationKey,
    out_dir: &Path,
) -> Result<ReplaySummary, ReplayError> {
    let started = Instant::now();
    let contents = open_zdiag(bundle, key)?;
    if !contents.header.scrubbed {
        return Err(ReplayError::NotScrubbed);
    }

    let mut plans = contents
        .frames
        .iter()
        .enumerate()
        .map(|(index, frame)| plan_frame(index, frame))
        .collect::<Result<Vec<_>, _>>()?;

    let simulator = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("zetik-replay-twin")
            .with_tcp_bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .with_snmp_bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
    )
    .await
    .map_err(|err| ReplayError::Simulator(err.to_string()))?;
    let simulated = simulate_all(&simulator, &mut plans).await;
    simulator.shutdown().await;
    simulated?;

    let root = prepare_out_dir(out_dir)?;
    let mut frames = Vec::with_capacity(plans.len());
    for plan in plans {
        let mut png_files = Vec::with_capacity(plan.pages.len());
        for (page, png) in plan.pages.iter().enumerate() {
            let name = format!("frame-{:04}-page-{:02}.png", plan.index, page + 1);
            write_confined(&root, &name, png)?;
            png_files.push(name);
        }
        write_confined(&root, &plan.payload_file, &plan.payload)?;
        frames.push(FrameReplay {
            index: plan.index,
            recorded_at_utc: plan.recorded_at_utc,
            job_id: plan.job_id,
            template_commit_id: plan.template_commit_id,
            protocol: plan.protocol,
            dpi: plan.dpi,
            fault_kind: plan.fault_kind,
            payload_source: plan.payload_source.to_owned(),
            payload_file: plan.payload_file,
            payload_bytes: plan.payload.len(),
            png_files,
            simulator_labels: plan.simulator_labels,
            simulator_accepted: plan.simulator_accepted,
        });
    }

    let summary = ReplaySummary {
        recipient_key_id: contents.header.recipient_key_id,
        created_at_utc: contents.header.created_at_utc,
        schema_version: contents.header.schema_version,
        scrubbed: contents.header.scrubbed,
        frame_count: contents.header.frame_count,
        frames,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    };
    write_confined(&root, REPLAY_SUMMARY_FILE, summary.to_json().as_bytes())?;
    Ok(summary)
}

/// Usage line of the `assist replay` subcommand, shared by the Edge binaries.
pub const REPLAY_CLI_USAGE: &str =
    "assist replay <file.zdiag> --key <seed-file> --out-dir <dir> [--json]";

/// Parsed arguments of the `assist replay` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayCliArgs {
    /// Path of the `.zdiag` bundle to replay.
    pub bundle: PathBuf,
    /// Path of the Support decapsulation key seed file.
    pub key: PathBuf,
    /// Output directory for the PNG previews, payloads, and summary.
    pub out_dir: PathBuf,
    /// Print the JSON summary instead of the human-readable one.
    pub json: bool,
}

impl ReplayCliArgs {
    /// Parses the arguments that follow `assist replay`.
    ///
    /// # Errors
    ///
    /// Returns a message naming the missing, duplicated, or unknown argument.
    pub fn parse<I>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = String>,
    {
        let mut bundle = None;
        let mut key = None;
        let mut out_dir = None;
        let mut json = false;
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--key" => {
                    let value = iter.next().ok_or("--key requires a value")?;
                    set_once(&mut key, "--key", PathBuf::from(value))?;
                }
                "--out-dir" => {
                    let value = iter.next().ok_or("--out-dir requires a value")?;
                    set_once(&mut out_dir, "--out-dir", PathBuf::from(value))?;
                }
                "--json" => json = true,
                flag if flag.starts_with('-') => {
                    return Err(format!("unknown assist replay flag `{flag}`"));
                }
                path => set_once(&mut bundle, "the bundle path", PathBuf::from(path))?,
            }
        }
        Ok(Self {
            bundle: bundle.ok_or("missing <file.zdiag> for assist replay")?,
            key: key.ok_or("missing --key for assist replay")?,
            out_dir: out_dir.ok_or("missing --out-dir for assist replay")?,
            json,
        })
    }

    /// Loads the key and the bundle, then replays it into the output directory.
    ///
    /// # Errors
    ///
    /// Returns the [`ReplayError`] of [`load_zdiag_key_file`], [`read_zdiag_file`],
    /// or [`replay_zdiag`].
    pub async fn run(&self) -> Result<ReplaySummary, ReplayError> {
        let key = load_zdiag_key_file(&self.key)?;
        let bundle = read_zdiag_file(&self.bundle)?;
        replay_zdiag(&bundle, &key, &self.out_dir).await
    }

    /// Renders `summary` in the format these arguments ask for.
    #[must_use]
    pub fn render(&self, summary: &ReplaySummary) -> String {
        if self.json {
            summary.to_json()
        } else {
            summary.render_text()
        }
    }
}

fn set_once<T>(slot: &mut Option<T>, name: &str, value: T) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("{name} is given more than once"));
    }
    Ok(())
}

/// A frame rendered and compiled in memory, waiting for the simulator and the disk.
struct FramePlan {
    index: usize,
    recorded_at_utc: String,
    job_id: Option<String>,
    template_commit_id: Option<String>,
    protocol: String,
    dpi: u32,
    fault_kind: Option<String>,
    payload_source: &'static str,
    payload_file: String,
    payload: Vec<u8>,
    pages: Vec<Vec<u8>>,
    simulator_labels: u64,
    simulator_accepted: bool,
}

fn plan_frame(index: usize, frame: &FlightRecorderFrame) -> Result<FramePlan, ReplayError> {
    let malformed = |reason: String| ReplayError::MalformedFrame { index, reason };
    let failed = |reason: String| ReplayError::Replay { index, reason };

    let (target, extension) = backend_target(&frame.printer.protocol)
        .ok_or_else(|| malformed("unsupported printer protocol".to_owned()))?;
    let profile = match frame.printer.dpi {
        203 => ThermalHeadProfile::Dpi203,
        300 => ThermalHeadProfile::Dpi300,
        600 => ThermalHeadProfile::Dpi600,
        other => return Err(malformed(format!("unsupported thermal DPI {other}"))),
    };

    let (payload_source, payload, pages) = if let Some(ir_json) = &frame.template_ir_json {
        let doc = LabelDocument::from_json(ir_json)
            .map_err(|err| malformed(format!("template IR does not parse: {err}")))?;
        let ctx = eval_context(&doc, frame.variables_json.as_deref())
            .map_err(|reason| malformed(reason.to_owned()))?;
        let labels = prepare_label(&doc, &ctx, profile, &BuiltinAssetResolver::new(profile))
            .map_err(|err| failed(format!("label layout failed: {err}")))?;
        if labels.is_empty() {
            return Err(failed("the template produced no label page".to_owned()));
        }
        let pages = labels
            .iter()
            .map(|label| {
                rasterize(label)
                    .map_err(|err| failed(format!("rasterization failed: {err}")))
                    .and_then(|bitmap| encode_png(&bitmap).map_err(failed))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let payload = compile(&labels, target, &PrintJobConfig::default())
            .map_err(|err| failed(format!("backend compilation failed: {err}")))?;
        ("recompiled", payload, pages)
    } else {
        if frame.payload.is_empty() {
            return Err(malformed(
                "the frame has neither a template nor a payload".to_owned(),
            ));
        }
        ("captured", frame.payload.clone(), Vec::new())
    };

    Ok(FramePlan {
        index,
        recorded_at_utc: frame.recorded_at_utc.clone(),
        job_id: frame.job_id.clone(),
        template_commit_id: frame.template_commit_id.clone(),
        protocol: frame.printer.protocol.clone(),
        dpi: frame.printer.dpi,
        fault_kind: frame.fault_kind.clone(),
        payload_source,
        payload_file: format!("frame-{index:04}.{extension}"),
        payload,
        pages,
        simulator_labels: 0,
        simulator_accepted: false,
    })
}

/// Maps a recorded payload format name to its backend and payload file extension.
fn backend_target(protocol: &str) -> Option<(BackendTarget, &'static str)> {
    match protocol {
        "ZPL2" => Some((BackendTarget::Zpl2, "zpl")),
        "TSPL2" => Some((BackendTarget::Tspl2, "tspl")),
        "SBPL" => Some((BackendTarget::Sbpl, "sbpl")),
        "DPL" => Some((BackendTarget::Dpl, "dpl")),
        "PDF" => Some((BackendTarget::PdfA2b, "pdf")),
        _ => None,
    }
}

/// Binds the scrubbed variables of a frame, typing declared `int` and `date` variables.
fn eval_context(
    doc: &LabelDocument,
    variables_json: Option<&str>,
) -> Result<EvalContext, &'static str> {
    let mut ctx = EvalContext::new();
    let Some(json) = variables_json else {
        return Ok(ctx);
    };
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "variables are not JSON")?;
    let object = value.as_object().ok_or("variables are not a JSON object")?;
    for (name, raw) in object {
        let text = match raw {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Number(number) => number.to_string(),
            serde_json::Value::Bool(flag) => flag.to_string(),
            serde_json::Value::Null => String::new(),
            _ => return Err("a variable value is not a scalar"),
        };
        let bound = match doc.variables.get(name) {
            Some(VariableSpec::Int { .. } | VariableSpec::CounterRef { .. }) => text
                .trim()
                .parse::<i64>()
                .map_or_else(|_| Value::Str(text.clone()), Value::Int),
            Some(VariableSpec::Date {}) => {
                CivilDate::parse(&text).map_or_else(|_| Value::Str(text.clone()), Value::Date)
            }
            _ => Value::Str(text),
        };
        ctx.set_var(name.clone(), bound);
    }
    Ok(ctx)
}

/// Encodes a [`Bitmap1Bit`] as a 1-bit grayscale PNG.
fn encode_png(bitmap: &Bitmap1Bit) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, bitmap.width_dots(), bitmap.height_dots());
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let mut writer = encoder
            .write_header()
            .map_err(|err| format!("PNG header encoding failed: {err}"))?;
        // Bitmap1Bit uses 1 = heated (black); 1-bit PNG grayscale uses 0 = black.
        let inverted: Vec<u8> = bitmap.as_bytes().iter().map(|&b| !b).collect();
        writer
            .write_image_data(&inverted)
            .map_err(|err| format!("PNG image encoding failed: {err}"))?;
    }
    Ok(out)
}

async fn simulate_all(
    simulator: &VirtualPrinterHandle,
    plans: &mut [FramePlan],
) -> Result<(), ReplayError> {
    let addr = simulator.tcp_addr();
    for plan in plans {
        let before = simulator.printed_count().await;
        let status = send_to_simulator(addr, &plan.payload).await?;
        let after = simulator.printed_count().await;
        plan.simulator_labels = after.saturating_sub(before);
        plan.simulator_accepted = plan.simulator_labels > 0 && status.is_healthy();
    }
    Ok(())
}

/// Sends `payload` then a `~HS` query, and waits for the status reply.
///
/// The virtual printer handles a connection in order, so the reply proves the
/// payload was processed before it.
async fn send_to_simulator(addr: SocketAddr, payload: &[u8]) -> Result<HostStatus, ReplayError> {
    let simulator_err = |err: std::io::Error| ReplayError::Simulator(err.to_string());
    let mut stream = TcpStream::connect(addr).await.map_err(simulator_err)?;
    stream.write_all(payload).await.map_err(simulator_err)?;
    stream.write_all(b"~HS").await.map_err(simulator_err)?;
    stream.flush().await.map_err(simulator_err)?;

    let reply = tokio::time::timeout(SIMULATOR_REPLY_TIMEOUT, async {
        let mut reply = Vec::new();
        let mut chunk = [0_u8; 512];
        // `split` yields one more piece than there are ETX bytes.
        while reply.split(|&b| b == ETX).count() <= HS_FRAME_COUNT {
            let read = stream.read(&mut chunk).await.map_err(simulator_err)?;
            if read == 0 {
                return Err(ReplayError::Simulator(
                    "the virtual printer closed the connection".to_owned(),
                ));
            }
            reply.extend_from_slice(&chunk[..read]);
            if reply.len() > MAX_SIMULATOR_REPLY_BYTES {
                return Err(ReplayError::Simulator(
                    "the virtual printer reply is too long".to_owned(),
                ));
            }
        }
        Ok(reply)
    })
    .await
    .map_err(|_| ReplayError::Simulator("the virtual printer did not answer ~HS".to_owned()))??;

    HostStatus::parse_zpl_hs(&String::from_utf8_lossy(&reply))
        .map_err(|err| ReplayError::Simulator(err.to_string()))
}

/// Creates `out_dir` when missing and returns its canonical path.
fn prepare_out_dir(out_dir: &Path) -> Result<PathBuf, ReplayError> {
    match std::fs::symlink_metadata(out_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ReplayError::OutputEscape(format!(
                "{} is a symbolic link",
                out_dir.display()
            )));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(ReplayError::OutputEscape(format!(
                "{} is not a directory",
                out_dir.display()
            )));
        }
        Ok(_) => {}
        Err(_) => std::fs::create_dir_all(out_dir).map_err(|err| {
            ReplayError::Io(format!("cannot create {}: {err}", out_dir.display()))
        })?,
    }
    std::fs::canonicalize(out_dir)
        .map_err(|err| ReplayError::Io(format!("cannot resolve {}: {err}", out_dir.display())))
}

/// Writes `bytes` to `root/name`, refusing a symbolic link or a path outside `root`.
///
/// An existing regular file is replaced. The new file is opened with `create_new`,
/// which never follows a link planted between the check and the open.
fn write_confined(root: &Path, name: &str, bytes: &[u8]) -> Result<(), ReplayError> {
    let path = root.join(name);
    if path.parent() != Some(root) {
        return Err(ReplayError::OutputEscape(name.to_owned()));
    }
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ReplayError::OutputEscape(format!(
                "{} is a symbolic link",
                path.display()
            )));
        }
        Ok(meta) if meta.is_file() => std::fs::remove_file(&path)
            .map_err(|err| ReplayError::Io(format!("cannot replace {}: {err}", path.display())))?,
        Ok(_) => {
            return Err(ReplayError::OutputEscape(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        Err(_) => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|err| ReplayError::Io(format!("cannot create {}: {err}", path.display())))?;
    // No fsync: the outputs are a disposable Support workspace, regenerated by replaying again.
    file.write_all(bytes)
        .map_err(|err| ReplayError::Io(format!("cannot write {}: {err}", path.display())))
}

fn read_capped(path: &Path, cap: u64, what: &str) -> Result<Vec<u8>, ReplayError> {
    let file = std::fs::File::open(path)
        .map_err(|err| ReplayError::Io(format!("cannot open {what} {}: {err}", path.display())))?;
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| ReplayError::Io(format!("cannot read {what} {}: {err}", path.display())))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
        return Err(ReplayError::Io(format!(
            "{what} {} exceeds {cap} bytes",
            path.display()
        )));
    }
    Ok(bytes)
}

fn parse_seed(bytes: &[u8]) -> Result<[u8; ZDIAG_KEY_SEED_LEN], ReplayError> {
    if let Ok(seed) = <[u8; ZDIAG_KEY_SEED_LEN]>::try_from(bytes) {
        return Ok(seed);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ReplayError::InvalidKey("expected a 64-byte seed or 128 hex digits"))?
        .trim();
    if text.len() != ZDIAG_KEY_SEED_LEN * 2 {
        return Err(ReplayError::InvalidKey(
            "expected a 64-byte seed or 128 hex digits",
        ));
    }
    let mut seed = [0_u8; ZDIAG_KEY_SEED_LEN];
    let (pairs, _) = text.as_bytes().as_chunks::<2>();
    for (slot, &[high, low]) in seed.iter_mut().zip(pairs) {
        *slot = match (hex_value(high), hex_value(low)) {
            (Some(high), Some(low)) => (high << 4) | low,
            _ => return Err(ReplayError::InvalidKey("the key file holds non-hex text")),
        };
    }
    Ok(seed)
}

const fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// Suite every Support `.zdiag` key belongs to; asserted at compile time.
const _: () = assert!(matches!(ZDIAG_SUITE, SuiteId::X25519MlKem1024Aes256Gcm));
