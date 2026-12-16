//! The OVA packager emits a DMTF DSP0243 archive: OVF descriptor, SHA-256
//! manifest, and a streamOptimized VMDK, in that order.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::path::{Path, PathBuf};

use tempfile::{TempDir, tempdir};
use zetik_crypto::compute_sha256;
use zetik_os::{
    MIN_APPLIANCE_MEMORY_MIB, OVF_DISK_FORMAT, OsArch, OsError, OvfSpec, VmdkInfo,
    inspect_stream_optimized_vmdk, render_ova_manifest, verify_ova, write_ova,
};

const SECTOR: usize = 512;
const CAPACITY_SECTORS: u64 = 4096;

/// Builds a streamOptimized sparse extent header per the `VMware` Virtual Disk
/// Format 5.0 specification, followed by an embedded descriptor and filler.
fn vmdk_bytes(create_type: &str, flags: u32, compress: u16) -> Vec<u8> {
    let mut out = vec![0_u8; SECTOR * 4];
    out[0..4].copy_from_slice(b"KDMV");
    out[4..8].copy_from_slice(&3_u32.to_le_bytes());
    out[8..12].copy_from_slice(&flags.to_le_bytes());
    out[12..20].copy_from_slice(&CAPACITY_SECTORS.to_le_bytes());
    out[20..28].copy_from_slice(&128_u64.to_le_bytes());
    out[28..36].copy_from_slice(&1_u64.to_le_bytes());
    out[36..44].copy_from_slice(&1_u64.to_le_bytes());
    out[73..77].copy_from_slice(b"\n \r\n");
    out[77..79].copy_from_slice(&compress.to_le_bytes());
    let descriptor = format!(
        "# Disk DescriptorFile\nversion=1\nCID=1a2b3c4d\nparentCID=ffffffff\n\
         createType=\"{create_type}\"\n\n# Extent description\n\
         RDONLY {CAPACITY_SECTORS} SPARSE \"zetik.vmdk\"\n"
    );
    out[SECTOR..SECTOR + descriptor.len()].copy_from_slice(descriptor.as_bytes());
    out.extend(std::iter::repeat_n(0x5A, 3000));
    out
}

const STREAM_FLAGS: u32 = 0x0003_0001;

fn write_vmdk(dir: &TempDir, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join("zetik-os.vmdk");
    std::fs::write(&path, bytes).expect("vmdk");
    path
}

