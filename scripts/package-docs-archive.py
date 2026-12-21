#!/usr/bin/env python3
"""Deterministic packager for the Zetik offline documentation archive.

Produces a byte-for-byte reproducible `zetik-docs-<version>.tar.gz` containing
English and French static HTML pages, offline Pagefind search assets, and local
self-hosted fonts, while excluding Cloudflare header metadata, sourcemaps, and
test artifacts. Uses sorted POSIX member paths, normalized tar metadata
(`uid=0`, `gid=0`, `mode=0644`, fixed `mtime`), and a deterministic gzip header
(`mtime=0`, empty filename) so repeated builds yield identical SHA-512 digests.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
import re
import sys
import tarfile
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DOCS_DIST = REPO_ROOT / "apps" / "docs" / "dist"
DEFAULT_DOCS_PKG = REPO_ROOT / "apps" / "docs" / "package.json"

DETERMINISTIC_TAR_MTIME = 1767225600  # 2026-01-01T00:00:00Z
ARCHIVE_PREFIX = "zetik-docs-"
ARCHIVE_EXT = ".tar.gz"

MAX_VERSION_FILE_BYTES = 64 * 1024
MAX_DOCS_FILE_BYTES = 16 * 1024 * 1024
MAX_DOCS_TOTAL_BYTES = 256 * 1024 * 1024
MAX_DOCS_FILE_COUNT = 20_000

# Matches the strict tag/version contract accepted by /releases/:tag/:file.
SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$"
)

EXCLUDED_FILENAMES: frozenset[str] = frozenset(
    {
        "_headers",
        "_redirects",
        "_routes.json",
        ".DS_Store",
    }
)

EXCLUDED_DIR_NAMES: frozenset[str] = frozenset(
    {
        ".astro",
        "__pycache__",
        ".pytest_cache",
        "__tests__",
        "node_modules",
        "playwright-report",
        "test-results",
    }
)

TEST_ARTIFACT_RE = re.compile(r"\.(?:test|spec)\.[A-Za-z0-9]+$")

REQUIRED_FILES: tuple[str, ...] = (
    "index.html",
    "fr/index.html",
    "pagefind/pagefind-entry.json",
    "pagefind/pagefind.js",
    "pagefind/pagefind-worker.js",
)

FONT_EXTENSIONS: frozenset[str] = frozenset({".woff2", ".woff"})


def _read_bounded(path: Path, limit: int, label: str) -> bytes:
    """Read a regular non-symlink file enforcing an explicit byte cap."""
    if path.is_symlink():
        raise ValueError(f"Refusing symlink for {label}: {path}")
    size = path.stat().st_size
    if size > limit:
        raise ValueError(f"{label} exceeds {limit} byte cap ({size} bytes): {path}")
    with path.open("rb") as fh:
        data = fh.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{label} exceeded {limit} byte cap while reading: {path}")
    return data


def read_docs_version(pkg_path: Path = DEFAULT_DOCS_PKG) -> str:
    """Read and validate the SemVer version from `apps/docs/package.json`."""
    raw = _read_bounded(pkg_path, MAX_VERSION_FILE_BYTES, "docs package.json")
    parsed = json.loads(raw.decode("utf-8"))
    version = parsed.get("version")
    if not isinstance(version, str) or not SEMVER_RE.match(version):
        raise ValueError(f"Invalid SemVer version {version!r} in {pkg_path}")
    return version


def _is_excluded(rel: Path) -> bool:
    parts = rel.parts
    if any(part in EXCLUDED_DIR_NAMES for part in parts[:-1]):
        return True
    name = parts[-1]
    if name in EXCLUDED_FILENAMES:
        return True
    if name.endswith(".map"):
        return True
    if TEST_ARTIFACT_RE.search(name):
        return True
    return False


def collect_docs_files(dist_dir: Path) -> list[Path]:
    """Return sorted relative file paths to include from a built docs `dist/` tree."""
    if not dist_dir.is_dir():
        raise FileNotFoundError(f"Docs dist directory not found: {dist_dir}")
    resolved_root = dist_dir.resolve()
    files: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(resolved_root, followlinks=False):
        dirnames[:] = sorted(dirnames)
        base = Path(dirpath)
        for dname in list(dirnames):
            full_dir = base / dname
            if full_dir.is_symlink():
                raise ValueError(f"Refusing symlink directory inside docs dist: {full_dir}")
        for fname in sorted(filenames):
            full_path = base / fname
            if full_path.is_symlink():
                raise ValueError(f"Refusing symlink file inside docs dist: {full_path}")
            if not full_path.is_file():
                continue
            rel = full_path.relative_to(resolved_root)
            if _is_excluded(rel):
                continue
            full_path.resolve().relative_to(resolved_root)
            files.append(rel)
            if len(files) > MAX_DOCS_FILE_COUNT:
                raise ValueError(f"Docs dist exceeds {MAX_DOCS_FILE_COUNT} file cap")
    files.sort(key=lambda p: p.as_posix())
    return files


def _validate_required_assets(files: list[Path]) -> None:
    rel_set = {p.as_posix() for p in files}
    missing = [req for req in REQUIRED_FILES if req not in rel_set]
    if missing:
        raise ValueError(f"Docs dist missing required offline asset(s): {', '.join(missing)}")
    if not any(p.suffix.lower() in FONT_EXTENSIONS for p in files):
        raise ValueError("Docs dist missing local self-hosted font files (.woff2/.woff)")


def package_docs_archive(
    dist_dir: Path,
    output_dir: Path,
    *,
    version: str | None = None,
    sha512_out: Path | None = None,
) -> tuple[Path, str]:
    """Build deterministic `zetik-docs-<version>.tar.gz` and return `(path, sha512_hex)`."""
    resolved_version = version if version is not None else read_docs_version()
    if not SEMVER_RE.match(resolved_version):
        raise ValueError(f"Invalid SemVer version: {resolved_version!r}")

    resolved_dist = dist_dir.resolve()
    resolved_output = output_dir.resolve()
    if resolved_output == resolved_dist or resolved_dist in resolved_output.parents:
        raise ValueError(
            f"Refusing to write docs archive inside static dist directory: {resolved_output}"
        )

    files = collect_docs_files(resolved_dist)
    _validate_required_assets(files)

    archive_root = f"{ARCHIVE_PREFIX}{resolved_version}"
    archive_name = f"{archive_root}{ARCHIVE_EXT}"
    resolved_output.mkdir(parents=True, exist_ok=True)
    archive_path = resolved_output / archive_name

    total_bytes = 0
    fd, tmp_name = tempfile.mkstemp(prefix=f".{archive_name}.", suffix=".tmp", dir=resolved_output)
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as raw_out:
            with gzip.GzipFile(
                filename="",
                mode="wb",
                fileobj=raw_out,
                compresslevel=9,
                mtime=0,
            ) as gz:
                with tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tf:
                    for rel in files:
                        src = resolved_dist / rel
                        data = _read_bounded(src, MAX_DOCS_FILE_BYTES, str(rel))
                        total_bytes += len(data)
                        if total_bytes > MAX_DOCS_TOTAL_BYTES:
                            raise ValueError(
                                f"Docs archive payload exceeds {MAX_DOCS_TOTAL_BYTES} byte cap"
                            )
                        info = tarfile.TarInfo(name=f"{archive_root}/{rel.as_posix()}")
                        info.type = tarfile.REGTYPE
                        info.size = len(data)
                        info.mtime = DETERMINISTIC_TAR_MTIME
                        info.uid = 0
                        info.gid = 0
                        info.uname = ""
                        info.gname = ""
                        info.mode = 0o644
                        tf.addfile(info, io.BytesIO(data))
        os.chmod(tmp_path, 0o644)
        os.replace(tmp_path, archive_path)
    except BaseException:
        if tmp_path.exists():
            tmp_path.unlink()
        raise

    hasher = hashlib.sha512()
    with archive_path.open("rb") as fh:
        while True:
            chunk = fh.read(64 * 1024)
            if not chunk:
                break
            hasher.update(chunk)
    digest = hasher.hexdigest()

    if sha512_out is not None:
        resolved_sha = sha512_out.resolve()
        if resolved_sha == resolved_dist or resolved_dist in resolved_sha.parents:
            raise ValueError(
                f"Refusing to write SHA-512 file inside static dist directory: {resolved_sha}"
            )
        resolved_sha.parent.mkdir(parents=True, exist_ok=True)
        sha_fd, sha_tmp_name = tempfile.mkstemp(
            prefix=f".{resolved_sha.name}.",
            suffix=".tmp",
            dir=resolved_sha.parent,
        )
        sha_tmp_path = Path(sha_tmp_name)
        try:
            with os.fdopen(sha_fd, "w", encoding="utf-8", newline="\n") as sha_out:
                sha_out.write(f"{digest}  {archive_name}\n")
            os.chmod(sha_tmp_path, 0o644)
            os.replace(sha_tmp_path, resolved_sha)
        except BaseException:
            if sha_tmp_path.exists():
                sha_tmp_path.unlink()
            raise

    return archive_path, digest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build deterministic offline Zetik documentation (.tar.gz) archive."
    )
    parser.add_argument(
        "--dist",
        type=Path,
        default=DEFAULT_DOCS_DIST,
        help="Path to built apps/docs/dist directory (default: apps/docs/dist).",
    )
    parser.add_argument(
        "--version",
        default=None,
        help="SemVer version without leading 'v' (default: apps/docs/package.json version).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / "dist" / "docs-archive",
        help="Output directory for zetik-docs-<version>.tar.gz.",
    )
    parser.add_argument(
        "--sha512-out",
        type=Path,
        default=None,
        help="Optional output file path for GNU-format SHA-512 checksum.",
    )
    args = parser.parse_args(argv)

    try:
        archive_path, digest = package_docs_archive(
            args.dist,
            args.output,
            version=args.version,
            sha512_out=args.sha512_out,
        )
    except (FileNotFoundError, ValueError, OSError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    print(f"Packaged deterministic offline docs archive: {archive_path}")
    print(f"{digest}  {archive_path.name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
