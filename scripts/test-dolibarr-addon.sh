#!/usr/bin/env bash
set -euo pipefail

# Offline verification for addons/dolibarr_zetik_print:
# 1. Recursive `php -l` syntax lint across every `.php` file in the addon.
# 2. Zero-dependency pure-PHP unit test suite (stubbing DolibarrModules/DolibarrTriggers).
#
# Uses local `php` when installed on PATH, otherwise falls back to Docker `php:8.3-cli`.

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
ADDON_REL="addons/dolibarr_zetik_print"
ADDON_DIR="${ROOT_DIR}/${ADDON_REL}"

if [ ! -d "$ADDON_DIR" ]; then
  echo "ERROR: ${ADDON_DIR} not found" >&2
  exit 1
fi

run_php_checks() {
  local runner="$1"
  local php_files=()
  while IFS= read -r rel_file; do
    [ -n "$rel_file" ] && php_files+=("$rel_file")
  done < <(cd "$ROOT_DIR" && find "$ADDON_REL" -type f -name '*.php' | sort)

  if [ "${#php_files[@]}" -eq 0 ]; then
    echo "ERROR: no .php files found under ${ADDON_REL}" >&2
    exit 1
  fi

  if [ "$runner" = "local" ]; then
    echo "    Dolibarr PHP lint (${#php_files[@]} files, local php)"
    local f
    for f in "${php_files[@]}"; do
      php -d display_errors=1 -d error_reporting=E_ALL -l "${ROOT_DIR}/${f}" >/dev/null
    done
    echo "    Dolibarr pure-PHP unit tests (local php)"
    php -d display_errors=1 -d error_reporting=E_ALL "${ROOT_DIR}/${ADDON_REL}/tests/run_tests.php"
  else
    echo "    Dolibarr PHP lint + unit tests (${#php_files[@]} files, docker php:8.3-cli fallback)"
    docker run --rm -v "${ROOT_DIR}:/work" -w /work php:8.3-cli sh -eu -c '
      for f in $(find addons/dolibarr_zetik_print -type f -name "*.php" | sort); do
        php -d display_errors=1 -d error_reporting=E_ALL -l "$f" >/dev/null
      done
      php -d display_errors=1 -d error_reporting=E_ALL addons/dolibarr_zetik_print/tests/run_tests.php
    '
  fi
}

if command -v php >/dev/null 2>&1; then
  run_php_checks local
elif command -v docker >/dev/null 2>&1; then
  run_php_checks docker
else
  echo "ERROR: neither 'php' nor 'docker' is installed; cannot verify ${ADDON_REL}." >&2
  exit 1
fi

echo "    Dolibarr deterministic ZIP packager unit tests (python3)"
python3 -m unittest -v "${ROOT_DIR}/${ADDON_REL}/tests/test_unit_packaging_determinism.py"
