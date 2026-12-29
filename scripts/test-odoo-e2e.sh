#!/usr/bin/env bash
# Install the packaged Odoo modules on a real Odoo and print from it, with PostgreSQL 16,
# zetik-edge, and a TCP 9100 printer simulator.
# Usage: scripts/test-odoo-e2e.sh [version]   (one version of erp_store_assets.py, such as 19.0; default: 18.0)
#
# Needs Docker, a Rust toolchain (or ZETIK_EDGE_BIN), Python 3 with lxml, and the pnpm
# dependencies with Playwright Chromium.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HARNESS_DIR="${REPO_ROOT}/docker/odoo18-e2e"
MAX_INSTALL_SECONDS=300
ODOO_RELEASE="${1-18.0}"

# One line per released version: "18.0 module module ...".
# odoo_zetik_print_barcode is left out: it depends on an Odoo Enterprise module.
RELEASED="$(python3 -c '
import sys
sys.path.insert(0, sys.argv[1])
from erp_store_assets import ODOO_MODULES_BY_MAJOR
for major, modules in ODOO_MODULES_BY_MAJOR.items():
    print(f"{major}.0", *(module for module in modules if module != "odoo_zetik_print_barcode"))
' "${REPO_ROOT}/scripts")"
MODULES=()
SUPPORTED=""
while read -r release modules; do
  SUPPORTED="${SUPPORTED:+${SUPPORTED}, }${release}"
  if [ "${release}" = "${ODOO_RELEASE}" ]; then
    read -r -a MODULES <<<"${modules}"
  fi
done <<<"${RELEASED}"
if [ "$#" -gt 1 ] || [ "${#MODULES[@]}" -eq 0 ]; then
  echo "ERROR: expected one Odoo version among ${SUPPORTED}; got: '$*'" >&2
  exit 2
fi
MAJOR="${ODOO_RELEASE%.0}"
IMAGE="odoo:${ODOO_RELEASE}"

# Two versions can run at the same time on one machine (a CI matrix shares its run id).
export COMPOSE_FILE="${HARNESS_DIR}/docker-compose.yml"
export COMPOSE_PROJECT_NAME="${ZETIK_ODOO_E2E_PROJECT:-zetik-odoo-e2e-${GITHUB_RUN_ID:-local}}-${MAJOR}"
export ZETIK_ODOO_VERSION="${ODOO_RELEASE}"

WORK_DIR="$(mktemp -d)"
export ZETIK_ODOO_ADDONS_DIR="${WORK_DIR}/addons"
export ZETIK_E2E_RECORDS="${WORK_DIR}/records.json"
STACK_STARTED=""

cleanup() {
  local status=$?
  if [ -n "${STACK_STARTED}" ]; then
    if [ "${status}" -ne 0 ]; then
      docker compose logs --tail 80 odoo zetik-edge || true
    fi
    echo "==> Tearing down Docker Compose stack (${COMPOSE_PROJECT_NAME})"
    docker compose down -v --remove-orphans >/dev/null 2>&1 || true
  fi
  rm -r "${WORK_DIR}"
}
trap cleanup EXIT

echo "==> 1/6 Packaging the modules for Odoo ${ODOO_RELEASE}"
python3 "${REPO_ROOT}/scripts/package-odoo-addons.py" --output "${WORK_DIR}/packages" --versions "${MAJOR}"
mkdir "${ZETIK_ODOO_ADDONS_DIR}"
for module in "${MODULES[@]}"; do
  mv "${WORK_DIR}/packages/odoo-${MAJOR}/${module}" "${ZETIK_ODOO_ADDONS_DIR}/"
done
# Odoo runs as another user in its container, and `mktemp -d` is private to this one.
chmod -R a+rX "${WORK_DIR}"

