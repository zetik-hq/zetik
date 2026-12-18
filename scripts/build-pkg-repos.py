#!/usr/bin/env python3
"""Deterministic signed apt and yum/dnf repository generator for Zetik packages.

Builds reproducible Debian/Ubuntu (apt) and RHEL/Rocky (yum/dnf) repository
metadata directly from .deb and .rpm artifacts using Python stdlib + gpg,
without requiring host createrepo_c, dpkg-scanpackages, apt-ftparchive, or rpm.

Tier isolation (ADR-0019): allowed package names are discovered dynamically
from `packaging/<tier>/*/nfpm.yaml`. Any package not belonging to `--tier`
causes an immediate error.
"""

from __future__ import annotations

import argparse
import email.utils
import gzip
import hashlib
import io
import os
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import xml.sax.saxutils as saxutils
from dataclasses import dataclass
from pathlib import Path

DEFAULT_SOURCE_DATE_EPOCH = 1767225600

# RPM header magic and tag constants (from RPM v4 binary format specification).
RPM_LEAD_MAGIC = b"\xed\xab\xee\xdb"
RPM_HEADER_MAGIC = b"\x8e\xad\xe8\x01\x00\x00\x00\x00"

RPMTAG_NAME = 1000
RPMTAG_VERSION = 1001
RPMTAG_RELEASE = 1002
RPMTAG_EPOCH = 1003
RPMTAG_SUMMARY = 1004
RPMTAG_DESCRIPTION = 1005
RPMTAG_BUILDTIME = 1006
RPMTAG_BUILDHOST = 1007
RPMTAG_SIZE = 1009
RPMTAG_VENDOR = 1011
RPMTAG_LICENSE = 1014
RPMTAG_PACKAGER = 1015
RPMTAG_GROUP = 1016
RPMTAG_URL = 1020
RPMTAG_ARCH = 1022
RPMTAG_FILEMODES = 1030
RPMTAG_SOURCERPM = 1044
RPMTAG_ARCHIVESIZE = 1046
RPMTAG_PROVIDENAME = 1047
RPMTAG_REQUIREFLAGS = 1048
RPMTAG_REQUIRENAME = 1049
RPMTAG_REQUIREVERSION = 1050
RPMTAG_CONFLICTFLAGS = 1053
RPMTAG_CONFLICTNAME = 1054
RPMTAG_CONFLICTVERSION = 1055
RPMTAG_PROVIDEFLAGS = 1112
RPMTAG_PROVIDEVERSION = 1113
RPMTAG_DIRINDEXES = 1116
RPMTAG_BASENAMES = 1117
RPMTAG_DIRNAMES = 1118

RPM_TYPE_INT16 = 3
RPM_TYPE_INT32 = 4
RPM_TYPE_INT64 = 5
RPM_TYPE_STRING = 6
RPM_TYPE_STRING_ARRAY = 8
RPM_TYPE_I18NSTRING = 9

RPMSENSE_LESS = 0x02
RPMSENSE_GREATER = 0x04
RPMSENSE_EQUAL = 0x08


@dataclass(frozen=True)
class DebPackage:
    path: Path
    name: str
    version: str
    arch: str
    control_text: str
    size: int
    md5: str
    sha1: str
    sha256: str
    sha512: str


@dataclass(frozen=True)
class RpmDep:
    name: str
    flags: int
    version: str


@dataclass(frozen=True)
class RpmPackage:
    path: Path
    name: str
    version: str
    release: str
    epoch: str
    arch: str
    summary: str
    description: str
    packager: str
    vendor: str
    url: str
    license: str
    group: str
    buildhost: str
    sourcerpm: str
    buildtime: int
    installed_size: int
    archive_size: int
    file_size: int
    sha256: str
    header_start: int
    header_end: int
    provides: tuple[RpmDep, ...]
    requires: tuple[RpmDep, ...]
    conflicts: tuple[RpmDep, ...]
    files: tuple[tuple[str, bool], ...]  # (path, is_dir)


def _hashes(data: bytes) -> tuple[str, str, str, str]:
    return (
        hashlib.md5(data).hexdigest(),
        hashlib.sha1(data).hexdigest(),
        hashlib.sha256(data).hexdigest(),
        hashlib.sha512(data).hexdigest(),
    )


def _gzip_deterministic(data: bytes) -> bytes:
    buf = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=buf, compresslevel=9, mtime=0) as gz:
        gz.write(data)
    return buf.getvalue()


def _discover_allowed_daemons(packaging_root: Path, tier: str) -> set[str]:
    tier_dir = packaging_root / tier
    if not tier_dir.is_dir():
        raise FileNotFoundError(f"Packaging directory not found for tier '{tier}': {tier_dir}")
    daemons = {
        p.parent.name
        for p in sorted(tier_dir.glob("*/nfpm.yaml"))
        if p.is_file()
    }
    if not daemons:
        raise ValueError(f"No nfpm.yaml manifests found under {tier_dir}")
    return daemons


