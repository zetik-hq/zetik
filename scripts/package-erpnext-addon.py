#!/usr/bin/env python3
# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later
"""Deterministic packager for the ERPNext (Frappe) External ERP Addon.

Produces a byte-for-byte reproducible `.tar.gz` archive matching Download Center
naming (`erpnext_zetik_print-<version>.tar.gz`) with normalized timestamps,
ownership, permissions, and sorted member ordering.
"""

from __future__ import annotations

import argparse
import gzip
import io
import os
import re
import sys
import tarfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from erp_store_assets import require_store_assets

REPO_ROOT = Path(__file__).resolve().parent.parent
ADDON_NAME = "erpnext_zetik_print"
ADDON_DIR = REPO_ROOT / "addons" / ADDON_NAME
DETERMINISTIC_MTIME = 1767225600  # 2026-01-01T00:00:00Z
EXCLUDED_TOP_DIRS = frozenset({".github", "store", "tests", "tests_js", ".pytest_cache", ".ruff_cache"})
SEMVER_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$")
VERSION_ASSIGN_RE = re.compile(r'^(__version__\s*=\s*")([^"]+)(")', re.MULTILINE)


def read_addon_version(addon_dir: Path) -> str:
    """Read `__version__` from `erpnext_zetik_print/__init__.py`."""
    init_path = addon_dir / ADDON_NAME / "__init__.py"
    if not init_path.is_file():
        raise FileNotFoundError(f"ERPNext addon __init__.py not found: {init_path}")
    text = init_path.read_text(encoding="utf-8")
    match = VERSION_ASSIGN_RE.search(text)
    if not match:
        raise ValueError(f"Unable to parse __version__ in {init_path}")
    return match.group(2)


def stamp_init_version(source: str, version: str) -> str:
    """Stamp `__version__ = "<version>"` in `__init__.py` content."""
    updated, count = VERSION_ASSIGN_RE.subn(rf"\g<1>{version}\g<3>", source, count=1)
    if count != 1:
        raise ValueError("Failed to stamp __version__ in __init__.py")
    return updated


def collect_addon_files(addon_dir: Path) -> list[Path]:
    """Return sorted relative file paths to include in the ERPNext archive."""
    files: list[Path] = []
    for path in addon_dir.rglob("*"):
        if not path.is_file():
            continue
        rel = path.relative_to(addon_dir)
        parts = rel.parts
        if parts[0] in EXCLUDED_TOP_DIRS:
            continue
        if "__pycache__" in parts or path.suffix in (".pyc", ".pyo") or path.name == ".DS_Store":
            continue
        files.append(rel)
    files.sort(key=lambda p: p.as_posix())
    return files


def package_erpnext_addon(output_dir: Path, version: str | None = None) -> Path:
    """Build the deterministic `.tar.gz` archive for `erpnext_zetik_print`."""
    if not ADDON_DIR.is_dir():
        raise FileNotFoundError(f"ERPNext addon directory not found: {ADDON_DIR}")

    resolved_version = version if version is not None else read_addon_version(ADDON_DIR)
    if not SEMVER_RE.match(resolved_version):
        raise ValueError(f"Invalid semver version: {resolved_version!r}")
    require_store_assets(ADDON_NAME, ADDON_DIR)

    output_dir.mkdir(parents=True, exist_ok=True)
    archive_path = output_dir / f"{ADDON_NAME}-{resolved_version}.tar.gz"
    files = collect_addon_files(ADDON_DIR)

    required = {Path("LICENSE"), Path("pyproject.toml"), Path(ADDON_NAME) / "__init__.py"}
    missing = sorted(p.as_posix() for p in required if p not in set(files))
    if missing:
        raise FileNotFoundError(f"ERPNext addon missing required files: {', '.join(missing)}")

    init_rel = f"{ADDON_NAME}/__init__.py"
    with archive_path.open("wb") as raw_out:
        with gzip.GzipFile(
            filename="",
            mode="wb",
            fileobj=raw_out,
            compresslevel=9,
            mtime=DETERMINISTIC_MTIME,
        ) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tf:
                for rel in files:
                    src = ADDON_DIR / rel
                    rel_posix = rel.as_posix()
                    if rel_posix == init_rel and version is not None:
                        data = stamp_init_version(
                            src.read_text(encoding="utf-8"), resolved_version
                        ).encode("utf-8")
                    else:
                        data = src.read_bytes()

                    info = tarfile.TarInfo(name=f"{ADDON_NAME}/{rel_posix}")
                    info.size = len(data)
                    info.mtime = DETERMINISTIC_MTIME
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    is_exec = os.access(src, os.X_OK) and src.suffix == ".sh"
                    info.mode = 0o755 if is_exec else 0o644
                    tf.addfile(info, io.BytesIO(data))

    return archive_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build deterministic GPL-3.0-or-later ERPNext (.tar.gz) addon archive."
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / "dist" / "erpnext-addon",
        help="Output directory for the .tar.gz archive.",
    )
    parser.add_argument(
        "--version",
        default=None,
        help="Optional release version override (stamps packaged __init__.py without mutating source).",
    )
    args = parser.parse_args(argv)

    try:
        archive = package_erpnext_addon(args.output, version=args.version)
    except (FileNotFoundError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    print(f"Packaged deterministic GPL-3.0-or-later ERPNext addon archive: {archive}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
