#!/usr/bin/env python3
# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).
"""Deterministic multi-version Odoo Apps Store packager for Zetik addons (Odoo 16-19).

Transforms canonical Odoo 18 source addons under `addons/` into clean, installable
LGPL-3 bundles and byte-for-byte deterministic ZIP archives for Odoo 16, 17, 18, and 19.
"""

from __future__ import annotations

import argparse
import ast
import os
import re
import shutil
import struct
import sys
import zipfile
import zlib
from pathlib import Path

from lxml import etree

REPO_ROOT = Path(__file__).resolve().parent.parent
ADDONS_DIR = REPO_ROOT / "addons"

ADDON_NAMES = (
    "odoo_zetik_print",
    "odoo_zetik_print_delivery",
    "odoo_zetik_print_mrp",
    "odoo_zetik_print_barcode",
)
SUPPORTED_VERSIONS = (16, 17, 18, 19)
DETERMINISTIC_ZIP_TIME = (2026, 1, 1, 0, 0, 0)

LGPL3_NOTICE = """GNU LESSER GENERAL PUBLIC LICENSE
Version 3, 29 June 2007

Copyright (C) Zetik Contributors.

This Odoo addon is free software: you can redistribute it and/or modify
it under the terms of the GNU Lesser General Public License as published by
the Free Software Foundation, either version 3 of the License, or
(at your option) any later version.

This addon is distributed in the hope that it will be useful,
but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
GNU Lesser General Public License for more details.

You should have received a copy of the GNU Lesser General Public License
along with this program.  If not, see <https://www.gnu.org/licenses/lgpl-3.0.html>.
"""


def _make_solid_png(width: int, height: int, rgb: tuple[int, int, int], accent: tuple[int, int, int]) -> bytes:
    """Generate a deterministic RGB PNG (zero external deps, pure stdlib zlib/struct)."""
    r, g, b = rgb
    ar, ag, ab = accent
    rows = bytearray()
    border = max(2, min(width, height) // 10)
    for y in range(height):
        rows.append(0)  # filter type 0 (None)
        for x in range(width):
            in_stripe = border <= y < height - border and border <= x < width - border and (
                (y - border) < border or (height - border - 1 - y) < border or abs((x - border) - (height - border - 1 - y)) < border
            )
            if in_stripe:
                rows.extend((ar, ag, ab))
            else:
                rows.extend((r, g, b))

    def _chunk(chunk_type: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(chunk_type + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(rows), level=9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _chunk(b"IHDR", ihdr)
        + _chunk(b"IDAT", idat)
        + _chunk(b"IEND", b"")
    )


def _convert_v17_expr_to_v16_domain(expr_str: str) -> str:
    """Convert simple Odoo 17+ `invisible` Python expressions into Odoo 16 domain list literals."""
    expr = expr_str.strip()
    if expr in ("0", "1", "True", "False"):
        return expr

    tree = ast.parse(expr, mode="eval").body

    def _to_domain(node: ast.AST) -> list[tuple]:
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not) and isinstance(node.operand, ast.Name):
            return [(node.operand.id, "=", False)]
        if isinstance(node, ast.Compare) and len(node.ops) == 1 and len(node.comparators) == 1:
            left = node.left
            op = node.ops[0]
            right = node.comparators[0]
            if not isinstance(left, ast.Name):
                raise ValueError(f"Unsupported LHS in Odoo 16 invisible expr: {expr!r}")
            rhs_val = ast.literal_eval(right)
            if isinstance(rhs_val, tuple):
                rhs_val = list(rhs_val)
            if isinstance(op, ast.Eq):
                return [(left.id, "=", rhs_val)]
            if isinstance(op, ast.NotEq):
                return [(left.id, "!=", rhs_val)]
            if isinstance(op, ast.In):
                return [(left.id, "in", rhs_val)]
            if isinstance(op, ast.NotIn):
                return [(left.id, "not in", rhs_val)]
        raise ValueError(f"Unsupported Odoo 16 invisible expression: {expr!r}")

    domain = _to_domain(tree)
    return repr(domain)


def transform_xml_for_version(xml_bytes: bytes, major: int) -> bytes:
    """Transform an Odoo view/data XML document for the target Odoo major version."""
    parser = etree.XMLParser(remove_blank_text=False, resolve_entities=False)
    root = etree.fromstring(xml_bytes, parser=parser)

    if root.tag != "odoo":
        return xml_bytes

    if major < 18:
        # 1. Convert <list> -> <tree>
        for elem in list(root.iter("list")):
            elem.tag = "tree"

        # 2. Convert <chatter/> -> <div class="oe_chatter">...</div>
        for chatter in list(root.iter("chatter")):
            parent = chatter.getparent()
            if parent is None:
                continue
            idx = list(parent).index(chatter)
            div = etree.Element("div", {"class": "oe_chatter"})
            etree.SubElement(div, "field", {"name": "message_follower_ids"})
            etree.SubElement(div, "field", {"name": "message_ids"})
            div.tail = chatter.tail
            parent.remove(chatter)
            parent.insert(idx, div)

        # 3. Convert <field name="view_mode">list,form</field> -> tree,form
        for field_el in root.xpath(".//field[@name='view_mode']"):
            if field_el.text and "list" in field_el.text:
                parts = [p.strip() for p in field_el.text.split(",")]
                field_el.text = ",".join("tree" if p == "list" else p for p in parts)

        # 4. For Odoo 16, convert expression-based invisible="..." to attrs="{'invisible': [...]}"
        if major == 16:
            for elem in root.xpath("//*[@invisible]"):
                inv_val = elem.get("invisible", "").strip()
                if inv_val in ("0", "1", "True", "False"):
                    continue
                domain_literal = _convert_v17_expr_to_v16_domain(inv_val)
                del elem.attrib["invisible"]
                existing_attrs = elem.get("attrs")
                if existing_attrs:
                    attrs_dict = ast.literal_eval(existing_attrs)
                    attrs_dict["invisible"] = ast.literal_eval(domain_literal)
                    elem.set("attrs", repr(attrs_dict))
                else:
                    elem.set("attrs", f"{{'invisible': {domain_literal}}}")

    return etree.tostring(root, xml_declaration=True, encoding="utf-8") + b"\n"


def transform_manifest_for_version(manifest_text: str, major: int) -> tuple[str, str]:
    """Stamp the target Odoo major version into `__manifest__.py` and return (text, full_version)."""
    manifest = ast.literal_eval(manifest_text)
    raw_version = str(manifest.get("version", "18.0.1.0.0"))
    parts = raw_version.split(".")
    addon_semver = ".".join(parts[2:]) if len(parts) >= 3 else "1.0.0"
    new_version = f"{major}.0.{addon_semver}"

    updated = re.sub(
        r'("version"\s*:\s*")([^"]+)(")',
        rf"\g<1>{new_version}\g<3>",
        manifest_text,
        count=1,
    )
    if updated == manifest_text and new_version != raw_version:
        raise ValueError(f"Failed to stamp version {new_version} into manifest")
    return updated, new_version


def transform_python_for_version(source: str, major: int) -> str:
    """Adapt Python `ir.actions.act_window` view_mode strings for Odoo 16/17."""
    if major < 18:
        return source.replace('"view_mode": "list,form"', '"view_mode": "tree,form"')
    return source


def stamp_owl_version_adapter(source: str, major: int) -> str:
    """Stamp `ODOO_TARGET_MAJOR` and `LIST_VIEW_TYPE` in `odoo_version_adapter.js`."""
    list_view = "tree" if major < 18 else "list"
    out = re.sub(
        r"export const ODOO_TARGET_MAJOR = \d+;",
        f"export const ODOO_TARGET_MAJOR = {major};",
        source,
    )
    out = re.sub(
        r'export const LIST_VIEW_TYPE = "(list|tree)";',
        f'export const LIST_VIEW_TYPE = "{list_view}";',
        out,
    )
    return out


def _camel_to_snake(name: str) -> str:
    s1 = re.sub(r"(.)([A-Z][a-z]+)", r"\1_\2", name)
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s1).lower()