def _parse_deb(deb_path: Path) -> DebPackage:
    raw = deb_path.read_bytes()
    if len(raw) < 8 or raw[:8] != b"!<arch>\n":
        raise ValueError(f"Not a valid ar/.deb archive: {deb_path}")

    pos = 8
    control_payload: bytes | None = None
    while pos + 60 <= len(raw):
        hdr = raw[pos : pos + 60]
        if hdr[58:60] != b"`\n":
            raise ValueError(f"Corrupt ar header in {deb_path} at offset {pos}")
        member_name = hdr[0:16].decode("ascii", errors="replace").strip().rstrip("/")
        member_size = int(hdr[48:58].decode("ascii").strip())
        data_start = pos + 60
        data_end = data_start + member_size
        if data_end > len(raw):
            raise ValueError(f"Truncated ar member {member_name} in {deb_path}")
        if member_name.startswith("control.tar"):
            control_payload = raw[data_start:data_end]
            break
        pos = data_end + (member_size % 2)

    if control_payload is None:
        raise ValueError(f"Missing control.tar.* member in {deb_path}")

    control_text: str | None = None
    with tarfile.open(fileobj=io.BytesIO(control_payload), mode="r:*") as tf:
        for member in tf.getmembers():
            normalized = member.name.lstrip("./")
            if normalized == "control" and member.isfile():
                extracted = tf.extractfile(member)
                if extracted is not None:
                    control_text = extracted.read().decode("utf-8")
                    break

    if not control_text:
        raise ValueError(f"Missing control file inside control archive of {deb_path}")

    fields: dict[str, str] = {}
    for line in control_text.splitlines():
        if not line or line[0].isspace():
            continue
        if ":" in line:
            key, value = line.split(":", 1)
            fields[key.strip()] = value.strip()

    for required in ("Package", "Version", "Architecture"):
        if required not in fields or not fields[required]:
            raise ValueError(f"Missing required field '{required}' in {deb_path} control")

    md5, sha1, sha256, sha512 = _hashes(raw)
    return DebPackage(
        path=deb_path,
        name=fields["Package"],
        version=fields["Version"],
        arch=fields["Architecture"],
        control_text=control_text.strip(),
        size=len(raw),
        md5=md5,
        sha1=sha1,
        sha256=sha256,
        sha512=sha512,
    )


def _read_rpm_header(raw: bytes, offset: int, path: Path) -> tuple[dict[int, object], int]:
    if offset + 16 > len(raw) or raw[offset : offset + 8] != RPM_HEADER_MAGIC:
        raise ValueError(f"Invalid RPM header magic in {path} at offset {offset}")
    nindex, hsize = struct.unpack(">II", raw[offset + 8 : offset + 16])
    index_start = offset + 16
    store_start = index_start + nindex * 16
    header_end = store_start + hsize
    if header_end > len(raw):
        raise ValueError(f"Truncated RPM header in {path}")

    store = raw[store_start:header_end]
    tags: dict[int, object] = {}

    for i in range(nindex):
        entry_off = index_start + i * 16
        tag, rtype, val_off, count = struct.unpack(">IIII", raw[entry_off : entry_off + 16])
        if rtype == RPM_TYPE_INT16:
            vals = struct.unpack(f">{count}H", store[val_off : val_off + 2 * count])
            tags[tag] = vals[0] if count == 1 else list(vals)
        elif rtype == RPM_TYPE_INT32:
            vals = struct.unpack(f">{count}I", store[val_off : val_off + 4 * count])
            tags[tag] = vals[0] if count == 1 else list(vals)
        elif rtype == RPM_TYPE_INT64:
            vals = struct.unpack(f">{count}Q", store[val_off : val_off + 8 * count])
            tags[tag] = vals[0] if count == 1 else list(vals)
        elif rtype == RPM_TYPE_STRING:
            end = store.index(b"\x00", val_off)
            tags[tag] = store[val_off:end].decode("utf-8", errors="replace")
        elif rtype in (RPM_TYPE_STRING_ARRAY, RPM_TYPE_I18NSTRING):
            items: list[str] = []
            cur = val_off
            for _ in range(count):
                end = store.index(b"\x00", cur)
                items.append(store[cur:end].decode("utf-8", errors="replace"))
                cur = end + 1
            tags[tag] = items

    return tags, header_end


def _as_str(tags: dict[int, object], tag: int, default: str = "") -> str:
    val = tags.get(tag)
    if isinstance(val, str):
        return val
    if isinstance(val, list) and val:
        return str(val[0])
    return default


def _as_int(tags: dict[int, object], tag: int, default: int = 0) -> int:
    val = tags.get(tag)
    if isinstance(val, int):
        return val
    if isinstance(val, list) and val and isinstance(val[0], int):
        return val[0]
    return default


def _as_str_list(tags: dict[int, object], tag: int) -> list[str]:
    val = tags.get(tag)
    if isinstance(val, list):
        return [str(x) for x in val]
    if isinstance(val, str):
        return [val]
    return []


def _as_int_list(tags: dict[int, object], tag: int) -> list[int]:
    val = tags.get(tag)
    if isinstance(val, list):
        return [int(x) for x in val]
    if isinstance(val, int):
        return [val]
    return []


