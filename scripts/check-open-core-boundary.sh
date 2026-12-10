#!/usr/bin/env bash
set -euo pipefail

# Mathematically verifies Zetik's Open Core boundary and deterministic invariants:
# 1. All community crates (crates/zetik-* and relay/zetik-relay) declare AGPL-3.0-only.
# 2. All enterprise crates (crates/enterprise/*) are publish = false and non-AGPL.
# 3. Zero community crates reach any enterprise crate anywhere in the transitive dependency graph.
# 4. Business crates isolate cryptography behind zetik-crypto (no direct crypto crate dependencies).
# 5. zetik-ir, zetik-expr, zetik-gs1, and zetik-render enforce #![deny(clippy::float_arithmetic)] and #![deny(clippy::float_cmp)].
# 6. zetik-ir/src uses BTreeMap exclusively (no HashMap), no workspace crate uses glob re-exports (`pub use ...::*`),
#    every crate src/*.rs carries the Rust guideline compliance header, public rustdoc summaries stay under 15 words,
#    and every crate with integration tests under tests/ asserts Send + Sync bounds.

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

crypto_crates = {
    "aes-gcm",
    "ed25519-dalek",
    "ml-dsa",
    "ml-kem",
    "sha2",
    "slh-dsa",
    "subtle",
    "tiny-keccak",
    "x25519-dalek",
    "zeroize",
}

for pkg_id in sorted(workspace_members):
    pkg = packages[pkg_id]
    if pkg["name"] == "zetik-crypto":
        continue
    for dep in pkg.get("dependencies", []):
        if dep.get("kind") == "dev":
            continue
        if dep["name"] in crypto_crates:
            errors.append(
                f"Crypto isolation violation: `{pkg['name']}` declares a direct dependency on `{dep['name']}`; "
                "route cryptographic primitives through `zetik-crypto`"
            )

for no_float_crate in (
    "crates/zetik-ir/src/lib.rs",
    "crates/zetik-expr/src/lib.rs",
    "crates/zetik-gs1/src/lib.rs",
    "crates/zetik-render/src/lib.rs",
    "crates/zetik-edge/src/scale/mod.rs",
    "crates/zetik-edge/src/auto_print.rs",
    "crates/enterprise/zetik-compliance/src/lib.rs",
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
    if "#![deny(clippy::float_cmp)]" not in content:
        errors.append(
            f"{no_float_crate} must contain `#![deny(clippy::float_cmp)]`"
        )

hashmap_re = re.compile(r"\bHashMap\b")
glob_reexport_re = re.compile(r"^\s*pub\s+use\s+[^;]*::\*\s*;", re.MULTILINE)
compliance_header_re = re.compile(r"^// Rust guideline compliant \d{4}-\d{2}-\d{2}$", re.MULTILINE)
pub_item_re = re.compile(r"^\s*pub\s+(?:const\s+|async\s+|unsafe\s+|extern\s+)*(?:fn|struct|enum|trait|type|const|static|mod)\b")
pub_sig_line_re = re.compile(r"^\s*pub\s+(?!\()")
leaked_type_re = re.compile(r"\b(?:Zeroizing\s*<|rustls::|tokio::sync::|tokio_util::|tokio_tungstenite::|axum::Router\b)")
derive_debug_re = re.compile(r"#\[derive\([^\]]*\bDebug\b[^\]]*\)\]")
struct_re = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)\b")
secret_field_re = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?"
    r"((?:[a-z0-9_]+_)?(?:token|api_key|secret|secret_access_key|webhook_secret|pairing_key|"
    r"password|passphrase|extend_token|basic_auth_header|badge|pin|supervisor_badge|supervisor_pin|"
    r"master_key|private_key|signing_key|client_secret|auth_secret))\s*:"
)
custom_cert_verifier_re = re.compile(r"\bwith_custom_certificate_verifier\b")
read_line_re = re.compile(r"\.\s*(?:read_line|read_until)\s*\(")
async_fn_re = re.compile(r"\basync\s+(?:unsafe\s+)?fn\b")
blocking_in_async_re = re.compile(r"\b(hash_password|verify_password|decompress_zstd_bounded)\s*\(")

