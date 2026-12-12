#!/usr/bin/env bash
set -euo pipefail

# Complete local mirror of the GitHub Actions CI pipeline.
#
# Usage: bash scripts/verify.sh [--rust-only] [--from <step> | --only <step>]
#
#   --rust-only     Skip the frontend pnpm and Playwright steps (Rust-only worktrees).
#   --from <step>   Skip every step before <step> and resume there. <step> is a step
#                   number (1-12) or its short name (fmt, policy, clippy, test, doctest,
#                   deny, cross, frontend, e2e, odoo, guards, corpus).
#                   VERIFY_FROM=<step> in the environment does the same.
#   --only <step>   Run this one step and stop. Use it to check a fix before a complete
#                   run: bash scripts/verify.sh --only clippy
#
# The default runs every step and exits non-zero on the first failure. On failure the
# script prints the failed step and the command that resumes from it.
#
# Concurrent runs across git worktrees share one lock, so they queue instead of
# running several cargo builds at once (out-of-memory kills). VERIFY_NO_LOCK=1 opts out.
# Local runs default to CARGO_BUILD_JOBS=2 and RUST_TEST_THREADS=2, and stop early when
# the disk has less than VERIFY_MIN_FREE_GB (default 20) free. PW_WORKERS=<n> sets the
# Playwright worker count without editing playwright.config.ts.
#
# A complete green run (no --from, no --only) records the commit it checked in
# <git-dir>/verify-pass. Read it with: cat "$(git rev-parse --git-dir)/verify-pass"

STEP_COUNT=12
STEP_SLUGS=(_ fmt policy clippy test doctest deny cross frontend e2e odoo guards corpus)
STEP_TITLES=(
  _
  "Rust formatting"
  "Open Core boundary, no-float, M-TYPES-SEND & test hygiene guards"
  "Clippy (zero warnings)"
  "Unit, integration & EPIC 3.1 Hub/HA/SSO tests (PG17)"
  "Doc tests"
  "cargo-deny (advisories, bans, licenses, sources)"
  "Cross-compile targets (musl x86_64/aarch64 + wasm32)"
  "Frontend wasm build, lint, typecheck, tests & build (pnpm)"
  "Full-stack Air-Gap Playwright E2E suite (Studio, Web Portal, Edge UI, Zetik Station, Hub UI)"
  "Odoo connector unit, JS/OWL, and v16-v19 packaging/RelaxNG checks"
  "Workflow trigger & secret-scan guards"
  "Golden corpus (legacy streams imported in strict mode and judged)"
)

usage_error() {
  echo "ERROR: $1" >&2
  echo "Usage: bash scripts/verify.sh [--rust-only] [--from <step> | --only <step>], <step> = 1-${STEP_COUNT} or ${STEP_SLUGS[*]:1}" >&2
  exit 2
}

resolve_step() {
  local wanted="$1"
  if [[ "$wanted" =~ ^[0-9]+$ ]]; then
    if ((wanted >= 1 && wanted <= STEP_COUNT)); then
      echo "$wanted"
      return 0
    fi
    return 1
  fi
  local i
  for ((i = 1; i <= STEP_COUNT; i++)); do
    if [ "${STEP_SLUGS[$i]}" = "$wanted" ]; then
      echo "$i"
      return 0
    fi
  done
  return 1
}

RUST_ONLY=false
FROM_RAW="${VERIFY_FROM:-1}"
ONLY_RAW=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --rust-only) RUST_ONLY=true ;;
    --from)
      [ "$#" -ge 2 ] || usage_error "--from needs a step number or name"
      FROM_RAW="$2"
      shift
      ;;
    --from=*) FROM_RAW="${1#--from=}" ;;
    --only)
      [ "$#" -ge 2 ] || usage_error "--only needs a step number or name"
      ONLY_RAW="$2"
      shift
      ;;
    --only=*) ONLY_RAW="${1#--only=}" ;;
    *) usage_error "unknown argument: $1" ;;
  esac
  shift
done

