//! `zetik-image`: package Zetik OS images without root, KVM, or `ovftool`.
//!
//! ```text
//! zetik-image ova --version <v> --arch <x86_64|aarch64> --vmdk <file> --out <file>
//!                 [--name <name>] [--cpus <n>] [--memory-mib <n>]
//! zetik-image verify-ova <file>
//! zetik-image zos --version <v> --arch <x86_64|aarch64> [--edition <community|enterprise>]
//!                 --min-schema <n> --roothash <hex> --rootfs <file> --verity <file>
//!                 --uki <file> --seed-file <file> --out <file> [--public-key-out <file>]
//! zetik-image verify-zos --trust-root <file> --arch <x86_64|aarch64>
//!                        [--edition <community|enterprise>] --zos <file>
//! zetik-image seal-release --release-dir <dir> --seed-file <file>
//!                          --version <v> --date <YYYY-MM-DD>
//!                          [--key-id <id>] [--channel <community|enterprise>]
//!                          [--url-prefix </releases/v...>]
//!                          [--manifest-out <file>] [--manifest-template <file>]
//! zetik-image verify-release --release-dir <dir> --trust-root <file>
//!                            [--manifest <file>]
//! ```
//!
//! `ova` wraps a streamOptimized VMDK (from `qemu-img convert -O vmdk -o
//! subformat=streamOptimized`) into a DMTF DSP0243 archive. `zos` signs a
//! root filesystem, its `dm-verity` hash tree, and a Unified Kernel Image
//! into a `.zos` update bundle with the 64-byte Cold Root seed. Exit codes:
//! `0` on success, `1` on any error.

// Rust guideline compliant 2026-12-13

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, SuiteId};
use zetik_os::{
    DEFAULT_COLD_ROOT_KEY_ID, MAX_ZOS_BUNDLE_BYTES, MAX_ZOS_UKI_BYTES, OsArch, OsEdition, OsError,
    OsUpdateManifest, OvfSpec, ReleaseSealOptions, ReleaseVerifyOptions, ZosLimits, ZosPayloads,
    ZosVerifier, read_bounded, seal_release, seal_zos, verify_ova, verify_release, write_atomic,
    write_ova,
};

const USAGE: &str = "usage: zetik-image <command>
commands:
  ova --version <v> --arch <x86_64|aarch64> --vmdk <file> --out <file>
      [--name <name>] [--cpus <n>] [--memory-mib <n>]
  verify-ova <file>
  zos --version <v> --arch <x86_64|aarch64> [--edition <community|enterprise>]
      --min-schema <n> --roothash <hex> --rootfs <file> --verity <file> --uki <file>
      --seed-file <file> --out <file> [--public-key-out <file>]
  verify-zos --trust-root <file> --arch <x86_64|aarch64>
      [--edition <community|enterprise>] --zos <file>
  seal-release --release-dir <dir> --seed-file <file> --version <v> --date <YYYY-MM-DD>
      [--key-id <id>] [--channel <community|enterprise>] [--url-prefix </releases/v...>]
      [--manifest-out <file>] [--manifest-template <file>]
  verify-release --release-dir <dir> --trust-root <file> [--manifest <file>]";

/// Size of a Cold Root seed file.
const SEED_BYTES: usize = 64;

/// Largest accepted trust root public key file.
const MAX_TRUST_ROOT_BYTES: u64 = 64 * 1024;

/// Default virtual CPU count of the appliance VM.
const DEFAULT_CPUS: u8 = 2;

/// Default guest memory of the appliance VM, in MiB.
const DEFAULT_MEMORY_MIB: u32 = 1024;

/// Flags each command accepts.
const OVA_FLAGS: &[&str] = &[
    "--version",
    "--arch",
    "--vmdk",
    "--out",
    "--name",
    "--cpus",
    "--memory-mib",
];
const ZOS_FLAGS: &[&str] = &[
    "--version",
    "--arch",
    "--edition",
    "--min-schema",
    "--roothash",
    "--rootfs",
    "--verity",
    "--uki",
    "--seed-file",
    "--out",
    "--public-key-out",
];
const VERIFY_ZOS_FLAGS: &[&str] = &["--trust-root", "--arch", "--edition", "--zos"];
const SEAL_RELEASE_FLAGS: &[&str] = &[
    "--release-dir",
    "--seed-file",
    "--version",
    "--date",
    "--key-id",
    "--channel",
    "--url-prefix",
    "--manifest-out",
    "--manifest-template",
];
const VERIFY_RELEASE_FLAGS: &[&str] = &["--release-dir", "--trust-root", "--manifest"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("zetik-image: {message}\n{USAGE}");
            ExitCode::FAILURE
        }
        Err(Failure::Os(err)) => {
            eprintln!("zetik-image: {err}");
            ExitCode::FAILURE
        }
    }
}

enum Failure {
    Usage(String),
    Os(OsError),
}

impl From<OsError> for Failure {
    fn from(err: OsError) -> Self {
        Self::Os(err)
    }
}

fn usage(message: impl Into<String>) -> Failure {
    Failure::Usage(message.into())
}

