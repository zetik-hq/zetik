//! Air-Gap fixture generator for the Playwright Air-Gap E2E suite.
//!
//! **Test-only keys.** Every key below derives from a fixed, public seed. A node that
//! trusts [`cold_root`] trusts anything this program signs: never configure it outside
//! a test harness.
//!
//! Subcommands:
//!
//! - `cold-root-hex`: prints the Cold Root verifying key as hex, ready for
//!   `--license-cold-root-hex` and `--zfix-cold-root-hex`.
//! - `bundle --fingerprint <FP> --out-dir <DIR>`: writes `delegation.ldc`, then
//!   `valid.zlic`, `grace.zlic` and `expired.zlic` bound to `<FP>` and dated from the
//!   system clock, then `valid.frames` and `valid-hl.frames`: one Fountain Code frame
//!   per line for `valid.zlic`, at `k = 3` and at the High-Legibility `k = 8`.
//! - `zfix --printer-id <ID> --out <FILE>`: writes a `.zfix` that retunes printer
//!   `<ID>` to 300 dpi with registration offsets `(-250, 125)` µm.

// Rust guideline compliant 2026-12-12

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use zetik_assist::seal_zfix;
use zetik_assist::zfix::{PrinterEndpointTuning, ZfixOperation, ZfixPatch, ZfixTarget};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_license::{
    DEFAULT_FOUNTAIN_K, Edition, FountainEncoder, HIGH_LEGIBILITY_FOUNTAIN_K, HardwareFingerprint,
    LicenseDelegationCertificate, LicensePayload,
};

const DAY_MS: i64 = 86_400_000;
const LICENSE_KEY_ID: &str = "la-e2e-01";
const GRACE_DAYS: u32 = 30;
/// Extra repair frames written past `k`, so a scan may skip a few.
const EXTRA_FRAMES: u32 = 4;

type Fallible<T> = Result<T, String>;

fn key(suite: SuiteId, seed_byte: u8) -> Fallible<CompositeSigningKey> {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).map_err(|err| format!("key: {err}"))
}

/// Test-only Cold Root: trusted for License Delegation Certificates and `.zfix`.
fn cold_root() -> Fallible<CompositeSigningKey> {
    key(SuiteId::Ed25519SlhDsaSha2_256s, 0xE2)
}

/// Test-only License Authority key the delegation certificate names.
fn license_key() -> Fallible<CompositeSigningKey> {
    key(SuiteId::Ed25519MlDsa87, 0xE3)
}

fn now_unix_ms() -> Fallible<i64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock before 1970: {err}"))?;
    i64::try_from(elapsed.as_millis()).map_err(|_| "system clock out of range".to_owned())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn flag(args: &[String], name: &str) -> Fallible<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
        .ok_or_else(|| format!("missing `{name} <value>`"))
}

fn write(path: &Path, bytes: &[u8]) -> Fallible<()> {
    std::fs::write(path, bytes).map_err(|err| format!("write {}: {err}", path.display()))
}

fn zlic(
    fingerprint: &HardwareFingerprint,
    license_id: &str,
    issued_at: i64,
    expires_at: i64,
) -> Fallible<Vec<u8>> {
    LicensePayload {
        license_id: license_id.to_owned(),
        issuer_key_id: LICENSE_KEY_ID.to_owned(),
        tenant_id: "tenant-e2e".to_owned(),
        edition: Edition::Enterprise,
        max_sites: 5,
        hardware_fingerprint: fingerprint.clone(),
        issued_at_unix_ms: issued_at,
        expires_at_unix_ms: expires_at,
        grace_days: GRACE_DAYS,
        partner_id: None,
        modules: vec!["airgap-diagnostics".to_owned()],
    }
    .sign(&license_key()?)
    .map_err(|err| format!("sign {license_id}: {err}"))
}

