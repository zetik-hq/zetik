#!/usr/bin/env bash
set -euo pipefail

# Cargo profile guard.
#
# Per-package optimization overrides belong in [profile.dev.package.*]. The `test`
# profile inherits from `dev`, so those overrides cover unit tests too. An override
# under [profile.test.package.*] skips the debug binaries that `cargo build` makes
# for the Playwright E2E suite (pnpm build:hub-bin, build:edge-bins), and those
# binaries then run slow enough to break time budgets such as the Hub IQ.

cd "$(dirname "$0")/.."

failed=0
while IFS= read -r hit; do
  [ -n "$hit" ] || continue
  echo "ERROR: ${hit}: per-package override under [profile.test]. Move it to [profile.dev.package.<name>]; the test profile inherits it." >&2
  failed=1
done < <(grep -rnE '^[[:space:]]*\[profile\.test\.package\.' --include='Cargo.toml' . 2>/dev/null | grep -v '/target/' || true)

if [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "    Cargo profiles: OK"
