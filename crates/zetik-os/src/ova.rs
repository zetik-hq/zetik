//! DMTF DSP0243 `.ova` packaging: OVF descriptor, SHA-256 manifest, and a
//! streamOptimized VMDK in a POSIX ustar archive.
//!
//! The packager is pure Rust and needs neither root, KVM, nor `VMware`
//! `ovftool`. `qemu-img` produces the streamOptimized VMDK upstream; this
//! module checks it, describes it, and archives it.

// Rust guideline compliant 2026-12-13

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use zetik_crypto::{SHA256_LEN, Sha256Hasher};

use crate::bundle::OsArch;
use crate::error::{OsError, io_context};
use crate::paths::validate_file_name;

/// Smallest guest memory an appliance image may declare, in MiB.
pub const MIN_APPLIANCE_MEMORY_MIB: u32 = 512;

/// `ovf:format` URI of a streamOptimized VMDK disk.
pub const OVF_DISK_FORMAT: &str =
    "http://www.vmware.com/interfaces/specifications/vmdk.html#streamOptimized";

const OVF_NS: &str = "http://schemas.dmtf.org/ovf/envelope/1";
const BLOCK: usize = 512;
const SECTOR_BYTES: u64 = 512;
/// Largest entry a ustar size field holds: eleven octal digits.
const MAX_USTAR_ENTRY_BYTES: u64 = 0o777_7777_7777;
const MAX_OVF_BYTES: u64 = 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
/// The embedded descriptor must sit inside this prefix of the disk.
const VMDK_PROBE_BYTES: usize = 64 * 1024;
const VMDK_MAGIC: &[u8; 4] = b"KDMV";
const VMDK_FLAG_COMPRESSED: u32 = 1 << 16;
const VMDK_FLAG_MARKERS: u32 = 1 << 17;
const VMDK_COMPRESS_DEFLATE: u16 = 1;

/// What the packager learned from a streamOptimized VMDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmdkInfo {
    /// Virtual disk size seen by the guest, in bytes.
    pub capacity_bytes: u64,
    /// Size of the compressed VMDK file, in bytes.
    pub file_bytes: u64,
}

/// Virtual machine settings written into the OVF descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OvfSpec {
    /// Product name: lowercase ASCII letters, digits, and `-`.
    pub name: String,
    /// Release version: ASCII letters, digits, `.`, `_`, `+`, and `-`.
    pub version: String,
    /// Guest CPU architecture.
    pub arch: OsArch,
    /// Virtual CPU count, at least one.
    pub cpus: u8,
    /// Guest memory in MiB, at least [`MIN_APPLIANCE_MEMORY_MIB`].
    pub memory_mib: u32,
}

impl OvfSpec {
    /// Returns the base file name shared by the `.ovf`, `.mf`, and `.vmdk` entries.
    #[must_use]
    pub fn base_name(&self) -> String {
        format!("{}-{}-{}", self.name, self.version, self.arch)
    }

