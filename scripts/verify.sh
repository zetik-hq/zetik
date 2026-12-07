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
fi

echo "==> 9/9 Workflow trigger guard (no pull_request_target)"
if grep -rnE '^[[:space:]]*pull_request_target:' .github/workflows/; then
  echo "ERROR: pull_request_target trigger is disallowed in .github/workflows/" >&2
  exit 1
fi

echo "ALL CHECKS PASSED."
