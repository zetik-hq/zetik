#!/usr/bin/env bash
set -euo pipefail

# Lints the Zetik OS image scripts (os/) without building an image.
#
# 1. Every script parses (bash -n) and is executable.
# 2. shellcheck reports nothing. Without shellcheck the check fails in CI and
#    falls back to the parse check locally.
#
# The recipe files and the packager are checked by the zetik-os Rust tests
# (os_recipes.rs, package_script.rs). Image builds stay out of this gate
# (ADR-0002).

cd "$(dirname "$0")/.."

SCRIPTS=(
  os/scripts/build.sh
  os/scripts/elf-arch.sh
  os/scripts/package.sh
  os/scripts/build-in-container.sh
  os/scripts/check-artifacts.sh
  os/scripts/qemu-smoke.sh
  os/scripts/local-smoke.sh
  os/mkosi/mkosi.postinst.chroot
  os/mkosi/mkosi.extra/usr/lib/zetik/var-setup.sh
  scripts/check-os-recipes.sh
  scripts/musl-cc.sh
)

failed=0

for script in "${SCRIPTS[@]}"; do
  if [ ! -f "$script" ]; then
    echo "ERROR: ${script}: missing" >&2
    failed=1
    continue
  fi
  if [ ! -x "$script" ]; then
    echo "ERROR: ${script}: not executable" >&2
    failed=1
  fi
  if ! bash -n "$script"; then
    echo "ERROR: ${script}: does not parse" >&2
    failed=1
  fi
done

if command -v shellcheck >/dev/null 2>&1; then
  if ! shellcheck --shell=bash --severity=style "${SCRIPTS[@]}"; then
    failed=1
  fi
elif [ "${CI:-}" = "true" ]; then
  echo "ERROR: shellcheck is not installed" >&2
  failed=1
else
  echo "WARNING: shellcheck is not installed; only the parse check ran" >&2
fi

if [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "OS recipe scripts OK (${#SCRIPTS[@]} files)"
