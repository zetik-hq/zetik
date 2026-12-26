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
import sys
import zipfile
from pathlib import Path

from lxml import etree

sys.path.insert(0, str(Path(__file__).resolve().parent))
from erp_store_assets import ODOO_MAJORS, ODOO_MODULES, require_store_assets

REPO_ROOT = Path(__file__).resolve().parent.parent
ADDONS_DIR = REPO_ROOT / "addons"

DETERMINISTIC_ZIP_TIME = (2026, 1, 1, 0, 0, 0)
EXCLUDED_TOP_DIRS = frozenset({"store", "tests_js"})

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


# On Odoo 16 the `delivery` module ships transfers itself, and nothing prints the A4 slip on validation.
# The sentence stands word for word in the manifest, the option help, and the store page of the Delivery module.
ODOO16_REWORDS = {
    '"stock_delivery"': '"delivery"',
    "To print the slip on validation, tick Delivery Slip in the Hardware tab of the Odoo operation type.": (
        "On validation, the slip does not come out by itself: Odoo 16.0 has no option for it."
    ),
}


def reword_for_odoo16(source: str) -> str:
    for newer, odoo16 in ODOO16_REWORDS.items():
        source = source.replace(newer, odoo16)
    return source


# Odoo 19 renamed the model behind a package, and its form view.
ODOO19_RENAMES = {
    "stock.quant.package": "stock.package",
    "stock.view_quant_package_form": "stock.stock_package_view_form",
}


def rename_for_odoo19(source: str) -> str:
    for old, new in ODOO19_RENAMES.items():
        source = source.replace(old, new)
    return source


def _move_groups_to_privileges(root: etree._Element) -> None:
    """Odoo 19 lists a group in the user form through a privilege, no longer through a category."""
    privileges: dict[str, str] = {}
    for group in root.xpath(".//record[@model='res.groups']"):
        for users in group.xpath("field[@name='users']"):
            users.set("name", "user_ids")
        for link in group.xpath("field[@name='category_id']"):
            category = link.get("ref")
            if category not in privileges:
                privileges[category] = f"{category}_privilege"
                name = root.xpath("string(.//record[@id=$id]/field[@name='name'])", id=category)
                privilege = etree.Element("record", id=privileges[category], model="res.groups.privilege")
                etree.SubElement(privilege, "field", name="name").text = name
                etree.SubElement(privilege, "field", name="category_id", ref=category)
                privilege.tail = "\n\n    "
                group.addprevious(privilege)
            link.set("name", "privilege_id")
            link.set("ref", privileges[category])


def transform_xml_for_version(xml_bytes: bytes, major: int) -> bytes:
    """Transform an Odoo view/data XML document for the target Odoo major version."""
    if major >= 19:
        xml_bytes = rename_for_odoo19(xml_bytes.decode("utf-8")).encode("utf-8")
    parser = etree.XMLParser(remove_blank_text=False, resolve_entities=False)
    root = etree.fromstring(xml_bytes, parser=parser)

    if root.tag != "odoo":
        return xml_bytes

    if major >= 19:
        _move_groups_to_privileges(root)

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
    if major == 16:
        updated = reword_for_odoo16(updated)
    return updated, new_version


def transform_python_for_version(source: str, major: int) -> str:
    """Adapt `ir.actions.act_window` view_mode strings for Odoo 16/17, texts for 16, and renamed models for 19."""
    if major == 16:
        source = reword_for_odoo16(source)
    if major < 18:
        return source.replace('"view_mode": "list,form"', '"view_mode": "tree,form"')
    if major >= 19:
        return rename_for_odoo19(source)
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

        out, patches = re.subn(
            r"\bpatch\(\s*([A-Za-z_$][A-Za-z0-9_$.]*)\s*,\s*\{",
            _rewrite_patch,
            out,
        )
        if patches:
            # It also copies the patched methods one by one: `super` stays bound to the plain object
            # of the patch, and the original method is `this._super`.
            out = re.sub(r"\bsuper\.[A-Za-z_$][A-Za-z0-9_$]*\(", "this._super(", out)
    return out