fn spec() -> OvfSpec {
    OvfSpec {
        name: "zetik-os".to_owned(),
        version: "2027.1.0".to_owned(),
        arch: OsArch::X86_64,
        cpus: 2,
        memory_mib: 1024,
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Minimal ustar reader: (name, body) per entry, checking each header checksum.
fn tar_entries(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut offset = 0;
    loop {
        let header = &archive[offset..offset + SECTOR];
        if header.iter().all(|&b| b == 0) {
            assert!(
                archive[offset + SECTOR..offset + 2 * SECTOR]
                    .iter()
                    .all(|&b| b == 0),
                "archive ends with two zero blocks"
            );
            return entries;
        }
        assert_eq!(&header[257..263], b"ustar\0", "POSIX ustar magic");
        let stored = parse_octal(&header[148..156]);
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
        assert_eq!(stored, sum, "header checksum");
        let name_end = header[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = String::from_utf8(header[..name_end].to_vec()).expect("name");
        let size = usize::try_from(parse_octal(&header[124..136])).expect("size");
        let body = archive[offset + SECTOR..offset + SECTOR + size].to_vec();
        entries.push((name, body));
        offset += SECTOR + size.div_ceil(SECTOR) * SECTOR;
    }
}

fn parse_octal(field: &[u8]) -> u64 {
    let text: String = field
        .iter()
        .take_while(|&&b| b != 0 && b != b' ')
        .map(|&b| char::from(b))
        .collect();
    u64::from_str_radix(text.trim(), 8).expect("octal field")
}

const OVF_NS: &str = "http://schemas.dmtf.org/ovf/envelope/1";

/// Parses `xml` and checks the DSP0243 envelope root.
fn assert_ovf_envelope(xml: &str) {
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
    let doc = roxmltree::Document::parse(xml).expect("well-formed XML");
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "Envelope");
    assert_eq!(root.tag_name().namespace(), Some(OVF_NS));
    let sections: Vec<&str> = root
        .children()
        .filter(roxmltree::Node::is_element)
        .map(|n| n.tag_name().name())
        .collect();
    assert_eq!(
        sections,
        [
            "References",
            "DiskSection",
            "NetworkSection",
            "VirtualSystem"
        ]
    );
}

#[test]
fn stream_optimized_vmdk_header_is_recognized() {
    let dir = tempdir().expect("tempdir");
    let bytes = vmdk_bytes("streamOptimized", STREAM_FLAGS, 1);
    let info = inspect_stream_optimized_vmdk(&write_vmdk(&dir, &bytes)).expect("inspect");
    assert_eq!(
        info,
        VmdkInfo {
            capacity_bytes: CAPACITY_SECTORS * 512,
            file_bytes: u64::try_from(bytes.len()).expect("len"),
        }
    );
}

#[test]
fn non_stream_optimized_disks_are_refused() {
    let cases = [
        (
            vmdk_bytes("monolithicSparse", STREAM_FLAGS, 1),
            "createType",
        ),
        (vmdk_bytes("streamOptimized", 0x0000_0001, 1), "compressed"),
        (vmdk_bytes("streamOptimized", STREAM_FLAGS, 0), "deflate"),
        (b"QFI\xfb not a vmdk at all".to_vec(), "KDMV"),
    ];
    for (bytes, needle) in cases {
        let dir = tempdir().expect("tempdir");
        match inspect_stream_optimized_vmdk(&write_vmdk(&dir, &bytes)) {
            Err(OsError::InvalidValue { what, reason }) => {
                assert_eq!(what, "vmdk");
                assert!(reason.contains(needle), "{needle}: {reason}");
            }
            other => panic!("{needle}: expected InvalidValue, got {other:?}"),
        }
    }
}

#[test]
fn ovf_descriptor_is_well_formed_dsp0243() {
    let info = VmdkInfo {
        capacity_bytes: 2 * 1024 * 1024 * 1024,
        file_bytes: 400 * 1024 * 1024,
    };
    let xml = spec()
        .render("zetik-os-2027.1.0-x86_64.vmdk", &info)
        .expect("render");
    assert_ovf_envelope(&xml);
    for needle in [
        "xmlns=\"http://schemas.dmtf.org/ovf/envelope/1\"",
        "<File ovf:href=\"zetik-os-2027.1.0-x86_64.vmdk\" ovf:id=\"file1\" ovf:size=\"419430400\"/>",
        "ovf:capacity=\"2147483648\"",
        &format!("ovf:format=\"{OVF_DISK_FORMAT}\""),
        "<VirtualSystem ovf:id=\"zetik-os\">",
        "<rasd:ResourceType>3</rasd:ResourceType>",
        "<rasd:VirtualQuantity>2</rasd:VirtualQuantity>",
        "<rasd:AllocationUnits>byte * 2^20</rasd:AllocationUnits>",
        "<rasd:VirtualQuantity>1024</rasd:VirtualQuantity>",
        "<rasd:HostResource>ovf:/disk/vmdisk1</rasd:HostResource>",
        "<rasd:ResourceType>10</rasd:ResourceType>",
        "vmw:key=\"firmware\" vmw:value=\"efi\"",
        "<Version>2027.1.0</Version>",
    ] {
        assert!(xml.contains(needle), "missing {needle}\n{xml}");
    }
}

#[test]
fn ovf_spec_refuses_undersized_or_unsafe_values() {
    let info = VmdkInfo {
        capacity_bytes: 1 << 30,
        file_bytes: 1 << 20,
    };
    let low_memory = OvfSpec {
        memory_mib: MIN_APPLIANCE_MEMORY_MIB - 1,
        ..spec()
    };
    assert!(matches!(
        low_memory.render("d.vmdk", &info),
        Err(OsError::InvalidValue { what: "memory", .. })
    ));
    let no_cpu = OvfSpec { cpus: 0, ..spec() };
    assert!(matches!(
        no_cpu.render("d.vmdk", &info),
        Err(OsError::InvalidValue { what: "cpus", .. })
    ));
    let markup = OvfSpec {
        version: "1.0\"><evil/>".to_owned(),
        ..spec()
    };
    assert!(markup.render("d.vmdk", &info).is_err());
    assert!(spec().render("../d.vmdk", &info).is_err());
    assert!(
        OvfSpec {
            memory_mib: MIN_APPLIANCE_MEMORY_MIB,
            ..spec()
        }
        .render("d.vmdk", &info)
        .is_ok()
    );
}

#[test]
fn manifest_lists_sha256_digests_in_ovftool_syntax() {
    let manifest = render_ova_manifest(&[
        ("zetik-os.ovf", compute_sha256(b"abc")),
        ("zetik-os.vmdk", compute_sha256(b"")),
    ]);
    assert_eq!(
        manifest,
        "SHA256(zetik-os.ovf)= ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n\
         SHA256(zetik-os.vmdk)= e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n"
    );
}

#[test]
fn ova_holds_ovf_then_manifest_then_disk_with_matching_digests() {
    let dir = tempdir().expect("tempdir");
    let vmdk_raw = vmdk_bytes("streamOptimized", STREAM_FLAGS, 1);
    let vmdk = write_vmdk(&dir, &vmdk_raw);
    let ova = dir.path().join("zetik-os.ova");
    let summary = write_ova(&ova, &spec(), &vmdk).expect("write ova");
    assert_eq!(summary.ovf_name, "zetik-os-2027.1.0-x86_64.ovf");
    assert_eq!(summary.disk_name, "zetik-os-2027.1.0-x86_64.vmdk");

    let archive = std::fs::read(&ova).expect("ova");
    assert_eq!(archive.len() % 512, 0);
    let entries = tar_entries(&archive);
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "zetik-os-2027.1.0-x86_64.ovf",
            "zetik-os-2027.1.0-x86_64.mf",
            "zetik-os-2027.1.0-x86_64.vmdk",
        ]
    );
    let (ovf, mf, disk) = (&entries[0].1, &entries[1].1, &entries[2].1);
    assert_eq!(disk, &vmdk_raw);
    let mf = String::from_utf8(mf.clone()).expect("mf utf8");
    assert!(mf.contains(&format!(
        "SHA256(zetik-os-2027.1.0-x86_64.ovf)= {}\n",
        hex(&compute_sha256(ovf))
    )));
    assert!(mf.contains(&format!(
        "SHA256(zetik-os-2027.1.0-x86_64.vmdk)= {}\n",
        hex(&compute_sha256(&vmdk_raw))
    )));
    let ovf = String::from_utf8(ovf.clone()).expect("ovf utf8");
    assert!(ovf.contains(&format!("ovf:size=\"{}\"", vmdk_raw.len())));
    assert!(ovf.contains(&format!("ovf:capacity=\"{}\"", CAPACITY_SECTORS * 512)));

    let report = verify_ova(&ova).expect("verify");
    assert_eq!(report.entries, names);
    assert_eq!(report.disk_capacity_bytes, CAPACITY_SECTORS * 512);
}