fn run(args: &[String]) -> Result<(), Failure> {
    let Some((command, rest)) = args.split_first() else {
        return Err(usage("missing command"));
    };
    match command.as_str() {
        "ova" => ova(&Flags::parse(rest, OVA_FLAGS)?),
        "verify-ova" => match rest {
            [file] => {
                let report = verify_ova(Path::new(file))?;
                for entry in &report.entries {
                    println!("{entry}");
                }
                println!("disk capacity: {} bytes", report.disk_capacity_bytes);
                Ok(())
            }
            _ => Err(usage("verify-ova needs exactly one file")),
        },
        "zos" => zos(&Flags::parse(rest, ZOS_FLAGS)?),
        "verify-zos" => verify_zos_cmd(&Flags::parse(rest, VERIFY_ZOS_FLAGS)?),
        "seal-release" => seal_release_cmd(&Flags::parse(rest, SEAL_RELEASE_FLAGS)?),
        "verify-release" => verify_release_cmd(&Flags::parse(rest, VERIFY_RELEASE_FLAGS)?),
        "-h" | "--help" => Err(usage("help requested")),
        other => Err(usage(format!("unknown command {other}"))),
    }
}

struct Flags(HashMap<&'static str, String>);

impl Flags {
    fn parse(args: &[String], allowed: &[&'static str]) -> Result<Self, Failure> {
        let mut values = HashMap::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let flag = allowed
                .iter()
                .find(|known| **known == arg.as_str())
                .ok_or_else(|| usage(format!("unexpected argument {arg}")))?;
            let value = args
                .next()
                .ok_or_else(|| usage(format!("{flag} needs a value")))?;
            if values.insert(*flag, value.clone()).is_some() {
                return Err(usage(format!("{flag} given twice")));
            }
        }
        Ok(Self(values))
    }

    fn optional(&self, flag: &str) -> Option<&str> {
        self.0.get(flag).map(String::as_str)
    }

    fn required(&self, flag: &str) -> Result<&str, Failure> {
        self.optional(flag)
            .ok_or_else(|| usage(format!("{flag} is required")))
    }

    fn path(&self, flag: &str) -> Result<PathBuf, Failure> {
        self.required(flag).map(PathBuf::from)
    }

    fn number<T: std::str::FromStr>(&self, flag: &str, default: Option<T>) -> Result<T, Failure> {
        match (self.optional(flag), default) {
            (Some(raw), _) => raw
                .parse()
                .map_err(|_| usage(format!("{flag} `{raw}` is not a number in range"))),
            (None, Some(value)) => Ok(value),
            (None, None) => Err(usage(format!("{flag} is required"))),
        }
    }

    fn arch(&self) -> Result<OsArch, Failure> {
        let raw = self.required("--arch")?;
        OsArch::parse(raw).ok_or_else(|| usage(format!("--arch `{raw}` is not x86_64 or aarch64")))
    }

    fn edition(&self) -> Result<OsEdition, Failure> {
        match self.optional("--edition") {
            Some(raw) => OsEdition::parse(raw)
                .ok_or_else(|| usage(format!("--edition `{raw}` is not community or enterprise"))),
            None => Ok(OsEdition::Community),
        }
    }
}

fn ova(flags: &Flags) -> Result<(), Failure> {
    let spec = OvfSpec {
        name: flags.optional("--name").unwrap_or("zetik-os").to_owned(),
        version: flags.required("--version")?.to_owned(),
        arch: flags.arch()?,
        cpus: flags.number("--cpus", Some(DEFAULT_CPUS))?,
        memory_mib: flags.number("--memory-mib", Some(DEFAULT_MEMORY_MIB))?,
    };
    let out = flags.path("--out")?;
    let summary = write_ova(&out, &spec, &flags.path("--vmdk")?)?;
    println!(
        "wrote {}: {}, {}, {} ({} bytes virtual)",
        out.display(),
        summary.ovf_name,
        summary.manifest_name,
        summary.disk_name,
        summary.disk.capacity_bytes
    );
    Ok(())
}

fn zos(flags: &Flags) -> Result<(), Failure> {
    let arch = flags.arch()?;
    let edition = flags.edition()?;
    let version = flags.required("--version")?;
    let min_schema: u32 = flags.number("--min-schema", None)?;
    let roothash = decode_hex(flags.required("--roothash")?)
        .ok_or_else(|| usage("--roothash must be an even-length hex string"))?;
    let out = flags.path("--out")?;

    let key = load_cold_root_key(&flags.path("--seed-file")?)?;

    let rootfs = read_bounded(&flags.path("--rootfs")?, MAX_ZOS_BUNDLE_BYTES, "rootfs")?;
    let verity = read_bounded(&flags.path("--verity")?, MAX_ZOS_BUNDLE_BYTES, "verity")?;
    let uki = read_bounded(&flags.path("--uki")?, MAX_ZOS_UKI_BYTES, "uki")?;
    let payloads = ZosPayloads {
        rootfs: &rootfs,
        verity: &verity,
        uki: &uki,
    };
    let manifest = OsUpdateManifest::for_payloads(version, arch, roothash, min_schema, &payloads)?
        .with_edition(edition);
    let bundle = seal_zos(&manifest, &payloads, &key)?;
    if u64::try_from(bundle.len()).unwrap_or(u64::MAX) > MAX_ZOS_BUNDLE_BYTES {
        return Err(OsError::InputTooLarge {
            what: ".zos bundle",
            limit: MAX_ZOS_BUNDLE_BYTES,
        }
        .into());
    }
    if let Some(public) = flags.optional("--public-key-out") {
        write_atomic(Path::new(public), &key.verifying_key().to_bytes())?;
    }
    write_atomic(&out, &bundle)?;
    println!("wrote {} ({} bytes)", out.display(), bundle.len());
    Ok(())
}

fn verify_zos_cmd(flags: &Flags) -> Result<(), Failure> {
    let arch = flags.arch()?;
    let edition = flags.edition()?;
    let trust_root_path = flags.path("--trust-root")?;
    let zos_path = flags.path("--zos")?;

    let raw_key = read_bounded(&trust_root_path, MAX_TRUST_ROOT_BYTES, "trust root")?;
    let root =
        CompositeVerifyingKey::from_bytes(&raw_key).map_err(|err| OsError::InvalidValue {
            what: "trust root",
            reason: err.to_string(),
        })?;
    let inbox = zos_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = zos_path
        .file_name()
        .map(Path::new)
        .ok_or_else(|| usage("--zos must name a file"))?;
    let limits = ZosLimits {
        rootfs_bytes: MAX_ZOS_BUNDLE_BYTES,
        verity_bytes: MAX_ZOS_BUNDLE_BYTES,
        uki_bytes: MAX_ZOS_UKI_BYTES,
    };
    let verified = ZosVerifier::new(root, arch, limits)
        .with_edition(edition)
        .verify(inbox, file_name)?;
    let manifest = verified.manifest();
    println!(
        "verified {}: version={} arch={} edition={} min_schema={}",
        zos_path.display(),
        manifest.version,
        manifest.arch,
        manifest.edition,
        manifest.min_schema_version
    );
    Ok(())
}

fn load_cold_root_key(seed_path: &Path) -> Result<CompositeSigningKey, Failure> {
    let seed_raw = read_bounded(
        seed_path,
        u64::try_from(SEED_BYTES).unwrap_or(u64::MAX),
        "seed file",
    )?;
    let seed: [u8; SEED_BYTES] =
        seed_raw
            .as_slice()
            .try_into()
            .map_err(|_| OsError::InvalidValue {
                what: "seed file",
                reason: format!("a Cold Root seed is exactly {SEED_BYTES} bytes"),
            })?;
    CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &seed).map_err(|err| {
        OsError::InvalidValue {
            what: "seed file",
            reason: err.to_string(),
        }
        .into()
    })
}

