#!/usr/bin/env bash
set -euo pipefail

# Refuses to go on when a web interface that a daemon embeds is not built.
#
# rust-embed copies apps/<ui>/dist into the daemon at compile time. When that
# directory is missing, the daemon still compiles and serves a fallback page
# instead of the interface. Run this before cargo builds a binary to ship.
#
# Usage:
#   scripts/check-ui-dist.sh <ui> [<ui>...]     e.g. edge-ui station

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if [ "$#" -eq 0 ]; then
  echo "ERROR: name at least one web interface, e.g. edge-ui" >&2
  exit 2
fi

missing=0
for ui in "$@"; do
  if [ ! -f "${REPO_ROOT}/apps/${ui}/dist/index.html" ]; then
    echo "ERROR: apps/${ui}/dist/index.html is missing; build it first: pnpm --filter @zetik/${ui} build" >&2
    missing=1
  fi
done
exit "$missing"
