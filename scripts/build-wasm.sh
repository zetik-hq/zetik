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
FORCE_BUILD=false
for arg in "$@"; do
  case "$arg" in
    --dev) PROFILE_FLAG="--dev" ;;
    --release) PROFILE_FLAG="--release" ;;
    --force) FORCE_BUILD=true ;;
    *)
      echo "ERROR: unknown argument: $arg (supported: --dev, --release, --force)" >&2
      exit 2
      ;;
  esac
done

mkdir -p "${OUT_DIR}"

STAMP_FILE="${OUT_DIR}/.wasm-build.sha256"
compute_fingerprint() {
  {
    echo "profile=${PROFILE_FLAG}"
    wasm-pack --version
    rustc --version
    (
      cd "${REPO_ROOT}"
      LC_ALL=C find Cargo.toml Cargo.lock crates \
        -type f \( -name '*.rs' -o -name 'Cargo.toml' -o -name 'Cargo.lock' -o -name '*.ttf' -o -name '*.otf' -o -name '*.svg' \) \
        | sort \
        | xargs sha256sum
    )
  } | sha256sum | awk '{print $1}'
}

CURRENT_FP="$(compute_fingerprint)"
if [ "${FORCE_BUILD}" = false ] \
  && [ -f "${OUT_DIR}/zetik_wasm_bg.wasm" ] \
  && [ -f "${OUT_DIR}/zetik_wasm.js" ] \
  && [ -f "${STAMP_FILE}" ] \
  && [ "$(cat "${STAMP_FILE}")" = "${CURRENT_FP}" ]; then
  echo "zetik-wasm bindings up to date (${PROFILE_FLAG}); skipping wasm-pack rebuild (pass --force to rebuild)."
  exit 0
fi

wasm-pack build "${REPO_ROOT}/crates/zetik-wasm" \
  "${PROFILE_FLAG}" \
  --target web \
  --out-name zetik_wasm \
  --out-dir "${OUT_DIR}"

# Remove wasm-pack's generated package.json so pnpm workspace does not treat pkg/ as a separate package.
rm -f "${OUT_DIR}/package.json" "${OUT_DIR}/.gitignore"
printf '%s\n' "${CURRENT_FP}" > "${STAMP_FILE}"