    /// Renders the OVF 1.x envelope describing one disk named `disk_file`.
    ///
    /// The descriptor declares UEFI firmware, one SATA disk, and one E1000
    /// network adapter, which every mainstream hypervisor imports.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] when a field is out of range or holds
    /// characters outside its allowlist, and [`OsError::InvalidName`] when
    /// `disk_file` is not a plain `.vmdk` file name.
    pub fn render(&self, disk_file: &str, disk: &VmdkInfo) -> Result<String, OsError> {
        self.validate()?;
        validate_file_name(disk_file, &[".vmdk"])?;
        let name = &self.name;
        let version = &self.version;
        let cpus = self.cpus;
        let memory = self.memory_mib;
        let capacity = disk.capacity_bytes;
        let size = disk.file_bytes;
        let (os_id, os_type, description) = match self.arch {
            OsArch::Aarch64 => (101, "arm-other6xLinux64Guest", "Linux 64-bit Arm (EBBR)"),
            _ => (101, "other5xLinux64Guest", "Linux 64-bit x86 (UEFI)"),
        };
        let mut xml = String::new();
        let _ = write!(
            xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Envelope xmlns="{OVF_NS}" xmlns:ovf="{OVF_NS}" xmlns:rasd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_ResourceAllocationSettingData" xmlns:vssd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_VirtualSystemSettingData" xmlns:vmw="http://www.vmware.com/schema/ovf" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <References>
    <File ovf:href="{disk_file}" ovf:id="file1" ovf:size="{size}"/>
  </References>
  <DiskSection>
    <Info>Virtual disks</Info>
    <Disk ovf:capacity="{capacity}" ovf:capacityAllocationUnits="byte" ovf:diskId="vmdisk1" ovf:fileRef="file1" ovf:format="{OVF_DISK_FORMAT}"/>
  </DiskSection>
  <NetworkSection>
    <Info>Logical networks</Info>
    <Network ovf:name="VM Network">
      <Description>Plant network</Description>
    </Network>
  </NetworkSection>
  <VirtualSystem ovf:id="{name}">
    <Info>Zetik OS Appliance</Info>
    <Name>{name}</Name>
    <ProductSection>
      <Info>Product information</Info>
      <Product>Zetik OS</Product>
      <Vendor>Zetik</Vendor>
      <Version>{version}</Version>
    </ProductSection>
    <OperatingSystemSection ovf:id="{os_id}" vmw:osType="{os_type}">
      <Info>Guest operating system</Info>
      <Description>{description}</Description>
    </OperatingSystemSection>
    <VirtualHardwareSection>
      <Info>Virtual hardware requirements</Info>
      <System>
        <vssd:ElementName>Virtual Hardware Family</vssd:ElementName>
        <vssd:InstanceID>0</vssd:InstanceID>
        <vssd:VirtualSystemIdentifier>{name}</vssd:VirtualSystemIdentifier>
        <vssd:VirtualSystemType>vmx-14</vssd:VirtualSystemType>
      </System>
      <Item>
        <rasd:AllocationUnits>hertz * 10^6</rasd:AllocationUnits>
        <rasd:Description>Number of virtual CPUs</rasd:Description>
        <rasd:ElementName>{cpus} virtual CPU(s)</rasd:ElementName>
        <rasd:InstanceID>1</rasd:InstanceID>
        <rasd:ResourceType>3</rasd:ResourceType>
        <rasd:VirtualQuantity>{cpus}</rasd:VirtualQuantity>
      </Item>
      <Item>
        <rasd:AllocationUnits>byte * 2^20</rasd:AllocationUnits>
        <rasd:Description>Memory size</rasd:Description>
        <rasd:ElementName>{memory} MB of memory</rasd:ElementName>
        <rasd:InstanceID>2</rasd:InstanceID>
        <rasd:ResourceType>4</rasd:ResourceType>
        <rasd:VirtualQuantity>{memory}</rasd:VirtualQuantity>
      </Item>
      <Item>
        <rasd:Address>0</rasd:Address>
        <rasd:Description>SATA controller</rasd:Description>
        <rasd:ElementName>SATA controller 0</rasd:ElementName>
        <rasd:InstanceID>3</rasd:InstanceID>
        <rasd:ResourceSubType>vmware.sata.ahci</rasd:ResourceSubType>
        <rasd:ResourceType>20</rasd:ResourceType>
      </Item>
      <Item>
        <rasd:AddressOnParent>0</rasd:AddressOnParent>
        <rasd:ElementName>Hard disk 1</rasd:ElementName>
        <rasd:HostResource>ovf:/disk/vmdisk1</rasd:HostResource>
        <rasd:InstanceID>4</rasd:InstanceID>
        <rasd:Parent>3</rasd:Parent>
        <rasd:ResourceType>17</rasd:ResourceType>
      </Item>
      <Item>
        <rasd:AddressOnParent>7</rasd:AddressOnParent>
        <rasd:AutomaticAllocation>true</rasd:AutomaticAllocation>
        <rasd:Connection>VM Network</rasd:Connection>
        <rasd:Description>E1000 ethernet adapter on "VM Network"</rasd:Description>
        <rasd:ElementName>Network adapter 1</rasd:ElementName>
        <rasd:InstanceID>5</rasd:InstanceID>
        <rasd:ResourceSubType>E1000</rasd:ResourceSubType>
        <rasd:ResourceType>10</rasd:ResourceType>
      </Item>
      <vmw:Config ovf:required="false" vmw:key="firmware" vmw:value="efi"/>
    </VirtualHardwareSection>
  </VirtualSystem>
</Envelope>
"#
        );
        Ok(xml)
    }

