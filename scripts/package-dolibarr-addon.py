#!/usr/bin/env python3
# Part of Zetik Print Connector for Dolibarr. See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later
"""Deterministic packager for the Dolibarr External ERP Addon.

Produces a byte-for-byte reproducible `.zip` archive with normalized timestamps,
permissions, and sorted member ordering. The same file serves the Download Center
and Dolistore: `module_zetikprint-<version>.zip`, holding one `zetikprint/` directory.
Dolibarr's installer derives that directory from the file name, so both must agree.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from erp_store_assets import require_store_assets

REPO_ROOT = Path(__file__).resolve().parent.parent
ADDON_NAME = "dolibarr_zetik_print"
ADDON_DIR = REPO_ROOT / "addons" / ADDON_NAME
INSTALL_DIR = "zetikprint"
DETERMINISTIC_ZIP_TIME = (2026, 1, 1, 0, 0, 0)
EXCLUDED_TOP_DIRS = frozenset({"store", "tests"})
SEMVER_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$")
DESCRIPTOR_REL = "core/modules/modZetikPrint.class.php"
VERSION_ASSIGN_RE = re.compile(r"(\$this->version\s*=\s*')([^']+)(';)")


def read_addon_version(addon_dir: Path) -> str:
    """Read `$this->version` from `core/modules/modZetikPrint.class.php`."""
    desc_path = addon_dir / DESCRIPTOR_REL
    if not desc_path.is_file():
        raise FileNotFoundError(f"Dolibarr module descriptor not found: {desc_path}")
    text = desc_path.read_text(encoding="utf-8")
    match = VERSION_ASSIGN_RE.search(text)
    if not match:
        raise ValueError(f"Unable to parse $this->version in {desc_path}")
    return match.group(2)


def stamp_descriptor_version(source: str, version: str) -> str:
    """Stamp `$this->version = '<version>';` in `modZetikPrint.class.php` content."""
    updated, count = VERSION_ASSIGN_RE.subn(rf"\g<1>{version}\g<3>", source, count=1)
    if count != 1:
        raise ValueError("Failed to stamp $this->version in modZetikPrint.class.php")
    return updated


def collect_addon_files(addon_dir: Path) -> list[Path]:
    """Return sorted relative file paths to include in the Dolibarr archive."""
    files: list[Path] = []
    for path in addon_dir.rglob("*"):
        if not path.is_file():
            continue
        rel = path.relative_to(addon_dir)
        parts = rel.parts
        if parts[0] in EXCLUDED_TOP_DIRS:
            continue
        if path.name == ".DS_Store" or path.suffix in (".swp", ".bak"):
            continue
        files.append(rel)
    files.sort(key=lambda p: p.as_posix())
    return files


def package_dolibarr_addon(output_dir: Path, version: str | None = None) -> Path:
    """Build the deterministic `.zip` archive for `dolibarr_zetik_print`."""
    if not ADDON_DIR.is_dir():
        raise FileNotFoundError(f"Dolibarr addon directory not found: {ADDON_DIR}")

    resolved_version = version if version is not None else read_addon_version(ADDON_DIR)
    if not SEMVER_RE.match(resolved_version):
        raise ValueError(f"Invalid semver version: {resolved_version!r}")
    require_store_assets(ADDON_NAME, ADDON_DIR)

    output_dir.mkdir(parents=True, exist_ok=True)
    archive_path = output_dir / f"module_{INSTALL_DIR}-{resolved_version}.zip"
    files = collect_addon_files(ADDON_DIR)

    required = {Path("LICENSE"), Path(DESCRIPTOR_REL)}
    missing = sorted(p.as_posix() for p in required if p not in set(files))
    if missing:
        raise FileNotFoundError(f"Dolibarr addon missing required files: {', '.join(missing)}")

    with zipfile.ZipFile(
        archive_path, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=9
    ) as zf:
        for rel in files:
            src = ADDON_DIR / rel
            rel_posix = rel.as_posix()
            if rel_posix == DESCRIPTOR_REL and version is not None:
                data = stamp_descriptor_version(
                    src.read_text(encoding="utf-8"), resolved_version
                ).encode("utf-8")
            else:
                data = src.read_bytes()

            info = zipfile.ZipInfo(
                filename=f"{INSTALL_DIR}/{rel_posix}",
                date_time=DETERMINISTIC_ZIP_TIME,
            )
            info.compress_type = zipfile.ZIP_DEFLATED
            is_exec = os.access(src, os.X_OK) and src.suffix == ".sh"
            info.external_attr = (0o755 if is_exec else 0o644) << 16
            zf.writestr(info, data)

    return archive_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build deterministic GPL-3.0-or-later Dolibarr (.zip) addon archive."
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / "dist" / "dolibarr-addon",
        help="Output directory for the .zip archive.",
    )
    parser.add_argument(
        "--version",
        default=None,
        help="Optional release version override (stamps packaged module descriptor without mutating source).",
    )
    args = parser.parse_args(argv)

    try:
        archive = package_dolibarr_addon(args.output, version=args.version)
    except (FileNotFoundError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    print(f"Packaged deterministic GPL-3.0-or-later Dolibarr addon archive: {archive}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
