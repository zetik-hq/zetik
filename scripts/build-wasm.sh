#!/usr/bin/env bash
set -euo pipefail

# Build the browser Wasm modules into packages/wasm-client/pkg as web ES modules:
#   zetik-wasm         pkg/zetik_wasm.js
#   zetik-decode-wasm  pkg/decode/zetik_decode_wasm.js
# The decoder is a separate module, so that a page downloads it only when it reads an image.
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${REPO_ROOT}/packages/wasm-client/pkg"
DECODE_OUT_DIR="${OUT_DIR}/decode"

if ! command -v wasm-pack >/dev/null 2>&1; then
  echo "ERROR: wasm-pack is required to build the Wasm modules (install via: cargo install wasm-pack)" >&2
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
  && [ -f "${DECODE_OUT_DIR}/zetik_decode_wasm_bg.wasm" ] \
  && [ -f "${DECODE_OUT_DIR}/zetik_decode_wasm.js" ] \
  && [ -f "${STAMP_FILE}" ] \
  && [ "$(cat "${STAMP_FILE}")" = "${CURRENT_FP}" ]; then
  echo "Wasm modules up to date (${PROFILE_FLAG}); skipping wasm-pack rebuild (pass --force to rebuild)."
  exit 0
fi

build_module() {
  local crate="$1" out_name="$2" out_dir="$3"
  wasm-pack build "${REPO_ROOT}/crates/${crate}" \
    "${PROFILE_FLAG}" \
    --target web \
    --out-name "${out_name}" \
    --out-dir "${out_dir}"

  # Remove wasm-pack's generated package.json so pnpm workspace does not treat pkg/ as a separate package.
  rm -f "${out_dir}/package.json" "${out_dir}/.gitignore"
}

build_module zetik-wasm zetik_wasm "${OUT_DIR}"
build_module zetik-decode-wasm zetik_decode_wasm "${DECODE_OUT_DIR}"
printf '%s\n' "${CURRENT_FP}" > "${STAMP_FILE}"