if [ -z "${ZETIK_EDGE_BIN:-}" ]; then
  echo "==> 2/6 Building zetik-edge"
  if [ -n "${ZETIK_EDGE_CARGO_TARGET:-}" ]; then
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --target "${ZETIK_EDGE_CARGO_TARGET}" -p zetik-edge --bin zetik-edge
    ZETIK_EDGE_BIN="${REPO_ROOT}/target/${ZETIK_EDGE_CARGO_TARGET}/debug/zetik-edge"
  else
    cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" -p zetik-edge --bin zetik-edge
    ZETIK_EDGE_BIN="${REPO_ROOT}/target/debug/zetik-edge"
  fi
else
  echo "==> 2/6 Using ${ZETIK_EDGE_BIN}"
fi
export ZETIK_EDGE_BIN

echo "==> 3/6 Starting PostgreSQL, the printer simulator, and zetik-edge"
# Outside the timed installation: the first run on a machine downloads the image.
docker image inspect "${IMAGE}" >/dev/null 2>&1 || docker pull "${IMAGE}"
echo "    Image: $(docker image inspect -f '{{join .RepoDigests " "}}' "${IMAGE}")"
echo "    Release: $(docker run --rm --entrypoint odoo "${IMAGE}" --version)"
docker compose down -v --remove-orphans >/dev/null 2>&1 || true
STACK_STARTED=1
# Two branches can also run the same version at the same time, so no port is fixed.
FREE_PORTS="$(python3 "${HARNESS_DIR}/free_ports.py" 3)"
read -r odoo_port edge_port printer_port <<<"${FREE_PORTS}"
export ODOO_HOST_PORT="${ODOO_HOST_PORT:-${odoo_port}}"
export ZETIK_EDGE_HOST_PORT="${ZETIK_EDGE_HOST_PORT:-${edge_port}}"
export PRINTER_SIM_HTTP_PORT="${PRINTER_SIM_HTTP_PORT:-${printer_port}}"
echo "    Ports: Odoo ${ODOO_HOST_PORT}, zetik-edge ${ZETIK_EDGE_HOST_PORT}, printer simulator ${PRINTER_SIM_HTTP_PORT}"
docker compose up -d postgres printer-sim zetik-edge

MODULE_LIST="$(IFS=,; echo "${MODULES[*]}")"
echo "==> 4/6 Installing ${MODULE_LIST} on a clean Odoo ${ODOO_RELEASE} database (limit: ${MAX_INSTALL_SECONDS}s)"
INSTALL_START="${SECONDS}"
docker compose run --rm --no-deps odoo \
  odoo \
  --db_host=postgres \
  --db_user=odoo \
  --db_password=odoo_e2e_password \
  --database=zetik_e2e \
  --addons-path=/usr/lib/python3/dist-packages/odoo/addons,/mnt/extra-addons \
  -i "${MODULE_LIST}" \
  --without-demo=all \
  --stop-after-init \
  --log-level=warn
INSTALL_ELAPSED="$((SECONDS - INSTALL_START))"
echo "    Installed in ${INSTALL_ELAPSED}s"
if [ "${INSTALL_ELAPSED}" -ge "${MAX_INSTALL_SECONDS}" ]; then
  echo "ERROR: the installation took ${INSTALL_ELAPSED}s (limit: ${MAX_INSTALL_SECONDS}s)" >&2
  exit 1
fi

echo "==> 5/6 Running the print scenarios"
docker compose up -d odoo
PRINTER_SIM_IP="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(docker compose ps -q printer-sim)")"
export PRINTER_SIM_IP
export ODOO_URL="http://127.0.0.1:${ODOO_HOST_PORT}"
export ZETIK_EDGE_URL="http://127.0.0.1:${ZETIK_EDGE_HOST_PORT}"
export PRINTER_SIM_HTTP_URL="http://127.0.0.1:${PRINTER_SIM_HTTP_PORT}"
python3 "${HARNESS_DIR}/e2e_dod_runner.py"

echo "==> 6/6 Opening the module screens in a browser"
node "${HARNESS_DIR}/browser-checks.ts"

echo "==> Odoo ${ODOO_RELEASE} passed: installed in ${INSTALL_ELAPSED}s, ${SECONDS}s in total"