fn seal_release_cmd(flags: &Flags) -> Result<(), Failure> {
    let release_dir = flags.path("--release-dir")?;
    let seed_file = flags.path("--seed-file")?;
    let version = flags.required("--version")?.to_owned();
    let release_date = flags.required("--date")?.to_owned();
    let key_id = flags
        .optional("--key-id")
        .unwrap_or(DEFAULT_COLD_ROOT_KEY_ID)
        .to_owned();
    let channel = match flags.optional("--channel") {
        Some(raw) => OsEdition::parse(raw)
            .ok_or_else(|| usage(format!("--channel `{raw}` is not community or enterprise")))?,
        None => OsEdition::Community,
    };
    let url_prefix = flags
        .optional("--url-prefix")
        .map_or_else(|| format!("/releases/v{version}"), ToOwned::to_owned);
    let manifest_out = flags.optional("--manifest-out").map(PathBuf::from);
    let manifest_template = flags.optional("--manifest-template").map(PathBuf::from);

    let key = load_cold_root_key(&seed_file)?;
    let opts = ReleaseSealOptions {
        release_dir,
        version,
        release_date,
        key_id,
        channel,
        url_prefix,
        manifest_out,
        manifest_template,
    };
    let report = seal_release(&opts, &key)?;
    println!(
        "sealed release {}: key_id={} fingerprint={} zos={} sboms={} checksums={} manifest_artifacts={}",
        report.version,
        report.key_id,
        report.cold_root_fingerprint,
        report.sealed_zos.len(),
        report.signed_sboms.len(),
        report.checksummed_files.len(),
        report.manifest_artifact_count,
    );
    Ok(())
}

fn verify_release_cmd(flags: &Flags) -> Result<(), Failure> {
    let opts = ReleaseVerifyOptions {
        release_dir: flags.path("--release-dir")?,
        trust_root: flags.path("--trust-root")?,
        manifest: flags.optional("--manifest").map(PathBuf::from),
    };
    let report = verify_release(&opts)?;
    println!(
        "verified release: fingerprint={} checksums={} zos={} sboms={} manifest_artifacts={}",
        report.cold_root_fingerprint,
        report.verified_checksums,
        report.verified_zos.len(),
        report.verified_sboms.len(),
        report
            .verified_manifest_artifacts
            .map_or_else(|| "none".to_owned(), |n| n.to_string()),
    );
    Ok(())
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(pair, 16).ok()
        })
        .collect()
}