def _extract_rpm_deps(
    tags: dict[int, object], name_tag: int, flag_tag: int, ver_tag: int
) -> tuple[RpmDep, ...]:
    names = _as_str_list(tags, name_tag)
    flags = _as_int_list(tags, flag_tag)
    versions = _as_str_list(tags, ver_tag)
    deps: list[RpmDep] = []
    for idx, name in enumerate(names):
        flg = flags[idx] if idx < len(flags) else 0
        ver = versions[idx] if idx < len(versions) else ""
        deps.append(RpmDep(name=name, flags=flg, version=ver))
    return tuple(deps)


def _parse_rpm(rpm_path: Path) -> RpmPackage:
    raw = rpm_path.read_bytes()
    if len(raw) < 96 or raw[:4] != RPM_LEAD_MAGIC:
        raise ValueError(f"Not a valid RPM package: {rpm_path}")

    _, sig_end = _read_rpm_header(raw, 96, rpm_path)
    # Main header is 8-byte aligned after signature header.
    header_start = sig_end + ((8 - (sig_end % 8)) % 8)
    tags, header_end = _read_rpm_header(raw, header_start, rpm_path)

    name = _as_str(tags, RPMTAG_NAME)
    version = _as_str(tags, RPMTAG_VERSION)
    release = _as_str(tags, RPMTAG_RELEASE)
    arch = _as_str(tags, RPMTAG_ARCH)
    if not (name and version and release and arch):
        raise ValueError(f"RPM missing required NAME/VERSION/RELEASE/ARCH tags: {rpm_path}")

    epoch_val = tags.get(RPMTAG_EPOCH)
    epoch = str(epoch_val) if isinstance(epoch_val, int) else "0"

    basenames = _as_str_list(tags, RPMTAG_BASENAMES)
    dirnames = _as_str_list(tags, RPMTAG_DIRNAMES)
    dirindexes = _as_int_list(tags, RPMTAG_DIRINDEXES)
    filemodes = _as_int_list(tags, RPMTAG_FILEMODES)
    files: list[tuple[str, bool]] = []
    for idx, base in enumerate(basenames):
        dir_idx = dirindexes[idx] if idx < len(dirindexes) else 0
        parent = dirnames[dir_idx] if dir_idx < len(dirnames) else "/"
        mode = filemodes[idx] if idx < len(filemodes) else 0
        is_dir = stat.S_ISDIR(mode)
        files.append((f"{parent}{base}", is_dir))

    return RpmPackage(
        path=rpm_path,
        name=name,
        version=version,
        release=release,
        epoch=epoch,
        arch=arch,
        summary=_as_str(tags, RPMTAG_SUMMARY),
        description=_as_str(tags, RPMTAG_DESCRIPTION),
        packager=_as_str(tags, RPMTAG_PACKAGER),
        vendor=_as_str(tags, RPMTAG_VENDOR),
        url=_as_str(tags, RPMTAG_URL),
        license=_as_str(tags, RPMTAG_LICENSE),
        group=_as_str(tags, RPMTAG_GROUP, "Unspecified"),
        buildhost=_as_str(tags, RPMTAG_BUILDHOST, "localhost"),
        sourcerpm=_as_str(tags, RPMTAG_SOURCERPM, f"{name}-{version}-{release}.src.rpm"),
        buildtime=_as_int(tags, RPMTAG_BUILDTIME, DEFAULT_SOURCE_DATE_EPOCH),
        installed_size=_as_int(tags, RPMTAG_SIZE, 0),
        archive_size=_as_int(tags, RPMTAG_ARCHIVESIZE, 0),
        file_size=len(raw),
        sha256=hashlib.sha256(raw).hexdigest(),
        header_start=header_start,
        header_end=header_end,
        provides=_extract_rpm_deps(
            tags, RPMTAG_PROVIDENAME, RPMTAG_PROVIDEFLAGS, RPMTAG_PROVIDEVERSION
        ),
        requires=_extract_rpm_deps(
            tags, RPMTAG_REQUIRENAME, RPMTAG_REQUIREFLAGS, RPMTAG_REQUIREVERSION
        ),
        conflicts=_extract_rpm_deps(
            tags, RPMTAG_CONFLICTNAME, RPMTAG_CONFLICTFLAGS, RPMTAG_CONFLICTVERSION
        ),
        files=tuple(files),
    )


def _xml_escape(text: str) -> str:
    return saxutils.escape(text, {'"': "&quot;", "'": "&apos;"})


def _rpm_flag_str(flags: int) -> str | None:
    masked = flags & (RPMSENSE_LESS | RPMSENSE_GREATER | RPMSENSE_EQUAL)
    mapping = {
        RPMSENSE_EQUAL: "EQ",
        RPMSENSE_LESS: "LT",
        RPMSENSE_GREATER: "GT",
        RPMSENSE_LESS | RPMSENSE_EQUAL: "LE",
        RPMSENSE_GREATER | RPMSENSE_EQUAL: "GE",
    }
    return mapping.get(masked)