fn frames(zlic: &[u8], k: usize) -> Fallible<String> {
    let encoder = FountainEncoder::new(zlic, k).map_err(|err| format!("fountain: {err}"))?;
    let count = u32::try_from(k).map_err(|_| "k out of range".to_owned())? + EXTRA_FRAMES;
    let mut out = String::new();
    for seq in 1..=count {
        out.push_str(
            &encoder
                .frame(seq)
                .map_err(|err| format!("fountain frame {seq}: {err}"))?,
        );
        out.push('\n');
    }
    Ok(out)
}

fn bundle(args: &[String]) -> Fallible<()> {
    let fingerprint = HardwareFingerprint::parse(&flag(args, "--fingerprint")?)
        .map_err(|err| format!("fingerprint: {err}"))?;
    let out_dir = PathBuf::from(flag(args, "--out-dir")?);
    std::fs::create_dir_all(&out_dir).map_err(|err| format!("create out dir: {err}"))?;
    let now = now_unix_ms()?;
    let issued_long_ago = now - 400 * DAY_MS;

    let delegation = LicenseDelegationCertificate {
        cert_id: "ldc-e2e-0001".to_owned(),
        issuer_key_id: LICENSE_KEY_ID.to_owned(),
        delegate_verifying_key: license_key()?.verifying_key(),
        not_before_unix_ms: issued_long_ago - DAY_MS,
        not_after_unix_ms: now + 800 * DAY_MS,
        revoked_key_ids: Vec::new(),
    }
    .sign(&cold_root()?)
    .map_err(|err| format!("sign delegation: {err}"))?;
    write(&out_dir.join("delegation.ldc"), &delegation)?;

    let valid = zlic(
        &fingerprint,
        "lic-e2e-valid",
        now - DAY_MS,
        now + 365 * DAY_MS,
    )?;
    write(&out_dir.join("valid.zlic"), &valid)?;
    // Expired one day ago: inside the 30-day grace period.
    let grace = zlic(&fingerprint, "lic-e2e-grace", issued_long_ago, now - DAY_MS)?;
    write(&out_dir.join("grace.zlic"), &grace)?;
    // Expired forty days ago: past the grace period.
    let expired = zlic(
        &fingerprint,
        "lic-e2e-expired",
        issued_long_ago,
        now - 40 * DAY_MS,
    )?;
    write(&out_dir.join("expired.zlic"), &expired)?;

    write(
        &out_dir.join("valid.frames"),
        frames(&valid, DEFAULT_FOUNTAIN_K)?.as_bytes(),
    )?;
    write(
        &out_dir.join("valid-hl.frames"),
        frames(&valid, HIGH_LEGIBILITY_FOUNTAIN_K)?.as_bytes(),
    )
}

fn zfix(args: &[String]) -> Fallible<()> {
    let printer_id = flag(args, "--printer-id")?;
    let out = PathBuf::from(flag(args, "--out")?);
    let now = now_unix_ms()?;
    let patch = ZfixPatch {
        patch_id: "zfix-e2e-0001".to_owned(),
        target: ZfixTarget::AnyNode,
        issued_at_unix_ms: now - 60_000,
        expires_at_unix_ms: now + 3_600_000,
        summary: "Retune the line printer to 300 dpi".to_owned(),
        operations: vec![ZfixOperation::PrinterEndpointTuning(
            PrinterEndpointTuning {
                printer_id,
                dpi: Some(300),
                offset_x_um: Some(-250),
                offset_y_um: Some(125),
                protocol: None,
            },
        )],
    };
    let file = seal_zfix(&patch, &cold_root()?).map_err(|err| format!("seal .zfix: {err}"))?;
    write(&out, &file)
}

fn run(args: &[String]) -> Fallible<()> {
    match args.first().map(String::as_str) {
        Some("cold-root-hex") => {
            println!("{}", hex(&cold_root()?.verifying_key().to_bytes()));
            Ok(())
        }
        Some("bundle") => bundle(&args[1..]),
        Some("zfix") => zfix(&args[1..]),
        _ => Err("usage: airgap_fixture <cold-root-hex | bundle | zfix> [flags]".to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("airgap_fixture: {message}");
            ExitCode::FAILURE
        }
    }
}
