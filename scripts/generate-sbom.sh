#!/usr/bin/env bash
set -euo pipefail

# Regenerates the CycloneDX 1.6 SBOM that zetik-compliance embeds at build time
# (crates/enterprise/zetik-compliance/sbom/zetik.cdx.json).
#
# Run it after any change to Cargo.lock or pnpm-lock.yaml, once
# `pnpm install --frozen-lockfile` has populated node_modules: npm licenses are
# read from the node_modules/.pnpm store and Rust licenses from `cargo metadata`.
# Pass --check to fail on drift instead of writing, and --node-modules DIR to
# read another checkout's store.

cd "$(dirname "$0")/.."

cargo run --quiet --locked -p zetik-compliance --bin zetik-sbom -- --workspace "$PWD" "$@"
