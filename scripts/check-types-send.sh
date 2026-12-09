#!/usr/bin/env bash
set -euo pipefail

# M-TYPES-SEND mechanical check.
#
# For every workspace crate with a src/lib.rs, lists the public structs, enums, and
# unions that lib.rs exposes (declared in lib.rs itself or re-exported with `pub use`)
# and fails unless each one is named in an `assert_send_sync::<T>()` call somewhere
# under that crate's tests/ directory.
#
# Only types defined inside the crate are checked: a re-export of another workspace
# crate's type is asserted where that type is defined. Traits and type aliases are
# skipped (a trait bound is checked where the trait is declared).
#
# Types that are legitimately !Send or !Sync go in ALLOWLIST below, each with the
# reason. Adding a type there is a design decision: say why in the comment.

python3 - <<'PY'
import json
import os
import re
import subprocess
import sys

# crate name -> {type name: reason}. Keep every entry commented with its reason.
ALLOWLIST = {
    # No legitimate !Send / !Sync public types today.
}

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        text=True,
    )
)
workspace_root = os.path.realpath(meta["workspace_root"])
members = set(meta["workspace_members"])

line_comment_re = re.compile(r"//[^\n]*")
block_comment_re = re.compile(r"/\*.*?\*/", re.DOTALL)
type_def_re = re.compile(
    r"^\s*pub\s+(struct|enum|union|trait|type)\s+([A-Za-z_][A-Za-z0-9_]*)",
    re.MULTILINE,
)
pub_use_re = re.compile(r"(?<![\w(])pub\s+use\s+([^;]+);", re.DOTALL)
assert_re = re.compile(r"assert_send_sync\s*::\s*<\s*((?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*)([A-Za-z_][A-Za-z0-9_]*)")


def strip_comments(text):
    return line_comment_re.sub("", block_comment_re.sub("", text))


def split_top_level(body):
    parts, depth, cur = [], 0, []
    for ch in body:
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        if ch == "," and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    parts.append("".join(cur))
    return [p.strip() for p in parts if p.strip()]


def use_leaves(tree, prefix):
    """Yields (path segments, exposed name) for every leaf of a use tree."""
    tree = " ".join(tree.split())
    brace = tree.find("{")
    if brace != -1 and tree.endswith("}"):
        head = [s for s in tree[:brace].rstrip(":").replace(" ", "").split("::") if s]
        for part in split_top_level(tree[brace + 1 : -1]):
            yield from use_leaves(part, prefix + head)
        return
    alias = None
    m = re.match(r"^(.*?)\s+as\s+([A-Za-z_][A-Za-z0-9_]*)$", tree)
    if m:
        tree, alias = m.group(1), m.group(2)
    segments = [s for s in tree.replace(" ", "").split("::") if s]
    if not segments:
        return
    yield prefix + segments, alias or segments[-1]


def is_type_name(name):
    return name[:1].isupper() and not name.isupper()


errors = []
checked = 0

for pkg in sorted(meta["packages"], key=lambda p: p["name"]):
    if pkg["id"] not in members:
        continue
    crate_dir = os.path.dirname(os.path.realpath(pkg["manifest_path"]))
    lib_rs = os.path.join(crate_dir, "src", "lib.rs")
    if not os.path.isfile(lib_rs):
        continue

    defined = {}
    for root, _, files in os.walk(os.path.join(crate_dir, "src")):
        for fname in files:
            if fname.endswith(".rs"):
                text = strip_comments(open(os.path.join(root, fname), encoding="utf-8").read())
                for kind, name in type_def_re.findall(text):
                    defined.setdefault(name, kind)

    lib_text = strip_comments(open(lib_rs, encoding="utf-8").read())
    exposed = {}
    for kind, name in type_def_re.findall(lib_text):
        exposed[name] = name
    for stmt in pub_use_re.findall(lib_text):
        for segments, exposed_name in use_leaves(stmt, []):
            original = segments[-1]
            root_seg = segments[0]
            # Re-exports from other crates are asserted where they are defined.
            if root_seg not in ("crate", "self", "super") and len(segments) > 1:
                local_mod = os.path.isfile(os.path.join(crate_dir, "src", f"{root_seg}.rs")) or os.path.isdir(
                    os.path.join(crate_dir, "src", root_seg)
                )
                if not local_mod:
                    continue
            if is_type_name(original):
                exposed[exposed_name] = original

    targets = sorted(
        exposed_name
        for exposed_name, original in exposed.items()
        if defined.get(original) in ("struct", "enum", "union")
    )
    if not targets:
        continue

    asserted = set()
    tests_dir = os.path.join(crate_dir, "tests")
    if os.path.isdir(tests_dir):
        for root, _, files in os.walk(tests_dir):
            for fname in files:
                if fname.endswith(".rs"):
                    text = strip_comments(open(os.path.join(root, fname), encoding="utf-8").read())
                    asserted.update(m.group(2) for m in assert_re.finditer(text))

    allowed = ALLOWLIST.get(pkg["name"], {})
    for stale in sorted(set(allowed) - set(targets)):
        errors.append(f"{pkg['name']}: allowlist entry `{stale}` is not a public type exposed by lib.rs; remove it")
    for name in targets:
        checked += 1
        if name in asserted or name in allowed:
            continue
        errors.append(
            f"{pkg['name']}: public type `{name}` has no `assert_send_sync::<{name}>()` under tests/ (M-TYPES-SEND)"
        )

if errors:
    print("M-TYPES-SEND CHECK FAILED:", file=sys.stderr)
    for err in errors:
        print(f"  - {err}", file=sys.stderr)
    print(
        "Add the assertion to the crate's tests/ (e.g. tests/send_sync.rs), or allowlist the type "
        "in scripts/check-types-send.sh with the reason it is not Send + Sync.",
        file=sys.stderr,
    )
    sys.exit(1)

print(f"OK: {checked} public types exposed from crate roots carry a Send + Sync assertion.")
PY