FROM_STEP="$(resolve_step "$FROM_RAW")" || usage_error "unknown step: $FROM_RAW"
ONLY_STEP=0
if [ -n "$ONLY_RAW" ]; then
  ((FROM_STEP == 1)) || usage_error "--only and --from exclude each other"
  ONLY_STEP="$(resolve_step "$ONLY_RAW")" || usage_error "unknown step: $ONLY_RAW"
fi

CURRENT_STEP=0
MUSL_CC_TMPDIR=""

GIT_DIR_PATH="$(git rev-parse --absolute-git-dir 2>/dev/null || true)"
PASS_FILE=""
if [ -n "$GIT_DIR_PATH" ]; then
  PASS_FILE="${GIT_DIR_PATH}/verify-pass"
  # A stale record must not vouch for the tree this run is about to check.
  rm -f "$PASS_FILE"
fi

if [ "${CI:-}" != "true" ] && [ "${VERIFY_NO_LOCK:-}" != "1" ] && [ -n "$GIT_DIR_PATH" ] && command -v flock >/dev/null 2>&1; then
  LOCK_FILE="$(cd "$(git rev-parse --git-common-dir)" && pwd)/verify.lock"
  exec 9>"$LOCK_FILE"
  if ! flock -n 9; then
    echo "==> Another verify.sh run holds ${LOCK_FILE}; waiting for it to finish (VERIFY_NO_LOCK=1 skips the wait)."
    flock 9
  fi
fi

# Local runs cap build and test parallelism: several worktrees building at full width
# exhausted RAM and swap. An explicit value in the environment wins.
if [ "${CI:-}" != "true" ]; then
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
  export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

  # Each worktree's target/ takes about 5 GB; a full disk fails mid-build.
  MIN_FREE_GB="${VERIFY_MIN_FREE_GB:-20}"
  free_gb="$(df -Pk . | awk 'NR==2 {print int($4 / 1048576)}')"
  if [ -n "$free_gb" ] && [ "$free_gb" -lt "$MIN_FREE_GB" ]; then
    echo "ERROR: ${free_gb} GB free on this disk, below ${MIN_FREE_GB} GB (VERIFY_MIN_FREE_GB)." >&2
    echo "Free space with: bash .claude/scripts/clean-merged-worktrees.sh <integration-ref> --remove" >&2
    exit 1
  fi
fi

on_exit() {
  local status=$?
  if [ -n "$MUSL_CC_TMPDIR" ] && [ -d "$MUSL_CC_TMPDIR" ]; then
    rm -rf "$MUSL_CC_TMPDIR"
  fi
  if [ "$status" -ne 0 ] && [ "$CURRENT_STEP" -gt 0 ]; then
    local resume_args=(--from "${STEP_SLUGS[$CURRENT_STEP]}")
    if ((ONLY_STEP > 0)); then
      resume_args=(--only "${STEP_SLUGS[$CURRENT_STEP]}")
    fi
    if [ "$RUST_ONLY" = true ]; then
      resume_args=(--rust-only "${resume_args[@]}")
    fi
    echo "" >&2
    echo "FAILED at step ${CURRENT_STEP}/${STEP_COUNT}: ${STEP_TITLES[$CURRENT_STEP]} (exit ${status})" >&2
    echo "Resume after fixing with: bash scripts/verify.sh ${resume_args[*]}" >&2
  fi
}
trap on_exit EXIT

# Announces step $1 and returns 0 when it must run, 1 when --from or --only skips it.
step() {
  local n="$1"
  if ((ONLY_STEP > 0 && n != ONLY_STEP)); then
    return 1
  fi
  if ((n < FROM_STEP)); then
    echo "==> ${n}/${STEP_COUNT} ${STEP_TITLES[$n]} [${STEP_SLUGS[$n]}] (skipped: --from ${FROM_RAW})"
    return 1
  fi
  CURRENT_STEP="$n"
  echo "==> ${n}/${STEP_COUNT} ${STEP_TITLES[$n]} [${STEP_SLUGS[$n]}]"
  return 0
}

