#!/usr/bin/env bash
set -euo pipefail

# Test hygiene guard (M-INTEGRATION-TESTS and deterministic tests).
#
# 1. Behavioral tests live under tests/ and use the public API. A #[cfg(test)]
#    block under src/ is allowed only for the files listed below, which test a
#    private seam that has no public equivalent.
# 2. Tests wait on a condition (channel, notify, polling helper with a deadline),
#    not on a fixed sleep. The files listed below predate this guard.
#
# Shrink the lists when a file is cleaned up. Extend them only with a reason in
# the pull request description.

cd "$(dirname "$0")/.."

INLINE_TEST_ALLOWLIST=(
  crates/zetik-edge/src/bin/zetik-edge.rs
  crates/zetik-edge/src/rfid.rs
  crates/zetik-edge/src/rfid_dispatch.rs
  crates/zetik-edge/src/rfid_reconcile.rs
  crates/zetik-edge/src/shadow_certificate_pdf.rs
  crates/zetik-render/src/barcode/linear.rs
  crates/zetik-spool/src/sim_rfid.rs
)

SLEEP_ALLOWLIST=(
  crates/zetik-edge/tests/auto_print_weighing.rs
  crates/zetik-edge/tests/cloud_tunnel.rs
  crates/zetik-edge/tests/mqtt_uns_bridge.rs
  crates/zetik-edge/tests/scale_drivers.rs
  crates/zetik-edge/tests/shadow_campaign.rs
  crates/zetik-edge/tests/watched_folders.rs
)

contains() {
  local needle="$1"
  shift
  local item
  for item in "$@"; do
    [ "$item" = "$needle" ] && return 0
  done
  return 1
}

failed=0

while IFS= read -r file; do
  [ -n "$file" ] || continue
  if ! contains "$file" "${INLINE_TEST_ALLOWLIST[@]}"; then
    echo "ERROR: ${file}: #[cfg(test)] under src/. Move the test to the crate's tests/ directory and use the public API." >&2
    failed=1
  fi
done < <(grep -rlE '^[[:space:]]*#\[cfg\(test\)\]' --include='*.rs' crates | grep '/src/' | sort)

while IFS= read -r file; do
  [ -n "$file" ] || continue
  if ! contains "$file" "${SLEEP_ALLOWLIST[@]}"; then
    echo "ERROR: ${file}: fixed sleep in a test. Wait on a condition with a deadline instead." >&2
    failed=1
  fi
done < <(grep -rlE '(thread|time)::sleep\(' --include='*.rs' crates | grep -E '/(tests|benches)/' | sort)

for file in "${INLINE_TEST_ALLOWLIST[@]}" "${SLEEP_ALLOWLIST[@]}"; do
  if [ ! -f "$file" ]; then
    echo "ERROR: ${file} is on an allowlist in scripts/check-test-hygiene.sh but no longer exists. Remove the entry." >&2
    failed=1
  fi
done

if [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "    Test hygiene: OK"
