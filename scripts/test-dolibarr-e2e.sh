#!/usr/bin/env bash
# Install the Dolibarr module on real Dolibarr versions and print from a document.
# Usage: scripts/test-dolibarr-e2e.sh [dolibarr-version ...]   (default: 18 20)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

VERSIONS=("$@")
if [ "${#VERSIONS[@]}" -eq 0 ]; then
  VERSIONS=(18 20)
fi

export COMPOSE_FILE="$REPO_ROOT/docker/odoo18-e2e/docker-compose.yml:$REPO_ROOT/docker/dolibarr-e2e/docker-compose.yml"
export COMPOSE_PROJECT_NAME="${ZETIK_DOLIBARR_E2E_PROJECT:-zetik-dolibarr-e2e-${GITHUB_RUN_ID:-local}}"

WORK_DIR="$(mktemp -d)"
cleanup() {
  docker compose down -v --remove-orphans >/dev/null 2>&1 || true
  rm -r "$WORK_DIR"
}
trap cleanup EXIT

if [ -z "${ZETIK_EDGE_BIN:-}" ]; then
  echo "==> Building zetik-edge"
  if [ -n "${ZETIK_EDGE_CARGO_TARGET:-}" ]; then
    cargo build --locked -p zetik-edge --bin zetik-edge --target "$ZETIK_EDGE_CARGO_TARGET"
    ZETIK_EDGE_BIN="$REPO_ROOT/target/$ZETIK_EDGE_CARGO_TARGET/debug/zetik-edge"
  else
    cargo build --locked -p zetik-edge --bin zetik-edge
    ZETIK_EDGE_BIN="$REPO_ROOT/target/debug/zetik-edge"
  fi
fi
export ZETIK_EDGE_BIN

python3 scripts/package-dolibarr-addon.py --output "$WORK_DIR"
ARCHIVES=("$WORK_DIR"/module_zetikprint-*.zip)

# Two branches can run this test at the same time on one machine, so no port is fixed.
FREE_PORTS="$(python3 docker/odoo18-e2e/free_ports.py 3)"
read -r dolibarr_port edge_port printer_port <<<"$FREE_PORTS"
export DOLIBARR_HOST_PORT="${DOLIBARR_HOST_PORT:-$dolibarr_port}"
export ZETIK_EDGE_HOST_PORT="${ZETIK_EDGE_HOST_PORT:-$edge_port}"
export PRINTER_SIM_HTTP_PORT="${PRINTER_SIM_HTTP_PORT:-$printer_port}"
echo "==> Ports: Dolibarr $DOLIBARR_HOST_PORT, zetik-edge $ZETIK_EDGE_HOST_PORT, printer simulator $PRINTER_SIM_HTTP_PORT"

for version in "${VERSIONS[@]}"; do
  echo "==> Dolibarr $version"
  export DOLIBARR_VERSION="$version"
  docker compose down -v --remove-orphans >/dev/null 2>&1 || true
  docker compose up -d printer-sim zetik-edge mariadb dolibarr

  # The image writes this file when its first-start installation is complete.
  installed=""
  for _ in $(seq 1 120); do
    if docker compose exec -T dolibarr test -f /var/www/documents/install.lock; then
      installed=1
      break
    fi
    sleep 2
  done
  if [ -z "$installed" ]; then
    docker compose logs --tail 50 dolibarr
    echo "error: Dolibarr $version did not finish its installation" >&2
    exit 1
  fi
  # The image ships this directory read-only, which turns off installs from the module page.
  docker compose exec -T dolibarr chmod u+w /var/www/html/custom

  PRINTER_SIM_IP="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(docker compose ps -q printer-sim)")"
  export PRINTER_SIM_IP
  if ! DOLIBARR_URL="http://127.0.0.1:$DOLIBARR_HOST_PORT" \
    ZETIK_EDGE_URL="http://127.0.0.1:$ZETIK_EDGE_HOST_PORT" \
    PRINTER_SIM_HTTP_URL="http://127.0.0.1:$PRINTER_SIM_HTTP_PORT" \
    python3 docker/dolibarr-e2e/e2e_runner.py "${ARCHIVES[0]}"; then
    docker compose logs --tail 40 dolibarr zetik-edge
    exit 1
  fi
  echo "==> Dolibarr $version passed"
done