if step 1; then
  cargo fmt --all -- --check
fi

# The policy scripts take about a second, so they run before the first cargo build.
if step 2; then
  bash scripts/check-open-core-boundary.sh
  bash scripts/check-types-send.sh
  bash scripts/check-test-hygiene.sh
  bash scripts/check-cargo-profiles.sh
fi

if step 3; then
  cargo clippy --workspace --all-targets --all-features -- -D warnings
fi

check_pg17_reachable() {
  local pg_url="${ZETIK_HUB_TEST_DATABASE_URL:-postgres://zetik:zetik@127.0.0.1:55432/zetik}"
  local host_port="${pg_url#*@}"
  host_port="${host_port%%/*}"
  local pg_host="${host_port%%:*}"
  local pg_port="${host_port#*:}"
  if [ "$pg_port" = "$host_port" ] || [ -z "$pg_port" ]; then
    pg_port=5432
  fi

  if (exec 3<>"/dev/tcp/${pg_host}/${pg_port}") 2>/dev/null; then
    exec 3>&-
    return 0
  fi

  if [ "${CI:-}" != "true" ] && [ "$pg_host" = "127.0.0.1" ] && [ "$pg_port" = "55432" ] && command -v docker >/dev/null 2>&1; then
    if docker ps -a --format '{{.Names}}' 2>/dev/null | grep -qx 'zetik-pg17-test'; then
      echo "    Starting stopped local PostgreSQL 17 test container (zetik-pg17-test)..."
      docker start zetik-pg17-test >/dev/null
      local attempt
      for attempt in 1 2 3 4 5 6 7 8 9 10; do
        if (exec 3<>"/dev/tcp/${pg_host}/${pg_port}") 2>/dev/null; then
          exec 3>&-
          return 0
        fi
        sleep 1
      done
    fi
  fi

  echo "ERROR: PostgreSQL 17 is not reachable at ${pg_host}:${pg_port} (from ZETIK_HUB_TEST_DATABASE_URL)." >&2
  echo "Start the local test container with:" >&2
  echo "  docker run -d --name zetik-pg17-test -e POSTGRES_USER=zetik -e POSTGRES_PASSWORD=zetik -e POSTGRES_DB=zetik -p 127.0.0.1:55432:5432 postgres:17-alpine" >&2
  exit 1
}

if step 4; then
  check_pg17_reachable
  cargo test --workspace --all-features
fi

if step 5; then
  cargo test --doc --workspace
fi

if step 6; then
  cargo deny check advisories bans licenses sources
fi

configure_musl_cc() {
  local arch="$1"
  local env_cc="CC_${arch}_unknown_linux_musl"
  local env_ar="AR_${arch}_unknown_linux_musl"
  if [ -n "${!env_cc:-}" ]; then
    return 0
  fi
  if command -v "${arch}-linux-musl-gcc" >/dev/null 2>&1; then
    return 0
  fi
  if [ "$arch" = "x86_64" ] && command -v musl-gcc >/dev/null 2>&1; then
    export "${env_cc}=musl-gcc"
    return 0
  fi
  if command -v zig >/dev/null 2>&1; then
    if [ -z "$MUSL_CC_TMPDIR" ]; then
      MUSL_CC_TMPDIR="$(mktemp -d)"
    fi
    local wrapper="${MUSL_CC_TMPDIR}/zig-cc-${arch}-musl.sh"
    cat >"$wrapper" <<WRAPPER_EOF
#!/usr/bin/env bash
args=()
for arg in "\$@"; do
  case "\$arg" in
    --target=${arch}-unknown-linux-musl) args+=("-target" "${arch}-linux-musl") ;;
    *) args+=("\$arg") ;;
  esac
done
exec zig cc "\${args[@]}"
WRAPPER_EOF
    chmod +x "$wrapper"
    export "${env_cc}=${wrapper}"
    export "${env_ar}=zig ar"
  fi
}

