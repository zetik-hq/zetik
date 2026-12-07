#!/usr/bin/env bash
set -euo pipefail

# Build zetik-wasm into packages/wasm-client/pkg as web ES modules.
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${REPO_ROOT}/packages/wasm-client/pkg"

if ! command -v wasm-pack >/dev/null 2>&1; then
  echo "ERROR: wasm-pack is required to build zetik-wasm (install via: cargo install wasm-pack)" >&2
  exit 1
fi

PROFILE_FLAG="--release"
for arg in "$@"; do
  case "$arg" in
    --dev) PROFILE_FLAG="--dev" ;;
    --release) PROFILE_FLAG="--release" ;;
    *)
      echo "ERROR: unknown argument: $arg (supported: --dev, --release)" >&2
      exit 2
      ;;
  esac
done

mkdir -p "${OUT_DIR}"

wasm-pack build "${REPO_ROOT}/crates/zetik-wasm" \
  "${PROFILE_FLAG}" \
  --target web \
  --out-name zetik_wasm \
  --out-dir "${OUT_DIR}"

# Remove wasm-pack's generated package.json so pnpm workspace does not treat pkg/ as a separate package.
rm -f "${OUT_DIR}/package.json" "${OUT_DIR}/.gitignore"