fn tamper(path: &Path, edit: impl FnOnce(&mut Vec<u8>)) {
    let mut bytes = std::fs::read(path).expect("read");
    edit(&mut bytes);
    std::fs::write(path, bytes).expect("write");
}

#[test]
fn verify_ova_rejects_a_flipped_disk_byte_and_a_broken_header() {
    let dir = tempdir().expect("tempdir");
    let vmdk = write_vmdk(&dir, &vmdk_bytes("streamOptimized", STREAM_FLAGS, 1));
    let ova = dir.path().join("zetik-os.ova");
    let _ = write_ova(&ova, &spec(), &vmdk).expect("write ova");
    let pristine = std::fs::read(&ova).expect("read");

    tamper(&ova, |bytes| {
        let last_data = bytes.len() - 1024 - 600;
        bytes[last_data] ^= 0xFF;
    });
    match verify_ova(&ova) {
        Err(OsError::InvalidValue {
            what: "ova",
            reason,
        }) => {
            assert!(reason.contains("SHA256"), "{reason}");
        }
        other => panic!("expected digest mismatch, got {other:?}"),
    }

    std::fs::write(&ova, &pristine).expect("restore");
    tamper(&ova, |bytes| bytes[0] = b'X');
    match verify_ova(&ova) {
        Err(OsError::InvalidValue {
            what: "ova",
            reason,
        }) => {
            assert!(reason.contains("checksum"), "{reason}");
        }
        other => panic!("expected checksum failure, got {other:?}"),
    }
}

#[test]
fn write_ova_refuses_a_disk_that_is_not_stream_optimized() {
    let dir = tempdir().expect("tempdir");
    let vmdk = write_vmdk(&dir, &vmdk_bytes("monolithicSparse", STREAM_FLAGS, 1));
    let ova = dir.path().join("zetik-os.ova");
    assert!(matches!(
        write_ova(&ova, &spec(), &vmdk),
        Err(OsError::InvalidValue { what: "vmdk", .. })
    ));
    assert!(!ova.exists(), "no partial archive is left behind");
}