    fn validate(&self) -> Result<(), OsError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 64
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !name_ok {
            return Err(invalid(
                "name",
                "must be 1 to 64 lowercase ASCII letters, digits, or '-'",
            ));
        }
        let version_ok = !self.version.is_empty()
            && self.version.len() <= 64
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'));
        if !version_ok {
            return Err(invalid(
                "version",
                "must be 1 to 64 ASCII letters, digits, '.', '_', '+', or '-'",
            ));
        }
        if self.cpus == 0 {
            return Err(invalid("cpus", "at least one virtual CPU is required"));
        }
        if self.memory_mib < MIN_APPLIANCE_MEMORY_MIB {
            return Err(invalid(
                "memory",
                format!("at least {MIN_APPLIANCE_MEMORY_MIB} MiB is required"),
            ));
        }
        Ok(())
    }
}

/// Renders an OVF manifest: one `SHA256(<file>)= <hex>` line per entry.
#[must_use]
pub fn render_ova_manifest(entries: &[(&str, [u8; SHA256_LEN])]) -> String {
    let mut out = String::new();
    for (name, digest) in entries {
        let _ = writeln!(out, "SHA256({name})= {}", hex(digest));
    }
    out
}

/// Checks that `path` is a streamOptimized VMDK and reads its capacity.
///
/// The sparse extent header must carry the `KDMV` magic, the compressed-grain
/// and marker flags, deflate compression, and an embedded descriptor with
/// `createType="streamOptimized"`.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] with `what = "vmdk"` when the file is not
/// a streamOptimized VMDK, or [`OsError::Io`] when it cannot be read.
pub fn inspect_stream_optimized_vmdk(path: &Path) -> Result<VmdkInfo, OsError> {
    let context = || format!("reading {}", path.display());
    let file = File::open(path).map_err(io_context(context()))?;
    let file_bytes = file.metadata().map_err(io_context(context()))?.len();
    let mut probe = Vec::new();
    file.take(u64::try_from(VMDK_PROBE_BYTES).unwrap_or(u64::MAX))
        .read_to_end(&mut probe)
        .map_err(io_context(context()))?;
    let capacity_bytes = parse_vmdk_header(&probe)?;
    Ok(VmdkInfo {
        capacity_bytes,
        file_bytes,
    })
}

/// Names and digests of a written `.ova`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OvaSummary {
    /// Name of the OVF descriptor entry.
    pub ovf_name: String,
    /// Name of the manifest entry.
    pub manifest_name: String,
    /// Name of the disk entry.
    pub disk_name: String,
    /// `SHA-256` of the disk entry.
    pub disk_sha256: [u8; SHA256_LEN],
    /// What the packager read from the disk.
    pub disk: VmdkInfo,
}