ALLOW_CUSTOM_CERT_VERIFIER = {
    # PostgreSQL sslmode=prefer/require opportunistic TLS when no custom CA PEM is configured.
    "crates/enterprise/zetik-hub/src/tls.rs",
}
UNBOUNDED_READ_LINE_ALLOWLIST = {
    # Pre-existing HTTP CONNECT proxy header readers; bound with .take() when touched.
    "crates/zetik-assist/src/proxy.rs",
    "crates/zetik-edge/src/cloud_tunnel.rs",
}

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
            if not compliance_header_re.search(text):
                errors.append(
                    f"{rel_f} is missing `// Rust guideline compliant YYYY-MM-DD` header"
                )
            lines = text.splitlines()
            is_bin_file = "/src/bin/" in rel_f or rel_f.endswith("/src/main.rs")
            if not is_bin_file:
                for line_no, raw_line in enumerate(lines, start=1):
                    code_part = raw_line.split("//", 1)[0]
                    stripped_code = code_part.lstrip()
                    if (
                        pub_sig_line_re.match(code_part)
                        and not stripped_code.startswith("pub use ")
                        and not (
                            stripped_code.startswith("pub struct ")
                            and "(" in stripped_code
                            and "(pub " not in stripped_code
                        )
                    ):
                        m = leaked_type_re.search(code_part)
                        if m:
                            errors.append(
                                f"{rel_f}:{line_no} leaks third-party type `{m.group(0).strip()}` in a public signature (M-DONT-LEAK-TYPES)"
                            )
            in_async_fn = False
            async_brace_depth = 0
            awaiting_async_body = False
            for line_no, raw_line in enumerate(lines, start=1):
                code_part = raw_line.split("//", 1)[0]
                if (
                    custom_cert_verifier_re.search(code_part)
                    and rel_f not in ALLOW_CUSTOM_CERT_VERIFIER
                ):
                    errors.append(
                        f"{rel_f}:{line_no} calls `with_custom_certificate_verifier` outside the explicit allowlist"
                    )
                if (
                    read_line_re.search(code_part)
                    and rel_f not in UNBOUNDED_READ_LINE_ALLOWLIST
                ):
                    window_start = max(0, line_no - 5)
                    window_text = "\n".join(
                        l.split("//", 1)[0] for l in lines[window_start:line_no]
                    )
                    if ".take(" not in window_text and "::take(" not in window_text:
                        errors.append(
                            f"{rel_f}:{line_no} calls `.read_line`/`.read_until` without bounding the reader via `.take(...)`"
                        )
                if not in_async_fn and async_fn_re.search(code_part):
                    awaiting_async_body = True
                if awaiting_async_body:
                    opens = code_part.count("{")
                    closes = code_part.count("}")
                    if opens > 0:
                        in_async_fn = True
                        awaiting_async_body = False
                        async_brace_depth = opens - closes
                        if async_brace_depth <= 0:
                            in_async_fn = False
                            async_brace_depth = 0
                    elif ";" in code_part:
                        awaiting_async_body = False
                elif in_async_fn:
                    bm = blocking_in_async_re.search(code_part)
                    if bm:
                        window_start = max(0, line_no - 3)
                        window_text = "\n".join(
                            l.split("//", 1)[0] for l in lines[window_start:line_no]
                        )
                        if "spawn_blocking" not in window_text:
                            errors.append(
                                f"{rel_f}:{line_no} calls blocking `{bm.group(1)}()` inside an `async fn` without `spawn_blocking`"
                            )
                    async_brace_depth += code_part.count("{") - code_part.count("}")
                    if async_brace_depth <= 0:
                        in_async_fn = False
                        async_brace_depth = 0
            idx = 0
            while idx < len(lines):
                stripped = lines[idx].lstrip()
                if derive_debug_re.search(stripped):
                    j = idx + 1
                    while j < len(lines) and (
                        lines[j].lstrip().startswith("#[")
                        or lines[j].lstrip().startswith("///")
                        or not lines[j].strip()
                    ):
                        j += 1
                    if j < len(lines):
                        sm = struct_re.match(lines[j])
                        if sm and "{" in lines[j]:
                            struct_name = sm.group(1)
                            brace_depth = lines[j].count("{") - lines[j].count("}")
                            k = j + 1
                            while k < len(lines) and brace_depth > 0:
                                field_line = lines[k].split("//", 1)[0]
                                fm = secret_field_re.match(field_line)
                                if fm:
                                    errors.append(
                                        f"{rel_f}:{k + 1} `struct {struct_name}` derives `Debug` while holding secret field `{fm.group(1)}` (M-PUBLIC-DEBUG)"
                                    )
                                brace_depth += field_line.count("{") - field_line.count("}")
                                k += 1
                if stripped.startswith("///"):
                    doc_start = idx
                    summary_lines = []
                    while idx < len(lines) and lines[idx].lstrip().startswith("///"):
                        doc_text = lines[idx].lstrip()[3:].strip()
                        if not doc_text:
                            break
                        summary_lines.append(doc_text)
                        idx += 1
                    while idx < len(lines) and (
                        lines[idx].lstrip().startswith("///")
                        or lines[idx].lstrip().startswith("#[")
                        or not lines[idx].strip()
                    ):
                        idx += 1
                    if idx < len(lines) and pub_item_re.match(lines[idx]) and summary_lines:
                        first_para = " ".join(summary_lines)
                        first_sentence = re.split(r"(?<=[.!?])\s+", first_para, maxsplit=1)[0]
                        words = first_sentence.split()
                        if len(words) >= 15:
                            errors.append(
                                f"{rel_f}:{doc_start + 1} public rustdoc summary has {len(words)} words (must be < 15): {first_sentence!r}"
                            )
                else:
                    idx += 1

    tests_dir = os.path.join(crate_dir, "tests")
    if os.path.isdir(tests_dir):
        test_rs_files = [
            os.path.join(r, fn)
            for r, _, fns in os.walk(tests_dir)
            for fn in sorted(fns)
            if fn.endswith(".rs")
        ]
        if test_rs_files and not any(
            "Send + Sync" in open(tf, encoding="utf-8").read() for tf in test_rs_files
        ):
            errors.append(
                f"{pkg['name']} has integration tests under tests/ but no compile-time `Send + Sync` assertion (M-TYPES-SEND)"
            )

if errors:
    print("OPEN CORE / INVARIANT CHECK FAILED:", file=sys.stderr)
    for err in errors:
        print(f"  - {err}", file=sys.stderr)
    sys.exit(1)

print(
    f"OK: verified {len(community_ids)} AGPL-3.0-only community crates, "
    f"{len(enterprise_ids)} isolated enterprise crates, zero boundary crossings, "
    f"crypto isolation behind zetik-crypto, no-float guards in zetik-ir/zetik-expr/zetik-gs1/zetik-render, "
    f"no HashMap in zetik-ir, compliance headers, <15-word public rustdoc summaries, "
    f"Send + Sync integration checks, and zero wildcard re-exports."
)
PY