if step 7; then
  configure_musl_cc x86_64
  configure_musl_cc aarch64
  cargo check --workspace --target x86_64-unknown-linux-musl
  cargo check --workspace --target aarch64-unknown-linux-musl
  bash scripts/build-wasm-crates.sh
fi

# A fresh worktree has no node_modules. Installing from the shared pnpm store
# hardlinks packages, so it is fast and cheap on disk, and the frontend and E2E
# steps never pass by being skipped.
ensure_node_modules() {
  if [ ! -d node_modules ]; then
    echo "    node_modules missing: pnpm install --frozen-lockfile"
    pnpm install --frozen-lockfile
  fi
}

if step 8; then
  if [ "$RUST_ONLY" = true ]; then
    echo "    Skipped (--rust-only)"
  else
    ensure_node_modules
    pnpm build:wasm
    pnpm lint
    pnpm typecheck
    pnpm test
    VITE_STUDIO_URL=http://127.0.0.1:4173/ pnpm build
    echo "    Checking air-gap bundle hygiene (zero external CDN/font/script links)"
    bash scripts/check-airgap-bundles.sh
  fi
fi

if step 9; then
  if [ "$RUST_ONLY" = true ]; then
    echo "    Skipped (--rust-only)"
  else
    ensure_node_modules
    check_pg17_reachable
    pnpm build:edge-bins
    pnpm build:hub-bin
    pnpm exec playwright test
  fi
fi

if step 10; then
  for addon in odoo_zetik_print odoo_zetik_print_delivery odoo_zetik_print_mrp odoo_zetik_print_barcode; do
    if [ -d "addons/${addon}/tests" ]; then
      echo "    Python unit tests: ${addon}"
      if command -v pytest >/dev/null 2>&1; then
        python3 -m pytest -q "addons/${addon}/tests"/test_unit_*.py
      else
        python3 -m unittest discover -s "addons/${addon}/tests" -p "test_unit_*.py" -v
      fi
    fi
  done
  if command -v node >/dev/null 2>&1; then
    echo "    JS/OWL pure-logic tests (node --test)"
    node --test addons/*/tests_js/*.mjs
  else
    echo "    Note: node not installed; skipping addons/*/tests_js/*.mjs"
  fi
fi

if step 11; then
  if grep -rnE '^[[:space:]]*pull_request_target:' .github/workflows/; then
    echo "ERROR: pull_request_target trigger is disallowed in .github/workflows/" >&2
    exit 1
  fi
  GITLEAKS_BIN="$(command -v gitleaks || true)"
  if [ -z "$GITLEAKS_BIN" ] && [ -x "$HOME/.local/bin/gitleaks" ]; then
    GITLEAKS_BIN="$HOME/.local/bin/gitleaks"
  fi
  if [ -n "$GITLEAKS_BIN" ]; then
    "$GITLEAKS_BIN" git --redact --log-opts="origin/main..HEAD"
  else
    echo "    Note: gitleaks not installed locally; PR Hygiene CI runs gitleaks on pull requests."
  fi
fi

if step 12; then
  cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture
fi

CURRENT_STEP=0
if ((FROM_STEP == 1 && ONLY_STEP == 0)) && [ -n "$PASS_FILE" ]; then
  tree_state=clean
  if [ -n "$(git status --porcelain 2>/dev/null)" ]; then
    tree_state=dirty
  fi
  scope=full
  if [ "$RUST_ONLY" = true ]; then
    scope=rust-only
  fi
  echo "$(git rev-parse HEAD) ${scope} ${tree_state}" >"$PASS_FILE"
fi
if ((ONLY_STEP > 0)); then
  echo "STEP PASSED: ${STEP_TITLES[$ONLY_STEP]} [${STEP_SLUGS[$ONLY_STEP]}]. The other steps did not run."
elif ((FROM_STEP > 1)); then
  echo "ALL CHECKS PASSED (steps ${FROM_STEP}-${STEP_COUNT}; earlier steps skipped by --from)."
else
  echo "ALL CHECKS PASSED."
fi
