#!/usr/bin/env python3
"""Deterministic CycloneDX 1.6 SBOM generator for Zetik Community.

Reads `Cargo.lock` (plus `cargo metadata` licenses) and `pnpm-lock.yaml` (plus
installed `node_modules/.pnpm` licenses and workspace `package.json` manifests)
and writes a canonical CycloneDX 1.6 JSON document with sorted keys and
components. Uses Python 3 standard library only so it works offline/air-gapped.
"""

from __future__ import annotations

import argparse
import base64
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import Any
from urllib.parse import quote

COMMUNITY_LICENSE = "AGPL-3.0-only"
PNPM_PKG_LINE_RE = re.compile(r"^  '?([^':]+?)@([^':(]+?)(?:\([^)]*\))?'?:\s*$")
PNPM_INTEGRITY_RE = re.compile(r"^\s+integrity:\s*([^\s]+)\s*$")
PNPM_OS_CPU_RE = re.compile(r"^\s+(os|cpu):\s*\[")


def _cargo_purl(name: str, version: str) -> str:
    return f"pkg:cargo/{name}@{version}"


def _npm_purl(name: str, version: str) -> str:
    encoded = quote(name, safe="/-_.")
    return f"pkg:npm/{encoded}@{version}"


def _cargo_licenses(workspace: Path) -> dict[str, str]:
    res = subprocess.run(
        [
            "cargo",
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--all-features",
            "--manifest-path",
            str(workspace / "Cargo.toml"),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    if res.returncode != 0:
        raise RuntimeError(f"cargo metadata failed:\n{res.stderr}")

    meta = json.loads(res.stdout)
    licenses: dict[str, str] = {}
    for pkg in meta.get("packages", []):
        name = pkg.get("name")
        version = pkg.get("version")
        lic = pkg.get("license")
        if isinstance(name, str) and isinstance(version, str) and isinstance(lic, str):
            licenses[_cargo_purl(name, version)] = lic
    return licenses


def _parse_cargo_lock(workspace: Path) -> list[dict[str, Any]]:
    data = tomllib.loads((workspace / "Cargo.lock").read_text(encoding="utf-8"))
    packages: list[dict[str, Any]] = []
    for pkg in data.get("package", []):
        name = pkg.get("name")
        version = pkg.get("version")
        if not isinstance(name, str) or not isinstance(version, str):
            continue
        packages.append(
            {
                "name": name,
                "version": version,
                "checksum": pkg.get("checksum"),
                "source": pkg.get("source"),
            }
        )
    return packages


def _parse_pnpm_lock(pnpm_lock_text: str) -> tuple[list[str], list[dict[str, Any]]]:
    importers: list[str] = []
    packages: list[dict[str, Any]] = []

    section: str | None = None
    cur_pkg: dict[str, Any] | None = None

    for line in pnpm_lock_text.splitlines():
        if line and not line.startswith(" "):
            if cur_pkg is not None:
                packages.append(cur_pkg)
                cur_pkg = None
            section = line.rstrip(":")
            continue

        if section == "importers":
            if line.startswith("  ") and not line.startswith("   ") and line.rstrip().endswith(":"):
                imp = line.strip()[:-1].strip("'\"")
                importers.append(imp)
            continue

        if section == "packages":
            m = PNPM_PKG_LINE_RE.match(line)
            if m:
                if cur_pkg is not None:
                    packages.append(cur_pkg)
                cur_pkg = {
                    "name": m.group(1),
                    "version": m.group(2),
                    "integrity": None,
                    "platform_specific": False,
                }
                continue
            if cur_pkg is not None:
                im = PNPM_INTEGRITY_RE.match(line)
                if im:
                    cur_pkg["integrity"] = im.group(1).strip("'\"")
                elif PNPM_OS_CPU_RE.match(line):
                    cur_pkg["platform_specific"] = True

    if cur_pkg is not None:
        packages.append(cur_pkg)

    return importers, packages


def _extract_npm_license(manifest: dict[str, Any]) -> str | None:
    lic = manifest.get("license")
    if isinstance(lic, str) and lic.strip():
        return lic.strip()
    if isinstance(lic, dict) and isinstance(lic.get("type"), str):
        return lic["type"].strip()
    legacy = manifest.get("licenses")
    if isinstance(legacy, list):
        types = [
            entry["type"].strip()
            for entry in legacy
            if isinstance(entry, dict) and isinstance(entry.get("type"), str)
        ]
        if len(types) == 1:
            return types[0]
        if len(types) > 1:
            return "(" + " OR ".join(types) + ")"
    return None


def _npm_store_license(node_modules: Path, name: str, version: str) -> str | None:
    store = node_modules / ".pnpm"
    if not store.is_dir():
        return None
    prefix = f"{name.replace('/', '+')}@{version}"
    candidates = sorted(
        entry
        for entry in store.iterdir()
        if entry.name == prefix or entry.name.startswith(prefix + "_")
    )
    for entry in candidates:
        pkg_json = entry / "node_modules" / name / "package.json"
        if pkg_json.is_file():
            try:
                manifest = json.loads(pkg_json.read_text(encoding="utf-8"))
            except json.JSONDecodeError:
                continue
            lic = _extract_npm_license(manifest)
            if lic:
                return lic
    return None


def _integrity_to_cdx_hash(integrity: str | None) -> list[dict[str, str]]:
    if not integrity or "-" not in integrity:
        return []
    algo_raw, b64_val = integrity.split("-", 1)
    algo_map = {
        "sha512": "SHA-512",
        "sha384": "SHA-384",
        "sha256": "SHA-256",
        "sha1": "SHA-1",
    }
    algo = algo_map.get(algo_raw.lower())
    if not algo:
        return []
    try:
        digest_hex = base64.b64decode(b64_val).hex()
    except ValueError:
        return []
    return [{"alg": algo, "content": digest_hex}]


def generate_community_sbom(
    workspace: Path,
    *,
    node_modules: Path | None = None,
    version_override: str | None = None,
) -> bytes:
    workspace = workspace.resolve()
    nm_dir = (node_modules or (workspace / "node_modules")).resolve()

    cargo_toml = tomllib.loads((workspace / "Cargo.toml").read_text(encoding="utf-8"))
    product_version = version_override or cargo_toml["workspace"]["package"]["version"]
    workspace_members = set(cargo_toml["workspace"].get("members", []))

    first_party_cargo_names: set[str] = set()
    for member in workspace_members:
        member_toml_path = workspace / member / "Cargo.toml"
        if member_toml_path.is_file():
            mdata = tomllib.loads(member_toml_path.read_text(encoding="utf-8"))
            pkg_name = mdata.get("package", {}).get("name")
            if isinstance(pkg_name, str):
                first_party_cargo_names.add(pkg_name)

    cargo_lic_map = _cargo_licenses(workspace)
    components_by_ref: dict[str, dict[str, Any]] = {}

    for pkg in _parse_cargo_lock(workspace):
        name = pkg["name"]
        version = pkg["version"]
        purl = _cargo_purl(name, version)
        # Skip packages not resolved by cargo metadata for this workspace.
        if pkg["source"] is None and name not in first_party_cargo_names:
            continue
        classification = "agpl-3.0-only" if name in first_party_cargo_names else "third-party"
        comp: dict[str, Any] = {
            "bom-ref": purl,
            "name": name,
            "purl": purl,
            "type": "library",
            "version": version,
            "properties": [
                {"name": "zetik:classification", "value": classification},
                {"name": "zetik:ecosystem", "value": "cargo"},
            ],
        }
        checksum = pkg.get("checksum")
        if isinstance(checksum, str) and checksum:
            comp["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        lic = cargo_lic_map.get(purl)
        if not lic and name in first_party_cargo_names:
            lic = COMMUNITY_LICENSE
        if lic:
            comp["licenses"] = [{"expression": lic}]
        components_by_ref[purl] = comp

    pnpm_lock_path = workspace / "pnpm-lock.yaml"
    if pnpm_lock_path.is_file():
        importers, npm_packages = _parse_pnpm_lock(pnpm_lock_path.read_text(encoding="utf-8"))

        for imp in importers:
            pkg_json_path = workspace / imp / "package.json"
            if not pkg_json_path.is_file():
                continue
            manifest = json.loads(pkg_json_path.read_text(encoding="utf-8"))
            name = manifest.get("name")
            version = manifest.get("version")
            if not isinstance(name, str) or not isinstance(version, str):
                continue
            purl = _npm_purl(name, version)
            lic = _extract_npm_license(manifest) or COMMUNITY_LICENSE
            components_by_ref[purl] = {
                "bom-ref": purl,
                "name": name,
                "purl": purl,
                "type": "library",
                "version": version,
                "licenses": [{"expression": lic}],
                "properties": [
                    {"name": "zetik:classification", "value": "agpl-3.0-only"},
                    {"name": "zetik:ecosystem", "value": "npm"},
                ],
            }

        for pkg in npm_packages:
            name = pkg["name"]
            version = pkg["version"]
            purl = _npm_purl(name, version)
            if purl in components_by_ref:
                continue
            comp = {
                "bom-ref": purl,
                "name": name,
                "purl": purl,
                "type": "library",
                "version": version,
                "properties": [
                    {"name": "zetik:classification", "value": "third-party"},
                    {"name": "zetik:ecosystem", "value": "npm"},
                ],
            }
            hashes = _integrity_to_cdx_hash(pkg.get("integrity"))
            if hashes:
                comp["hashes"] = hashes
            if not pkg["platform_specific"]:
                lic = _npm_store_license(nm_dir, name, version)
                if lic:
                    comp["licenses"] = [{"expression": lic}]
            components_by_ref[purl] = comp

    sbom_doc: dict[str, Any] = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "component": {
                "bom-ref": f"pkg:generic/zetik-community@{product_version}",
                "name": "zetik-community",
                "type": "application",
                "version": product_version,
                "licenses": [{"expression": COMMUNITY_LICENSE}],
            }
        },
        "components": [components_by_ref[k] for k in sorted(components_by_ref)],
    }

    canonical = json.dumps(sbom_doc, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return canonical


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate a deterministic CycloneDX 1.6 SBOM for Zetik Community."
    )
    parser.add_argument(
        "--workspace",
        type=Path,
        default=Path(__file__).resolve().parents[1],
        help="Path to the Zetik Community workspace root",
    )
    parser.add_argument(
        "--node-modules",
        type=Path,
        default=None,
        help="Path to node_modules directory (defaults to <workspace>/node_modules)",
    )
    parser.add_argument(
        "--version",
        type=str,
        default=None,
        help="Override product version in SBOM metadata",
    )
    parser.add_argument(
        "--output",
        type=Path,
        required=True,
        help="Output path for the generated CycloneDX 1.6 JSON file",
    )
    args = parser.parse_args(argv)

    try:
        payload = generate_community_sbom(
            args.workspace,
            node_modules=args.node_modules,
            version_override=args.version,
        )
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(payload)
    except Exception as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    print(f"wrote {args.output} ({len(payload)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
