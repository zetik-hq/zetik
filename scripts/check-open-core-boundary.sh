#!/usr/bin/env bash
set -euo pipefail

# Mathematically verifies Zetik's Open Core boundary and deterministic invariants:
# 1. All community crates (crates/zetik-* and relay/zetik-relay) declare AGPL-3.0-only.
# 2. All enterprise crates (crates/enterprise/*) are publish = false and non-AGPL.
# 3. Zero community crates reach any enterprise crate anywhere in the transitive dependency graph.
# 4. zetik-ir, zetik-expr, and zetik-render enforce #![deny(clippy::float_arithmetic)].
# 5. zetik-ir/src uses BTreeMap exclusively (no HashMap) and no workspace crate uses glob re-exports (`pub use ...::*`).

python3 - <<'PY'
import json
import os
import re
import subprocess
import sys
from collections import deque

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--all-features"],
        text=True,
    )
)

workspace_root = os.path.realpath(meta["workspace_root"])
workspace_members = set(meta["workspace_members"])
packages = {p["id"]: p for p in meta["packages"]}

community_ids = set()
enterprise_ids = set()
errors = []

for pkg_id in workspace_members:
    pkg = packages[pkg_id]
    manifest = os.path.realpath(pkg["manifest_path"])
    rel = os.path.relpath(manifest, workspace_root).replace("\\", "/")

    if rel.startswith("crates/enterprise/"):
        enterprise_ids.add(pkg_id)
        if pkg.get("publish") != []:
            errors.append(
                f"Enterprise crate {pkg['name']} ({rel}) must set `publish = false`"
            )
        if pkg.get("license") == "AGPL-3.0-only":
            errors.append(
                f"Enterprise crate {pkg['name']} ({rel}) must NOT be licensed AGPL-3.0-only"
            )
        if not pkg.get("license_file"):
            errors.append(
                f"Enterprise crate {pkg['name']} ({rel}) must reference LICENSE-COMMERCIAL via `license-file`"
            )
    elif rel.startswith("crates/zetik-") or rel.startswith("relay/zetik-"):
        community_ids.add(pkg_id)
        if pkg.get("license") != "AGPL-3.0-only":
            errors.append(
                f"Community crate {pkg['name']} ({rel}) must declare `license = \"AGPL-3.0-only\"` (got {pkg.get('license')!r})"
            )
    else:
        errors.append(f"Unexpected workspace member location: {pkg['name']} ({rel})")

if not community_ids:
    errors.append("No community crates discovered in workspace")
if not enterprise_ids:
    errors.append("No enterprise crates discovered in workspace")

resolve_nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

for cid in sorted(community_ids):
    visited = set()
    queue = deque([cid])
    while queue:
        curr = queue.popleft()
        if curr in visited:
            continue
        visited.add(curr)
        node = resolve_nodes.get(curr)
        if not node:
            continue
        for dep_id in node.get("dependencies", []):
            if dep_id in enterprise_ids:
                errors.append(
                    f"Open Core violation: community crate `{packages[cid]['name']}` "
                    f"reaches enterprise crate `{packages[dep_id]['name']}`"
                )
            if dep_id not in visited:
                queue.append(dep_id)

for no_float_crate in (
    "crates/zetik-ir/src/lib.rs",
    "crates/zetik-expr/src/lib.rs",
    "crates/zetik-render/src/lib.rs",
):
    path = os.path.join(workspace_root, no_float_crate)
    if not os.path.isfile(path):
        errors.append(f"Missing required crate root: {no_float_crate}")
        continue
    content = open(path, encoding="utf-8").read()
    if "#![deny(clippy::float_arithmetic)]" not in content:
        errors.append(
            f"{no_float_crate} must contain `#![deny(clippy::float_arithmetic)]`"
        )

hashmap_re = re.compile(r"\bHashMap\b")
glob_reexport_re = re.compile(r"^\s*pub\s+use\s+[^;]*::\*\s*;", re.MULTILINE)

for pkg_id in sorted(workspace_members):
    pkg = packages[pkg_id]
    crate_dir = os.path.dirname(os.path.realpath(pkg["manifest_path"]))
    src_dir = os.path.join(crate_dir, "src")
    if not os.path.isdir(src_dir):
        continue
    for root, _, files in os.walk(src_dir):
        for fname in sorted(files):
            if not fname.endswith(".rs"):
                continue
            fpath = os.path.join(root, fname)
            rel_f = os.path.relpath(fpath, workspace_root).replace("\\", "/")
            text = open(fpath, encoding="utf-8").read()
            if glob_reexport_re.search(text):
                errors.append(
                    f"{rel_f} uses a wildcard glob re-export (`pub use ...::*`), which is forbidden"
                )
            if pkg["name"] == "zetik-ir" and hashmap_re.search(text):
                errors.append(
                    f"{rel_f} references `HashMap`; zetik-ir must use `BTreeMap` exclusively for canonical hashing"
                )

if errors:
    print("OPEN CORE / INVARIANT CHECK FAILED:", file=sys.stderr)
    for err in errors:
        print(f"  - {err}", file=sys.stderr)
    sys.exit(1)

print(
    f"OK: verified {len(community_ids)} AGPL-3.0-only community crates, "
    f"{len(enterprise_ids)} isolated enterprise crates, zero boundary crossings, "
    f"no-float guards in zetik-ir/zetik-expr/zetik-render, no HashMap in zetik-ir, "
    f"and zero wildcard re-exports."
)
PY