def _format_rpm_entry(dep: RpmDep) -> str:
    attrs = [f'name="{_xml_escape(dep.name)}"']
    flag_str = _rpm_flag_str(dep.flags)
    if flag_str and dep.version:
        attrs.append(f'flags="{flag_str}"')
        ver_str = dep.version
        epoch = "0"
        if ":" in ver_str:
            epoch, ver_str = ver_str.split(":", 1)
        rel: str | None = None
        if "-" in ver_str:
            ver_str, rel = ver_str.rsplit("-", 1)
        attrs.append(f'epoch="{_xml_escape(epoch)}"')
        attrs.append(f'ver="{_xml_escape(ver_str)}"')
        if rel is not None:
            attrs.append(f'rel="{_xml_escape(rel)}"')
    return f'        <rpm:entry {" ".join(attrs)}/>'


def _build_rpm_xml_sets(
    pkgs: list[RpmPackage], source_date_epoch: int
) -> tuple[bytes, bytes, bytes]:
    primary_lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        f'<metadata xmlns="http://linux.duke.edu/metadata/common" '
        f'xmlns:rpm="http://linux.duke.edu/metadata/rpm" packages="{len(pkgs)}">',
    ]
    filelists_lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        f'<filelists xmlns="http://linux.duke.edu/metadata/filelists" packages="{len(pkgs)}">',
    ]
    other_lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        f'<otherdata xmlns="http://linux.duke.edu/metadata/other" packages="{len(pkgs)}">',
    ]

    for pkg in pkgs:
        href = f"packages/{pkg.path.name}"
        primary_lines.extend(
            [
                '  <package type="rpm">',
                f"    <name>{_xml_escape(pkg.name)}</name>",
                f"    <arch>{_xml_escape(pkg.arch)}</arch>",
                f'    <version epoch="{_xml_escape(pkg.epoch)}" ver="{_xml_escape(pkg.version)}" rel="{_xml_escape(pkg.release)}"/>',
                f'    <checksum type="sha256" pkgid="YES">{pkg.sha256}</checksum>',
                f"    <summary>{_xml_escape(pkg.summary)}</summary>",
                f"    <description>{_xml_escape(pkg.description)}</description>",
                f"    <packager>{_xml_escape(pkg.packager)}</packager>",
                f"    <url>{_xml_escape(pkg.url)}</url>",
                f'    <time file="{source_date_epoch}" build="{pkg.buildtime}"/>',
                f'    <size package="{pkg.file_size}" installed="{pkg.installed_size}" archive="{pkg.archive_size}"/>',
                f'    <location href="{_xml_escape(href)}"/>',
                "    <format>",
                f"      <rpm:license>{_xml_escape(pkg.license)}</rpm:license>",
                f"      <rpm:vendor>{_xml_escape(pkg.vendor)}</rpm:vendor>",
                f"      <rpm:group>{_xml_escape(pkg.group)}</rpm:group>",
                f"      <rpm:buildhost>{_xml_escape(pkg.buildhost)}</rpm:buildhost>",
                f"      <rpm:sourcerpm>{_xml_escape(pkg.sourcerpm)}</rpm:sourcerpm>",
                f'      <rpm:header-range start="{pkg.header_start}" end="{pkg.header_end}"/>',
            ]
        )
        if pkg.provides:
            primary_lines.append("      <rpm:provides>")
            for dep in pkg.provides:
                primary_lines.append(_format_rpm_entry(dep))
            primary_lines.append("      </rpm:provides>")
        if pkg.requires:
            primary_lines.append("      <rpm:requires>")
            for dep in pkg.requires:
                primary_lines.append(_format_rpm_entry(dep))
            primary_lines.append("      </rpm:requires>")
        if pkg.conflicts:
            primary_lines.append("      <rpm:conflicts>")
            for dep in pkg.conflicts:
                primary_lines.append(_format_rpm_entry(dep))
            primary_lines.append("      </rpm:conflicts>")
        for fpath, is_dir in pkg.files:
            if fpath.startswith(("/etc/", "/usr/bin/", "/usr/sbin/")):
                if is_dir:
                    primary_lines.append(f'      <file type="dir">{_xml_escape(fpath)}</file>')
                else:
                    primary_lines.append(f"      <file>{_xml_escape(fpath)}</file>")
        primary_lines.extend(["    </format>", "  </package>"])

        filelists_lines.extend(
            [
                f'  <package pkgid="{pkg.sha256}" name="{_xml_escape(pkg.name)}" arch="{_xml_escape(pkg.arch)}">',
                f'    <version epoch="{_xml_escape(pkg.epoch)}" ver="{_xml_escape(pkg.version)}" rel="{_xml_escape(pkg.release)}"/>',
            ]
        )
        for fpath, is_dir in pkg.files:
            if is_dir:
                filelists_lines.append(f'    <file type="dir">{_xml_escape(fpath)}</file>')
            else:
                filelists_lines.append(f"    <file>{_xml_escape(fpath)}</file>")
        filelists_lines.append("  </package>")

        other_lines.extend(
            [
                f'  <package pkgid="{pkg.sha256}" name="{_xml_escape(pkg.name)}" arch="{_xml_escape(pkg.arch)}">',
                f'    <version epoch="{_xml_escape(pkg.epoch)}" ver="{_xml_escape(pkg.version)}" rel="{_xml_escape(pkg.release)}"/>',
                "  </package>",
            ]
        )

    primary_lines.append("</metadata>\n")
    filelists_lines.append("</filelists>\n")
    other_lines.append("</otherdata>\n")

    return (
        "\n".join(primary_lines).encode("utf-8"),
        "\n".join(filelists_lines).encode("utf-8"),
        "\n".join(other_lines).encode("utf-8"),
    )


