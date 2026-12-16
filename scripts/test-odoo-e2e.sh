#!/usr/bin/env bash
set -euo pipefail

# End-to-End EPIC 1.7 Definition of Done runner against real Odoo 18 + PostgreSQL 16 + zetik-edge + TCP 9100 simulator.

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COMPOSE_FILE="${REPO_ROOT}/docker/odoo18-e2e/docker-compose.yml"
PROJECT_NAME="${ZETIK_ODOO_E2E_PROJECT:-zetik-odoo18-e2e-${GITHUB_RUN_ID:-local}}"
MAX_INSTALL_SECONDS=300

cleanup() {
  echo "==> Tearing down Docker Compose stack (${PROJECT_NAME})..."
  docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" down -v --remove-orphans >/dev/null 2>&1 || true
}
trap cleanup EXIT

echo "==> 1/4 Building zetik-edge binary"
if [ -n "${ZETIK_EDGE_CARGO_TARGET:-}" ]; then
  cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" --target "${ZETIK_EDGE_CARGO_TARGET}" -p zetik-edge --bin zetik-edge
  export ZETIK_EDGE_BIN="${REPO_ROOT}/target/${ZETIK_EDGE_CARGO_TARGET}/debug/zetik-edge"
else
  cargo build --manifest-path "${REPO_ROOT}/Cargo.toml" -p zetik-edge --bin zetik-edge
  export ZETIK_EDGE_BIN="${REPO_ROOT}/target/debug/zetik-edge"
fi

echo "==> 2/4 Starting PostgreSQL 16, TCP 9100 printer simulator, and zetik-edge"
docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" down -v --remove-orphans >/dev/null 2>&1 || true
docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" up -d postgres printer-sim zetik-edge

echo "==> 3/4 Installing odoo_zetik_print on a clean Odoo 18 database (target: < ${MAX_INSTALL_SECONDS}s)"
INSTALL_START="$(date +%s)"
docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" run --rm --no-deps odoo \
  odoo \
  --db_host=postgres \
  --db_user=odoo \
  --db_password=odoo_e2e_password \
  --database=zetik_e2e \
  --addons-path=/usr/lib/python3/dist-packages/odoo/addons,/mnt/extra-addons \
  -i odoo_zetik_print \
  --without-demo=all \
  --stop-after-init \
  --log-level=warn
INSTALL_END="$(date +%s)"
INSTALL_ELAPSED="$((INSTALL_END - INSTALL_START))"
echo "    Clean Odoo 18 installation completed in ${INSTALL_ELAPSED}s (limit: ${MAX_INSTALL_SECONDS}s)"
if [ "${INSTALL_ELAPSED}" -ge "${MAX_INSTALL_SECONDS}" ]; then
  echo "ERROR: Clean installation took ${INSTALL_ELAPSED}s (>= ${MAX_INSTALL_SECONDS}s DoD limit)" >&2
  exit 1
fi

echo "==> 4/4 Starting Odoo 18 server and running full EPIC 1.7 DoD verification"
docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" up -d odoo
PRINTER_SIM_IP="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "${PROJECT_NAME}-printer-sim-1")"
export PRINTER_SIM_IP
python3 "${REPO_ROOT}/docker/odoo18-e2e/e2e_dod_runner.py"