def transform_js_for_version(source: str, rel_posix: str, addon_name: str, major: int) -> str:
    """Adapt OWL JS modules for the target Odoo major version."""
    out = source
    if rel_posix == "static/src/core/odoo_version_adapter.js":
        out = stamp_owl_version_adapter(out, major)

    if major == 16:
        # Odoo 16 uses 3-arg `patch(target, "patch_name", { ... })` instead of Odoo 17+ 2-arg `patch(target, { ... })`.
        def _rewrite_patch(match: re.Match[str]) -> str:
            target = match.group(1).strip()
            base = target.split(".")[0]
            patch_name = f"{addon_name}.{_camel_to_snake(base)}"
            return f'patch({target}, "{patch_name}", {{'

        out = re.sub(
            r"\bpatch\(\s*([A-Za-z_$][A-Za-z0-9_$.]*)\s*,\s*\{",
            _rewrite_patch,
            out,
        )
    return out


def _bridge_index_html(addon_name: str, manifest: dict) -> str:
    title = manifest.get("name", addon_name)
    summary = manifest.get("summary", "")
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="utf-8"/>
    <title>{title}</title>
</head>
<body>
<section class="oe_container">
    <div class="oe_row oe_spaced">
        <h2 class="oe_slogan">{title}</h2>
        <p>{summary}</p>
        <p>Part of the official <strong>Zetik Industrial Thermal Printing</strong> connector for Odoo (LGPL-3).</p>
    </div>