/// Writes a DSP0243 `.ova` at `out` from `spec` and the VMDK at `vmdk`.
///
/// Entries are the `.ovf` descriptor, the `.mf` manifest, then the disk, as
/// DSP0243 requires. The archive is written to a temporary file next to `out`
/// and renamed into place, so a failure leaves no partial archive behind.
///
/// # Errors
///
/// Returns every error of [`inspect_stream_optimized_vmdk`] and
/// [`OvfSpec::render`], [`OsError::InputTooLarge`] when the disk exceeds a
/// ustar entry, or [`OsError::Io`] when a file cannot be read or written.
pub fn write_ova(out: &Path, spec: &OvfSpec, vmdk: &Path) -> Result<OvaSummary, OsError> {
    let disk = inspect_stream_optimized_vmdk(vmdk)?;
    if disk.file_bytes > MAX_USTAR_ENTRY_BYTES {
        return Err(OsError::InputTooLarge {
            what: "vmdk",
            limit: MAX_USTAR_ENTRY_BYTES,
        });
    }
    let base = spec.base_name();
    let ovf_name = format!("{base}.ovf");
    let manifest_name = format!("{base}.mf");
    let disk_name = format!("{base}.vmdk");
    let ovf = spec.render(&disk_name, &disk)?;
    let disk_sha256 = sha256_file(vmdk)?;
    let manifest = render_ova_manifest(&[
        (&ovf_name, zetik_crypto::compute_sha256(ovf.as_bytes())),
        (&disk_name, disk_sha256),
    ]);

    let file_name = out
        .file_name()
        .ok_or_else(|| invalid("ova", "output path has no file name"))?;
    let temp = out.with_file_name(format!(".{}.tmp", file_name.to_string_lossy()));
    let result = write_archive(
        &temp,
        &[
            (&ovf_name, Entry::Bytes(ovf.as_bytes())),
            (&manifest_name, Entry::Bytes(manifest.as_bytes())),
            (&disk_name, Entry::File(vmdk, disk.file_bytes)),
        ],
    )
    .and_then(|()| {
        fs::rename(&temp, out).map_err(io_context(format!("renaming {}", temp.display())))
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    Ok(OvaSummary {
        ovf_name,
        manifest_name,
        disk_name,
        disk_sha256,
        disk,
    })
}

/// Structure of a `.ova` that passed [`verify_ova`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OvaReport {
    /// Entry names in archive order.
    pub entries: Vec<String>,
    /// Virtual capacity declared by the disk, in bytes.
    pub disk_capacity_bytes: u64,
}

/// Checks a `.ova` the way a hypervisor import does.
///
/// The archive must be POSIX ustar with valid header checksums and hold, in
/// order, one `.ovf`, one `.mf`, and one streamOptimized `.vmdk`. The OVF must
/// parse as an OVF 1.x envelope whose file reference and disk capacity match
/// the disk entry, and the manifest must list the `SHA-256` of both the OVF
/// and the disk.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] with `what = "ova"` or `"vmdk"` naming
/// the first structural problem, or [`OsError::Io`] when the file cannot be
/// read.
pub fn verify_ova(path: &Path) -> Result<OvaReport, OsError> {
    let context = || format!("reading {}", path.display());
    let mut reader = BufReader::new(File::open(path).map_err(io_context(context()))?);
    let mut entries = Vec::new();
    let mut ovf: Option<(String, Vec<u8>)> = None;
    let mut manifest: Option<Vec<u8>> = None;
    let mut disk: Option<(String, u64, [u8; SHA256_LEN], u64)> = None;
    loop {
        let mut header = [0_u8; BLOCK];
        reader
            .read_exact(&mut header)
            .map_err(|_| invalid("ova", "archive is truncated: missing end-of-archive blocks"))?;
        if header.iter().all(|&b| b == 0) {
            let mut second = [0_u8; BLOCK];
            reader
                .read_exact(&mut second)
                .map_err(|_| invalid("ova", "archive ends after one zero block"))?;
            if second.iter().any(|&b| b != 0) {
                return Err(invalid("ova", "data after the first end-of-archive block"));
            }
            break;
        }
        let (name, size) = parse_ustar_header(&header)?;
        let index = entries.len();
        entries.push(name.clone());
        match index {
            0 if has_extension(&name, "ovf") => {
                ovf = Some((name, read_entry(&mut reader, size, MAX_OVF_BYTES)?));
            }
            1 if has_extension(&name, "mf") => {
                manifest = Some(read_entry(&mut reader, size, MAX_MANIFEST_BYTES)?);
            }
            2 if has_extension(&name, "vmdk") => {
                let (digest, capacity) = hash_disk_entry(&mut reader, size)?;
                disk = Some((name, size, digest, capacity));
            }
            _ => {
                return Err(invalid(
                    "ova",
                    format!(
                        "entry {} `{name}` is out of order; expected .ovf, .mf, .vmdk",
                        index + 1
                    ),
                ));
            }
        }
        skip_padding(&mut reader, size)?;
    }
    let (
        Some((ovf_name, ovf)),
        Some(manifest),
        Some((disk_name, disk_size, disk_digest, capacity)),
    ) = (ovf, manifest, disk)
    else {
        return Err(invalid(
            "ova",
            "archive must hold an .ovf, an .mf, and a .vmdk",
        ));
    };
    check_manifest(
        &manifest,
        &[
            (&ovf_name, zetik_crypto::compute_sha256(&ovf)),
            (&disk_name, disk_digest),
        ],
    )?;
    check_ovf(&ovf, &disk_name, disk_size, capacity)?;
    Ok(OvaReport {
        entries,
        disk_capacity_bytes: capacity,
    })
}

enum Entry<'a> {
    Bytes(&'a [u8]),
    File(&'a Path, u64),
}

fn write_archive(path: &Path, entries: &[(&str, Entry<'_>)]) -> Result<(), OsError> {
    let context = || format!("writing {}", path.display());
    let _ = fs::remove_file(path);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_context(context()))?;
    let mut out = BufWriter::new(file);
    for (name, entry) in entries {
        let size = match entry {
            Entry::Bytes(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            Entry::File(_, size) => *size,
        };
        out.write_all(&ustar_header(name, size)?)
            .map_err(io_context(context()))?;
        match entry {
            Entry::Bytes(bytes) => out.write_all(bytes).map_err(io_context(context()))?,
            Entry::File(source, _) => {
                let src = File::open(source)
                    .map_err(io_context(format!("reading {}", source.display())))?;
                let copied =
                    io::copy(&mut src.take(size), &mut out).map_err(io_context(context()))?;
                if copied != size {
                    return Err(invalid("vmdk", "disk changed size while it was archived"));
                }
            }
        }
        out.write_all(&vec![0_u8; padding(size)])
            .map_err(io_context(context()))?;
    }
    out.write_all(&[0_u8; 2 * BLOCK])
        .map_err(io_context(context()))?;
    let file = out
        .into_inner()
        .map_err(|err| io_context(context())(err.into_error()))?;
    file.sync_all().map_err(io_context(context()))
}

fn ustar_header(name: &str, size: u64) -> Result<[u8; BLOCK], OsError> {
    if name.is_empty() || name.len() > 99 || !name.is_ascii() {
        return Err(invalid(
            "ova",
            format!("entry name `{name}` does not fit a ustar header"),
        ));
    }
    if size > MAX_USTAR_ENTRY_BYTES {
        return Err(OsError::InputTooLarge {
            what: "ova entry",
            limit: MAX_USTAR_ENTRY_BYTES,
        });
    }
    let mut header = [0_u8; BLOCK];
    put(&mut header, 0, name.as_bytes());
    put(&mut header, 100, b"0000644\0");
    put(&mut header, 108, b"0000000\0");
    put(&mut header, 116, b"0000000\0");
    put(&mut header, 124, format!("{size:011o}\0").as_bytes());
    // Fixed mtime keeps archives reproducible.
    put(&mut header, 136, b"00000000000\0");
    put(&mut header, 148, b"        ");
    header[156] = b'0';
    put(&mut header, 257, b"ustar\0");
    put(&mut header, 263, b"00");
    put(&mut header, 265, b"root");
    put(&mut header, 297, b"root");
    let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    put(&mut header, 148, format!("{sum:06o}\0 ").as_bytes());
    Ok(header)
}

fn put(header: &mut [u8; BLOCK], offset: usize, bytes: &[u8]) {
    if let Some(slot) = header.get_mut(offset..offset + bytes.len()) {
        slot.copy_from_slice(bytes);
    }
}

fn parse_ustar_header(header: &[u8; BLOCK]) -> Result<(String, u64), OsError> {
    if header.get(257..263) != Some(b"ustar\0".as_slice()) {
        return Err(invalid("ova", "entry header is not POSIX ustar"));
    }
    let stored = parse_octal(header.get(148..156).unwrap_or_default())
        .ok_or_else(|| invalid("ova", "header checksum field is not octal"))?;
    let sum: u64 = header
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u64::from(b)
            }
        })
        .sum();
    if stored != sum {
        return Err(invalid("ova", "entry header checksum does not match"));
    }
    if !matches!(header[156], b'0' | 0) {
        return Err(invalid("ova", "only regular file entries are allowed"));
    }
    let raw_name = header.get(..100).unwrap_or_default();
    let end = raw_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_name.len());
    let name = std::str::from_utf8(raw_name.get(..end).unwrap_or_default())
        .map_err(|_| invalid("ova", "entry name is not UTF-8"))?
        .to_owned();
    if header.get(345..346) != Some(&[0]) {
        return Err(invalid(
            "ova",
            format!("entry `{name}` uses a ustar prefix"),
        ));
    }
    validate_file_name(&name, &[])
        .map_err(|_| invalid("ova", format!("entry `{name}` is not a plain file name")))?;
    let size = parse_octal(header.get(124..136).unwrap_or_default())
        .ok_or_else(|| invalid("ova", format!("entry `{name}` size field is not octal")))?;
    Ok((name, size))
}