class GpgSigner:
    def __init__(
        self,
        *,
        homedir: Path | None,
        private_key_file: Path | None,
        key_id: str | None,
        passphrase_file: Path | None,
        source_date_epoch: int,
    ) -> None:
        self._tmp_dir: tempfile.TemporaryDirectory[str] | None = None
        if homedir is not None and private_key_file is not None:
            raise ValueError("Specify either --gpg-homedir or --gpg-private-key-file, not both")
        if homedir is None and private_key_file is None:
            raise ValueError("One of --gpg-homedir or --gpg-private-key-file is required")

        try:
            if private_key_file is not None:
                self._tmp_dir = tempfile.TemporaryDirectory(prefix="zetik-gpg-home-")
                self.homedir = Path(self._tmp_dir.name)
                self.homedir.chmod(0o700)
                res = subprocess.run(
                    [
                        "gpg",
                        "--homedir",
                        str(self.homedir),
                        "--batch",
                        "--import",
                        str(private_key_file),
                    ],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if res.returncode != 0:
                    raise RuntimeError(f"Failed to import GPG private key:\n{res.stderr}")
            else:
                assert homedir is not None
                self.homedir = homedir

            self.passphrase_file = passphrase_file
            self.key_id, key_created = self._resolve_secret_key(key_id)
            self.sign_epoch = max(source_date_epoch, key_created)
        except BaseException:
            self.close()
            raise

    def close(self) -> None:
        if self._tmp_dir is not None:
            self._tmp_dir.cleanup()
            self._tmp_dir = None

    def _resolve_secret_key(self, requested_key_id: str | None) -> tuple[str, int]:
        cmd = [
            "gpg",
            "--homedir",
            str(self.homedir),
            "--batch",
            "--with-colons",
            "--list-secret-keys",
        ]
        if requested_key_id:
            cmd.append(requested_key_id)
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            raise RuntimeError(f"Failed to list GPG secret keys:\n{res.stderr}")

        created = 0
        fpr: str | None = None
        for line in res.stdout.splitlines():
            parts = line.split(":")
            if parts[0] == "sec" and len(parts) > 5 and parts[5].isdigit():
                created = int(parts[5])
            elif parts[0] == "fpr" and len(parts) > 9 and fpr is None:
                fpr = parts[9]
                break

        if not fpr:
            raise RuntimeError("No usable GPG secret key found for repository signing")
        return fpr, created

    def _base_cmd(self) -> list[str]:
        cmd = [
            "gpg",
            "--homedir",
            str(self.homedir),
            "--batch",
            "--yes",
            "--no-tty",
            "--digest-algo",
            "SHA256",
            "--faked-system-time",
            f"{self.sign_epoch}!",
            "--local-user",
            self.key_id,
        ]
        if self.passphrase_file is not None:
            cmd.extend(
                [
                    "--pinentry-mode",
                    "loopback",
                    "--passphrase-file",
                    str(self.passphrase_file),
                ]
            )
        return cmd

    def export_public_key_armored(self, dst: Path) -> None:
        res = subprocess.run(
            [
                "gpg",
                "--homedir",
                str(self.homedir),
                "--batch",
                "--yes",
                "--armor",
                "--export",
                self.key_id,
            ],
            capture_output=True,
            check=False,
        )
        if res.returncode != 0 or not res.stdout:
            raise RuntimeError(f"Failed to export GPG public key:\n{res.stderr.decode('utf-8', 'replace')}")
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(res.stdout)

    def detach_sign_armored(self, src: Path, dst: Path) -> None:
        cmd = [*self._base_cmd(), "--armor", "--detach-sign", "--output", str(dst), str(src)]
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            raise RuntimeError(f"gpg --detach-sign failed for {src}:\n{res.stderr}")

    def clearsign(self, src: Path, dst: Path) -> None:
        cmd = [*self._base_cmd(), "--clearsign", "--output", str(dst), str(src)]
        res = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if res.returncode != 0:
            raise RuntimeError(f"gpg --clearsign failed for {src}:\n{res.stderr}")


def _build_apt_repo(
    debs: list[DebPackage],
    output_dir: Path,
    *,
    suite: str,
    component: str,
    origin: str,
    label: str,
    description: str,
    source_date_epoch: int,
    signer: GpgSigner,
) -> None:
    apt_root = output_dir / "apt"
    by_arch: dict[str, list[DebPackage]] = {}
    for deb in debs:
        by_arch.setdefault(deb.arch, []).append(deb)

    arches = sorted(by_arch.keys())
    if not arches:
        raise ValueError("No .deb packages found to index for apt repository")

    dist_dir = apt_root / "dists" / suite
    index_entries: list[tuple[str, bytes]] = []

    for arch in arches:
        pkgs = sorted(
            by_arch[arch],
            key=lambda p: (p.name, p.version, p.arch, p.path.name),
        )
        stanzas: list[str] = []
        for pkg in pkgs:
            first = pkg.name[0].lower()
            rel_pool = f"pool/{component}/{first}/{pkg.name}/{pkg.path.name}"
            dst_deb = apt_root / rel_pool
            dst_deb.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(pkg.path, dst_deb)
            os.chmod(dst_deb, 0o644)

            stanza = (
                f"{pkg.control_text}\n"
                f"Filename: {rel_pool}\n"
                f"Size: {pkg.size}\n"
                f"MD5sum: {pkg.md5}\n"
                f"SHA1: {pkg.sha1}\n"
                f"SHA256: {pkg.sha256}\n"
                f"SHA512: {pkg.sha512}\n"
            )
            stanzas.append(stanza)

        packages_bytes = ("\n".join(stanzas) + "\n").encode("utf-8")
        packages_gz_bytes = _gzip_deterministic(packages_bytes)

        bin_dir = dist_dir / component / f"binary-{arch}"
        bin_dir.mkdir(parents=True, exist_ok=True)
        (bin_dir / "Packages").write_bytes(packages_bytes)
        (bin_dir / "Packages.gz").write_bytes(packages_gz_bytes)

        index_entries.append((f"{component}/binary-{arch}/Packages", packages_bytes))
        index_entries.append((f"{component}/binary-{arch}/Packages.gz", packages_gz_bytes))

    index_entries.sort(key=lambda item: item[0])
    rfc2822_date = email.utils.formatdate(source_date_epoch, usegmt=True)
    # apt expects UTC rather than GMT in Date header (both are valid; UTC is canonical).
    if rfc2822_date.endswith("GMT"):
        rfc2822_date = rfc2822_date[:-3] + "UTC"

    release_lines = [
        f"Origin: {origin}",
        f"Label: {label}",
        f"Suite: {suite}",
        f"Codename: {suite}",
        f"Date: {rfc2822_date}",
        f"Architectures: {' '.join(arches)}",
        f"Components: {component}",
        f"Description: {description}",
        "MD5Sum:",
    ]
    for rel_path, content in index_entries:
        release_lines.append(
            f" {hashlib.md5(content).hexdigest()} {len(content):16d} {rel_path}"
        )
    release_lines.append("SHA256:")
    for rel_path, content in index_entries:
        release_lines.append(
            f" {hashlib.sha256(content).hexdigest()} {len(content):16d} {rel_path}"
        )
    release_lines.append("SHA512:")
    for rel_path, content in index_entries:
        release_lines.append(
            f" {hashlib.sha512(content).hexdigest()} {len(content):16d} {rel_path}"
        )

    release_path = dist_dir / "Release"
    release_path.write_text("\n".join(release_lines) + "\n", encoding="utf-8", newline="\n")
    signer.detach_sign_armored(release_path, dist_dir / "Release.gpg")
    signer.clearsign(release_path, dist_dir / "InRelease")


def _build_rpm_repo(
    rpms: list[RpmPackage],
    output_dir: Path,
    *,
    source_date_epoch: int,
    signer: GpgSigner,
) -> None:
    rpm_root = output_dir / "rpm"
    by_arch: dict[str, list[RpmPackage]] = {}
    for rpm in rpms:
        by_arch.setdefault(rpm.arch, []).append(rpm)

    arches = sorted(by_arch.keys())
    if not arches:
        raise ValueError("No .rpm packages found to index for yum/dnf repository")

    for arch in arches:
        pkgs = sorted(
            by_arch[arch],
            key=lambda p: (p.name, p.version, p.release, p.arch, p.path.name),
        )
        arch_dir = rpm_root / arch
        pkg_dir = arch_dir / "packages"
        repodata_dir = arch_dir / "repodata"
        pkg_dir.mkdir(parents=True, exist_ok=True)
        repodata_dir.mkdir(parents=True, exist_ok=True)

        for pkg in pkgs:
            dst = pkg_dir / pkg.path.name
            shutil.copyfile(pkg.path, dst)
            os.chmod(dst, 0o644)

        primary_xml, filelists_xml, other_xml = _build_rpm_xml_sets(pkgs, source_date_epoch)
        repomd_lines = [
            '<?xml version="1.0" encoding="UTF-8"?>',
            '<repomd xmlns="http://linux.duke.edu/metadata/repo" '
            'xmlns:rpm="http://linux.duke.edu/metadata/rpm">',
            f"  <revision>{source_date_epoch}</revision>",
        ]

        for dtype, raw_xml in (
            ("primary", primary_xml),
            ("filelists", filelists_xml),
            ("other", other_xml),
        ):
            gz_bytes = _gzip_deterministic(raw_xml)
            gz_sha256 = hashlib.sha256(gz_bytes).hexdigest()
            open_sha256 = hashlib.sha256(raw_xml).hexdigest()
            fname = f"{gz_sha256}-{dtype}.xml.gz"
            (repodata_dir / fname).write_bytes(gz_bytes)
            repomd_lines.extend(
                [
                    f'  <data type="{dtype}">',
                    f'    <checksum type="sha256">{gz_sha256}</checksum>',
                    f'    <open-checksum type="sha256">{open_sha256}</open-checksum>',
                    f'    <location href="repodata/{fname}"/>',
                    f"    <timestamp>{source_date_epoch}</timestamp>",
                    f"    <size>{len(gz_bytes)}</size>",
                    f"    <open-size>{len(raw_xml)}</open-size>",
                    "  </data>",
                ]
            )

        repomd_lines.append("</repomd>\n")
        repomd_path = repodata_dir / "repomd.xml"
        repomd_path.write_text("\n".join(repomd_lines), encoding="utf-8", newline="\n")
        signer.detach_sign_armored(repomd_path, repodata_dir / "repomd.xml.asc")


def _write_offline_readme(
    output_dir: Path, *, tier: str, suite: str, component: str, repo_url: str | None
) -> None:
    repo_slug = f"zetik-{tier}"
    lines = [
        f"Zetik ({tier}) Signed APT and YUM/DNF Package Repository",
        "=" * 58,
        "",
        "Offline / Air-Gap Installation (extract tarball to /opt/zetik-repo):",
        "",
        "Debian / Ubuntu (apt):",
        f"  install -d -m 0755 /etc/apt/keyrings",
        f"  cp /opt/zetik-repo/gpg.asc /etc/apt/keyrings/{repo_slug}.asc",
        f"  printf 'deb [signed-by=/etc/apt/keyrings/{repo_slug}.asc] file:///opt/zetik-repo/apt {suite} {component}\\n' \\",
        f"    > /etc/apt/sources.list.d/{repo_slug}.list",
        "  apt-get update",
        "",
        "RHEL / Rocky Linux / AlmaLinux (dnf / microdnf):",
        f"  cat > /etc/yum.repos.d/{repo_slug}.repo <<'EOF'",
        f"  [{repo_slug}]",
        f"  name=Zetik {tier.capitalize()} Offline Repository",
        "  baseurl=file:///opt/zetik-repo/rpm/$basearch",
        "  enabled=1",
        "  gpgcheck=0",
        "  repo_gpgcheck=1",
        "  gpgkey=file:///opt/zetik-repo/gpg.asc",
        "  EOF",
        "  dnf makecache",
    ]
    if repo_url:
        lines.extend(
            [
                "",
                f"Online Repository Base URL: {repo_url}",
            ]
        )
    (output_dir / "README-OFFLINE-REPO.txt").write_text(
        "\n".join(lines) + "\n", encoding="utf-8", newline="\n"
    )


def _write_sha256sums(output_dir: Path) -> None:
    lines: list[str] = []
    for path in sorted(p for p in output_dir.rglob("*") if p.is_file()):
        rel = path.relative_to(output_dir).as_posix()
        if rel == "SHA256SUMS":
            continue
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {rel}")
    (output_dir / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def _write_deterministic_tarball(
    source_dir: Path, tarball_path: Path, *, prefix: str, source_date_epoch: int
) -> None:
    tarball_path.parent.mkdir(parents=True, exist_ok=True)
    with tarball_path.open("wb") as raw_fh:
        with gzip.GzipFile(
            filename="", mode="wb", fileobj=raw_fh, compresslevel=9, mtime=0
        ) as gz_fh:
            with tarfile.open(fileobj=gz_fh, mode="w", format=tarfile.GNU_FORMAT) as tf:
                for path in sorted(source_dir.rglob("*")):
                    rel = path.relative_to(source_dir).as_posix()
                    arcname = f"{prefix}/{rel}"
                    info = tarfile.TarInfo(name=arcname)
                    info.uid = 0
                    info.gid = 0
                    info.uname = "root"
                    info.gname = "root"
                    info.mtime = source_date_epoch
                    if path.is_dir():
                        info.type = tarfile.DIRTYPE
                        info.mode = 0o755
                        tf.addfile(info)
                    elif path.is_file():
                        data = path.read_bytes()
                        info.type = tarfile.REGTYPE
                        info.mode = 0o755 if (path.stat().st_mode & stat.S_IXUSR) else 0o644
                        info.size = len(data)
                        tf.addfile(info, io.BytesIO(data))


def build_repos(args: argparse.Namespace) -> None:
    repo_root = Path(__file__).resolve().parents[1]
    packaging_root = (
        args.packaging_root.resolve() if args.packaging_root else (repo_root / "packaging")
    )
    allowed_daemons = _discover_allowed_daemons(packaging_root, args.tier)

    input_dir = args.input_dir.resolve()
    if not input_dir.is_dir():
        raise FileNotFoundError(f"Input package directory not found: {input_dir}")

    deb_paths = sorted(input_dir.rglob("*.deb"))
    rpm_paths = sorted(input_dir.rglob("*.rpm"))
    if not deb_paths:
        raise ValueError(f"No .deb files found under {input_dir}")
    if not rpm_paths:
        raise ValueError(f"No .rpm files found under {input_dir}")

    debs = [_parse_deb(p) for p in deb_paths]
    rpms = [_parse_rpm(p) for p in rpm_paths]

    # Strict tier isolation: reject any package outside packaging/<tier>/*/nfpm.yaml.
    for deb in debs:
        if deb.name not in allowed_daemons:
            raise ValueError(
                f"Package '{deb.name}' ({deb.path.name}) is not permitted in tier '{args.tier}' "
                f"(allowed: {', '.join(sorted(allowed_daemons))})"
            )
    for rpm in rpms:
        if rpm.name not in allowed_daemons:
            raise ValueError(
                f"Package '{rpm.name}' ({rpm.path.name}) is not permitted in tier '{args.tier}' "
                f"(allowed: {', '.join(sorted(allowed_daemons))})"
            )

    output_dir = args.output_dir.resolve()
    if output_dir.exists():
        shutil.rmtree(output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)

    origin = args.origin or f"Zetik {args.tier.capitalize()}"
    label = args.label or f"Zetik {args.tier.capitalize()}"
    description = f"Zetik {args.tier.capitalize()} signed package repository"

    signer = GpgSigner(
        homedir=args.gpg_homedir.resolve() if args.gpg_homedir else None,
        private_key_file=args.gpg_private_key_file.resolve() if args.gpg_private_key_file else None,
        key_id=args.gpg_key_id,
        passphrase_file=args.gpg_passphrase_file.resolve() if args.gpg_passphrase_file else None,
        source_date_epoch=args.source_date_epoch,
    )
    try:
        signer.export_public_key_armored(output_dir / "gpg.asc")
        _build_apt_repo(
            debs,
            output_dir,
            suite=args.suite,
            component=args.component,
            origin=origin,
            label=label,
            description=description,
            source_date_epoch=args.source_date_epoch,
            signer=signer,
        )
        _build_rpm_repo(
            rpms,
            output_dir,
            source_date_epoch=args.source_date_epoch,
            signer=signer,
        )
    finally:
        signer.close()

    _write_offline_readme(
        output_dir,
        tier=args.tier,
        suite=args.suite,
        component=args.component,
        repo_url=args.repo_url,
    )
    _write_sha256sums(output_dir)

    if args.offline_tarball:
        _write_deterministic_tarball(
            output_dir,
            args.offline_tarball.resolve(),
            prefix=f"zetik-{args.tier}-repo",
            source_date_epoch=args.source_date_epoch,
        )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build deterministic GPG-signed apt and yum/dnf repositories for Zetik packages."
    )
    parser.add_argument(
        "--tier",
        required=True,
        choices=("community", "enterprise"),
        help="Package tier (used to enforce packaging/<tier> isolation)",
    )
    parser.add_argument(
        "--input-dir",
        type=Path,
        required=True,
        help="Directory containing .deb and .rpm packages to index",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        required=True,
        help="Target directory for the generated signed apt/ and rpm/ repositories",
    )
    parser.add_argument(
        "--packaging-root",
        type=Path,
        default=None,
        help="Path to packaging/ directory (default: <repo_root>/packaging)",
    )
    parser.add_argument("--suite", default="stable", help="APT suite/codename (default: stable)")
    parser.add_argument("--component", default="main", help="APT component (default: main)")
    parser.add_argument("--origin", default="", help="APT Release Origin field")
    parser.add_argument("--label", default="", help="APT Release Label field")
    parser.add_argument(
        "--repo-url",
        default="",
        help="Optional public/private repository base URL recorded in README-OFFLINE-REPO.txt",
    )
    parser.add_argument(
        "--gpg-homedir",
        type=Path,
        default=None,
        help="Existing GNUPGHOME directory containing the signing key",
    )
    parser.add_argument(
        "--gpg-private-key-file",
        type=Path,
        default=None,
        help="Path to ASCII-armored or binary GPG private key to import into an ephemeral GNUPGHOME",
    )
    parser.add_argument(
        "--gpg-key-id",
        default=None,
        help="GPG key ID or fingerprint to sign with (default: first secret key)",
    )
    parser.add_argument(
        "--gpg-passphrase-file",
        type=Path,
        default=None,
        help="Optional file containing GPG key passphrase for loopback pinentry",
    )
    parser.add_argument(
        "--offline-tarball",
        type=Path,
        default=None,
        help="Optional output path for a deterministic .tar.gz offline repository bundle",
    )
    parser.add_argument(
        "--source-date-epoch",
        type=int,
        default=int(os.environ.get("SOURCE_DATE_EPOCH", str(DEFAULT_SOURCE_DATE_EPOCH))),
        help="Unix timestamp for deterministic metadata and GPG signatures",
    )
    args = parser.parse_args(argv)

    try:
        build_repos(args)
    except Exception as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    print(f"Built signed {args.tier} apt/yum repository in {args.output_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