</section>
</body>
</html>
"""


def _ensure_apps_store_metadata(bundle_dir: Path, addon_name: str, manifest: dict) -> None:
    """Ensure `static/description/{icon.png,index.html}` and `LICENSE` exist in the bundle."""
    desc_dir = bundle_dir / "static" / "description"
    desc_dir.mkdir(parents=True, exist_ok=True)

    icon_path = desc_dir / "icon.png"
    if not icon_path.is_file():
        icon_path.write_bytes(_make_solid_png(64, 64, rgb=(15, 23, 42), accent=(16, 185, 129)))

    index_path = desc_dir / "index.html"
    if not index_path.is_file():
        index_path.write_text(_bridge_index_html(addon_name, manifest), encoding="utf-8")

    license_path = bundle_dir / "LICENSE"
    if not license_path.is_file():
        license_path.write_text(LGPL3_NOTICE, encoding="utf-8")


def _write_deterministic_zip(bundle_dir: Path, addon_name: str, zip_path: Path) -> None:
    """Create a byte-for-byte deterministic ZIP archive for an Odoo Apps Store bundle."""
    all_files = sorted(
        (p for p in bundle_dir.rglob("*") if p.is_file()),
        key=lambda p: p.relative_to(bundle_dir).as_posix(),
    )
    with zipfile.ZipFile(zip_path, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for file_path in all_files:
            rel = file_path.relative_to(bundle_dir).as_posix()
            arcname = f"{addon_name}/{rel}"
            info = zipfile.ZipInfo(filename=arcname, date_time=DETERMINISTIC_ZIP_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            is_exec = os.access(file_path, os.X_OK) and file_path.suffix in (".sh",)
            info.external_attr = (0o755 if is_exec else 0o644) << 16
            zf.writestr(info, file_path.read_bytes())


def package_addon_for_version(addon_name: str, major: int, output_root: Path) -> Path:
    """Package a single Odoo addon for the given target Odoo major version."""
    src_dir = ADDONS_DIR / addon_name
    if not src_dir.is_dir():
        raise FileNotFoundError(f"Addon source directory not found: {src_dir}")

    version_root = output_root / f"odoo-{major}"
    bundle_dir = version_root / addon_name
    if bundle_dir.exists():
        shutil.rmtree(bundle_dir)
    bundle_dir.mkdir(parents=True, exist_ok=True)

    full_version = f"{major}.0.1.0.0"
    manifest_dict: dict = {}

    for src_file in sorted(src_dir.rglob("*")):
        if not src_file.is_file():
            continue
        rel = src_file.relative_to(src_dir)
        parts = rel.parts
        if "__pycache__" in parts or src_file.suffix in (".pyc", ".pyo"):
            continue
        if parts[0] == "tests_js":
            continue

        dst_file = bundle_dir / rel
        dst_file.parent.mkdir(parents=True, exist_ok=True)

        if rel.as_posix() == "__manifest__.py":
            raw = src_file.read_text(encoding="utf-8")
            transformed, full_version = transform_manifest_for_version(raw, major)
            manifest_dict = ast.literal_eval(transformed)
            dst_file.write_text(transformed, encoding="utf-8")
        elif src_file.suffix == ".xml" and parts[0] != "static":
            transformed_xml = transform_xml_for_version(src_file.read_bytes(), major)
            dst_file.write_bytes(transformed_xml)
        elif src_file.suffix == ".py":
            raw = src_file.read_text(encoding="utf-8")
            dst_file.write_text(transform_python_for_version(raw, major), encoding="utf-8")
        elif src_file.suffix == ".js":
            raw = src_file.read_text(encoding="utf-8")
            dst_file.write_text(
                transform_js_for_version(raw, rel.as_posix(), addon_name, major),
                encoding="utf-8",
            )
        else:
            shutil.copyfile(src_file, dst_file)

    _ensure_apps_store_metadata(bundle_dir, addon_name, manifest_dict)

    zip_path = version_root / f"{addon_name}-{full_version}.zip"
    _write_deterministic_zip(bundle_dir, addon_name, zip_path)
    return zip_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build deterministic Odoo 16-19 Apps Store bundles for Zetik addons."
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=REPO_ROOT / "dist" / "odoo-addons",
        help="Output directory for unpacked bundles and ZIP archives.",
    )
    parser.add_argument(
        "--versions",
        default="16,17,18,19",
        help="Comma-separated Odoo major versions (default: 16,17,18,19).",
    )
    args = parser.parse_args(argv)

    versions = [int(v.strip()) for v in args.versions.split(",") if v.strip()]
    for ver in versions:
        if ver not in SUPPORTED_VERSIONS:
            print(f"ERROR: unsupported Odoo major version: {ver} (supported: {SUPPORTED_VERSIONS})", file=sys.stderr)
            return 2

    args.output.mkdir(parents=True, exist_ok=True)
    built: list[Path] = []
    for major in versions:
        for addon in ADDON_NAMES:
            zip_path = package_addon_for_version(addon, major, args.output)
            built.append(zip_path)

    print(f"Packaged {len(built)} deterministic LGPL-3 Odoo addon archives into {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