fn parse_octal(field: &[u8]) -> Option<u64> {
    let text: Vec<u8> = field
        .iter()
        .copied()
        .skip_while(|&b| b == b' ')
        .take_while(|&b| b != 0 && b != b' ')
        .collect();
    let text = std::str::from_utf8(&text).ok()?;
    u64::from_str_radix(text, 8).ok()
}

fn padding(size: u64) -> usize {
    let block = u64::try_from(BLOCK).unwrap_or(512);
    usize::try_from((block - size % block) % block).unwrap_or(0)
}

fn read_entry(reader: &mut impl Read, size: u64, limit: u64) -> Result<Vec<u8>, OsError> {
    if size > limit {
        return Err(OsError::InputTooLarge {
            what: "ova entry",
            limit,
        });
    }
    let mut bytes = Vec::new();
    reader
        .take(size)
        .read_to_end(&mut bytes)
        .map_err(io_context("reading an ova entry"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != size {
        return Err(invalid("ova", "archive is truncated inside an entry"));
    }
    Ok(bytes)
}

fn skip_padding(reader: &mut impl Read, size: u64) -> Result<(), OsError> {
    let mut pad = vec![0_u8; padding(size)];
    reader
        .read_exact(&mut pad)
        .map_err(|_| invalid("ova", "archive is truncated inside entry padding"))
}

fn hash_disk_entry(reader: &mut impl Read, size: u64) -> Result<([u8; SHA256_LEN], u64), OsError> {
    let mut hasher = Sha256Hasher::new();
    let mut probe = Vec::with_capacity(VMDK_PROBE_BYTES);
    let mut remaining = size;
    let mut buf = vec![0_u8; 64 * 1024];
    while remaining > 0 {
        let want = usize::try_from(remaining.min(64 * 1024)).unwrap_or(64 * 1024);
        let chunk = buf.get_mut(..want).unwrap_or_default();
        reader
            .read_exact(chunk)
            .map_err(|_| invalid("ova", "archive is truncated inside the disk entry"))?;
        hasher.update(chunk);
        let room = VMDK_PROBE_BYTES.saturating_sub(probe.len());
        probe.extend_from_slice(chunk.get(..room.min(chunk.len())).unwrap_or_default());
        remaining -= u64::try_from(want).unwrap_or(remaining);
    }
    let capacity = parse_vmdk_header(&probe)?;
    Ok((hasher.finalize(), capacity))
}

fn parse_vmdk_header(probe: &[u8]) -> Result<u64, OsError> {
    let bad = |reason: &str| invalid("vmdk", reason.to_owned());
    if probe.get(..4) != Some(VMDK_MAGIC.as_slice()) {
        return Err(bad("missing the KDMV sparse extent magic"));
    }
    let u16_at = |at: usize| {
        probe
            .get(at..at + 2)
            .and_then(|b| b.try_into().ok())
            .map(u16::from_le_bytes)
    };
    let u32_at = |at: usize| {
        probe
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
    };
    let u64_at = |at: usize| {
        probe
            .get(at..at + 8)
            .and_then(|b| b.try_into().ok())
            .map(u64::from_le_bytes)
    };
    let truncated = || bad("sparse extent header is truncated");
    let flags = u32_at(8).ok_or_else(truncated)?;
    let capacity_sectors = u64_at(12).ok_or_else(truncated)?;
    let descriptor_offset = u64_at(28).ok_or_else(truncated)?;
    let descriptor_size = u64_at(36).ok_or_else(truncated)?;
    let compress = u16_at(77).ok_or_else(truncated)?;
    if flags & VMDK_FLAG_COMPRESSED == 0 || flags & VMDK_FLAG_MARKERS == 0 {
        return Err(bad(
            "streamOptimized disks need the compressed-grain and marker flags",
        ));
    }
    if compress != VMDK_COMPRESS_DEFLATE {
        return Err(bad("streamOptimized grains must use deflate compression"));
    }
    let start =
        usize::try_from(descriptor_offset.saturating_mul(SECTOR_BYTES)).unwrap_or(usize::MAX);
    let len = usize::try_from(descriptor_size.saturating_mul(SECTOR_BYTES)).unwrap_or(usize::MAX);
    let descriptor = probe
        .get(start..start.saturating_add(len))
        .filter(|d| !d.is_empty())
        .ok_or_else(|| bad("embedded descriptor lies outside the first 64 KiB"))?;
    let text = String::from_utf8_lossy(descriptor);
    let stream = text
        .lines()
        .any(|line| line.trim() == "createType=\"streamOptimized\"");
    if !stream {
        return Err(bad("descriptor createType is not \"streamOptimized\""));
    }
    capacity_sectors
        .checked_mul(SECTOR_BYTES)
        .filter(|&bytes| bytes > 0)
        .ok_or_else(|| bad("disk capacity is zero or overflows"))
}

fn check_manifest(manifest: &[u8], expected: &[(&str, [u8; SHA256_LEN])]) -> Result<(), OsError> {
    let text =
        std::str::from_utf8(manifest).map_err(|_| invalid("ova", "manifest is not UTF-8"))?;
    for (name, digest) in expected {
        let prefix = format!("SHA256({name})= ");
        let listed = text
            .lines()
            .find_map(|line| line.strip_prefix(prefix.as_str()))
            .ok_or_else(|| invalid("ova", format!("manifest has no SHA256 line for `{name}`")))?;
        if !listed.trim().eq_ignore_ascii_case(&hex(digest)) {
            return Err(invalid(
                "ova",
                format!("SHA256 of `{name}` does not match the manifest"),
            ));
        }
    }
    Ok(())
}

fn check_ovf(ovf: &[u8], disk_name: &str, disk_size: u64, capacity: u64) -> Result<(), OsError> {
    let text =
        std::str::from_utf8(ovf).map_err(|_| invalid("ova", "OVF descriptor is not UTF-8"))?;
    let doc = roxmltree::Document::parse(text).map_err(|err| {
        invalid(
            "ova",
            format!("OVF descriptor is not well-formed XML: {err}"),
        )
    })?;
    let root = doc.root_element();
    if root.tag_name().name() != "Envelope" || root.tag_name().namespace() != Some(OVF_NS) {
        return Err(invalid("ova", "OVF root is not an OVF 1.x Envelope"));
    }
    let file = root
        .descendants()
        .find(|n| n.has_tag_name((OVF_NS, "File")) && attr(*n, "href") == Some(disk_name))
        .ok_or_else(|| invalid("ova", format!("OVF References do not list `{disk_name}`")))?;
    if attr(file, "size").and_then(|s| s.parse::<u64>().ok()) != Some(disk_size) {
        return Err(invalid(
            "ova",
            "OVF file size does not match the disk entry",
        ));
    }
    let file_id = attr(file, "id").unwrap_or_default();
    let disk = root
        .descendants()
        .find(|n| n.has_tag_name((OVF_NS, "Disk")) && attr(*n, "fileRef") == Some(file_id))
        .ok_or_else(|| invalid("ova", "OVF DiskSection has no disk for the file reference"))?;
    if attr(disk, "format") != Some(OVF_DISK_FORMAT) {
        return Err(invalid(
            "ova",
            "OVF disk format is not streamOptimized VMDK",
        ));
    }
    if attr(disk, "capacity").and_then(|s| s.parse::<u64>().ok()) != Some(capacity) {
        return Err(invalid(
            "ova",
            "OVF disk capacity does not match the VMDK header",
        ));
    }
    if !root
        .descendants()
        .any(|n| n.has_tag_name((OVF_NS, "VirtualSystem")))
    {
        return Err(invalid("ova", "OVF has no VirtualSystem"));
    }
    Ok(())
}

fn has_extension(name: &str, ext: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(ext))
}

fn attr<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute((OVF_NS, name))
}

fn sha256_file(path: &Path) -> Result<[u8; SHA256_LEN], OsError> {
    let context = || format!("reading {}", path.display());
    let mut file = File::open(path).map_err(io_context(context()))?;
    let mut hasher = Sha256Hasher::new();
    let _ = io::copy(&mut file, &mut hasher).map_err(io_context(context()))?;
    Ok(hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn invalid(what: &'static str, reason: impl Into<String>) -> OsError {
    OsError::InvalidValue {
        what,
        reason: reason.into(),
    }
}
