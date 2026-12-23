#!/usr/bin/env bash
set -euo pipefail

# Builds every browser-compatible crate for wasm32-unknown-unknown.
#
# This list is the single source of truth: scripts/verify.sh and the CI
# cross-compile job both call this script, so a crate added here is checked in
# both places. Add a crate here when it must stay free of I/O and std-only APIs.

WASM_CRATES=(
  zetik-crypto
  zetik-ir
  zetik-gs1
  zetik-expr
  zetik-render
  zetik-backends
  zetik-migrate
  zetik-wasm
  zetik-decode-wasm
)

args=()
for crate in "${WASM_CRATES[@]}"; do
  args+=(-p "$crate")
done

cargo build --target wasm32-unknown-unknown "${args[@]}"
