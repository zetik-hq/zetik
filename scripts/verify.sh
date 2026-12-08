#!/usr/bin/env bash
set -euo pipefail

# Complete local mirror of the GitHub Actions CI pipeline.
# Pass `--rust-only` to skip frontend pnpm checks in Rust-only worktrees.

RUST_ONLY=false
for arg in "$@"; do
  case "$arg" in
    --rust-only) RUST_ONLY=true ;;
    *)
      echo "ERROR: unknown argument: $arg (supported: --rust-only)" >&2
      exit 2
      ;;
  esac
done

echo "==> 1/9 Rust formatting"
cargo fmt --all -- --check

echo "==> 2/9 Clippy (zero warnings)"
cargo clippy --workspace --all-targets --all-features -- -D warnings

echo "==> 3/9 Unit & integration tests"
cargo test --workspace --all-features

echo "==> 4/9 Doc tests"
cargo test --doc --workspace

echo "==> 5/9 cargo-deny (advisories, bans, licenses, sources)"
cargo deny check advisories bans licenses sources

echo "==> 6/9 Open Core boundary & no-float guards"
bash scripts/check-open-core-boundary.sh

echo "==> 7/9 Cross-compile targets (musl x86_64/aarch64 + wasm32)"
MUSL_CC_TMPDIR=""
cleanup_musl_cc() {
  if [ -n "$MUSL_CC_TMPDIR" ] && [ -d "$MUSL_CC_TMPDIR" ]; then
    rm -rf "$MUSL_CC_TMPDIR"
  fi
}
trap cleanup_musl_cc EXIT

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

configure_musl_cc x86_64
configure_musl_cc aarch64
cargo check --workspace --target x86_64-unknown-linux-musl
cargo check --workspace --target aarch64-unknown-linux-musl
cargo build --target wasm32-unknown-unknown \
  -p zetik-crypto \
  -p zetik-ir \
  -p zetik-gs1 \
  -p zetik-expr \
  -p zetik-render \
  -p zetik-backends \
  -p zetik-wasm

echo "==> 8/9 Frontend wasm build, lint, typecheck, tests & build (pnpm)"
if [ "$RUST_ONLY" = true ]; then
  echo "    Skipped (--rust-only)"
elif [ "${CI:-}" != "true" ] && [ -f .git ] && [ ! -d node_modules ]; then
  echo "    Skipped (secondary git worktree without node_modules; run from main checkout or install deps to check frontend)"
else
  pnpm build:wasm
  pnpm lint
  pnpm typecheck
  pnpm test
  pnpm build
  echo "    Checking air-gap bundle hygiene (zero external CDN/font/script links)"
  if grep -rnE '(fonts\.googleapis\.com|fonts\.gstatic\.com|cdn\.jsdelivr\.net|unpkg\.com|cdnjs\.cloudflare\.com|esm\.sh|googletagmanager\.com)' apps/studio/dist apps/web-portal/dist apps/edge-ui/dist; then
    echo "ERROR: external CDN/font URL detected in built frontend bundles" >&2
    exit 1
  fi
  if grep -rnE '<(script|link)[^>]+(src|href)=["'\'']https?://' apps/studio/dist apps/web-portal/dist apps/edge-ui/dist --include='*.html'; then
    echo "ERROR: external script or stylesheet tag detected in built HTML" >&2
    exit 1
  fi
fi

echo "==> 9/9 Workflow trigger & secret-scan guards"
if grep -rnE '^[[:space:]]*pull_request_target:' .github/workflows/; then
  echo "ERROR: pull_request_target trigger is disallowed in .github/workflows/" >&2
  exit 1
fi
if command -v gitleaks >/dev/null 2>&1; then
  gitleaks git --redact --log-opts="origin/main..HEAD"
else
  echo "    Note: gitleaks not installed locally; PR Hygiene CI runs gitleaks on pull requests."
fi

echo "ALL CHECKS PASSED."