def mark_owl_templates_for_odoo16(source: str) -> str:
    """Add the `owl` attribute without which Odoo 16 leaves a template out of the OWL registry."""
    return source.replace("<t t-name=", '<t owl="1" t-name=')


def _require_store_listing(addon_name: str, src_dir: Path) -> None:
    """Refuse to package an addon without its description page and real store images."""
    assets = require_store_assets(addon_name, src_dir)
    index_path = src_dir / "static" / "description" / "index.html"
    if not index_path.is_file():
        raise FileNotFoundError(f"Odoo Apps description page not found: {index_path}")

    manifest = ast.literal_eval((src_dir / "__manifest__.py").read_text(encoding="utf-8"))
    expected = [assets.banner, *assets.screenshots]
    if manifest.get("images") != expected:
        raise ValueError(f"{addon_name}: manifest `images` must be {expected}")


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
    _require_store_listing(addon_name, src_dir)

    version_root = output_root / f"odoo-{major}"
    bundle_dir = version_root / addon_name
    if bundle_dir.exists():
        shutil.rmtree(bundle_dir)
    bundle_dir.mkdir(parents=True, exist_ok=True)

    full_version = f"{major}.0.1.0.0"

    for src_file in sorted(src_dir.rglob("*")):
        if not src_file.is_file():
            continue
        rel = src_file.relative_to(src_dir)
        parts = rel.parts
        if "__pycache__" in parts or src_file.suffix in (".pyc", ".pyo"):
            continue
        if parts[0] in EXCLUDED_TOP_DIRS:
            continue

        dst_file = bundle_dir / rel
        dst_file.parent.mkdir(parents=True, exist_ok=True)

        if rel.as_posix() == "__manifest__.py":
            raw = src_file.read_text(encoding="utf-8")
            transformed, full_version = transform_manifest_for_version(raw, major)
            dst_file.write_text(transformed, encoding="utf-8")
        elif src_file.suffix == ".xml" and parts[0] != "static":
            transformed_xml = transform_xml_for_version(src_file.read_bytes(), major)
            dst_file.write_bytes(transformed_xml)
        elif src_file.suffix == ".xml" and major == 16:
            raw = src_file.read_text(encoding="utf-8")
            dst_file.write_text(mark_owl_templates_for_odoo16(raw), encoding="utf-8")
        elif src_file.suffix == ".py" and parts[0] != "migrations":
            # A migration script names the old model and the new one: it is copied as it is.
            raw = src_file.read_text(encoding="utf-8")
            dst_file.write_text(transform_python_for_version(raw, major), encoding="utf-8")
        elif src_file.suffix == ".js":
            raw = src_file.read_text(encoding="utf-8")
            dst_file.write_text(
                transform_js_for_version(raw, rel.as_posix(), addon_name, major),
                encoding="utf-8",
            )
        elif rel.as_posix() == "static/description/index.html" and major == 16:
            dst_file.write_text(reword_for_odoo16(src_file.read_text(encoding="utf-8")), encoding="utf-8")
        else:
            shutil.copyfile(src_file, dst_file)

    license_path = bundle_dir / "LICENSE"
    if not license_path.is_file():
        license_path.write_text(LGPL3_NOTICE, encoding="utf-8")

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
        default=",".join(map(str, ODOO_MAJORS)),
        help="Comma-separated Odoo major versions (default: %(default)s).",
    )
    args = parser.parse_args(argv)

    versions = [int(v.strip()) for v in args.versions.split(",") if v.strip()]
    for ver in versions:
        if ver not in ODOO_MAJORS:
            print(f"ERROR: unsupported Odoo major version: {ver} (supported: {ODOO_MAJORS})", file=sys.stderr)
            return 2

    args.output.mkdir(parents=True, exist_ok=True)
    built: list[Path] = []
    for major in versions:
        for addon in ODOO_MODULES:
            try:
                built.append(package_addon_for_version(addon, major, args.output))
            except (FileNotFoundError, ValueError) as exc:
                print(f"ERROR: {exc}", file=sys.stderr)
                return 2

    print(f"Packaged {len(built)} deterministic LGPL-3 Odoo addon archives into {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
