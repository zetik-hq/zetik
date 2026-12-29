#!/usr/bin/env bash
set -euo pipefail

# Containerized install, upgrade (conffile preservation), and uninstall
# (/var/lib/zetik preservation) smoke tests for Zetik .deb and .rpm packages
# on debian:bookworm-slim and rockylinux:9-minimal. With --bin-dir, the installed
# edge daemon must also start and serve its web interfaces. --edge-args holds the
# extra options that its `serve` command needs to start, separated by spaces.
#
# Usage:
#   scripts/smoke-test-deb-rpm.sh [--tier <community|enterprise>] [--arch <x86_64|aarch64>]
#                                 [--daemons <d1,d2,...>] [--bin-dir <path>]
#                                 [--v1 <semver>] [--v2 <semver>]
#                                 [--conflict <tier_a>/<daemon_a>:<tier_b>/<daemon_b>]
#                                 [--edge-args "<serve options>"]

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

die() {
  echo "ERROR: $*" >&2
  exit 2
}

TIER="community"
ARCH=""
DAEMONS_RAW=""
BIN_DIR=""
V1="1.0.0"
V2="1.1.0"
CONFLICT_SPEC=""
EDGE_ARGS=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --tier)
      [ "$#" -ge 2 ] || die "--tier requires a value"
      TIER="$2"
      shift 2
      ;;
    --arch)
      [ "$#" -ge 2 ] || die "--arch requires a value"
      ARCH="$2"
      shift 2
      ;;
    --daemons)
      [ "$#" -ge 2 ] || die "--daemons requires a value"
      DAEMONS_RAW="$2"
      shift 2
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || die "--bin-dir requires a value"
      BIN_DIR="$2"
      shift 2
      ;;
    --v1)
      [ "$#" -ge 2 ] || die "--v1 requires a value"
      V1="$2"
      shift 2
      ;;
    --v2)
      [ "$#" -ge 2 ] || die "--v2 requires a value"
      V2="$2"
      shift 2
      ;;
    --conflict)
      [ "$#" -ge 2 ] || die "--conflict requires a value"
      CONFLICT_SPEC="$2"
      shift 2
      ;;
    --edge-args)
      [ "$#" -ge 2 ] || die "--edge-args requires a value"
      EDGE_ARGS="$2"
      shift 2
      ;;
    *)
      die "unknown argument: $1"
      ;;
  esac
done

if [ -z "$ARCH" ]; then
  case "$(uname -m)" in
    x86_64 | amd64) ARCH="x86_64" ;;
    aarch64 | arm64) ARCH="aarch64" ;;
    *) die "unsupported host arch: $(uname -m)" ;;
  esac
fi

case "$ARCH" in
  x86_64)
    DEB_ARCH="amd64"
    RPM_ARCH="x86_64"
    ;;
  aarch64)
    DEB_ARCH="arm64"
    RPM_ARCH="aarch64"
    ;;
  *)
    die "--arch must be 'x86_64' or 'aarch64' (got '${ARCH}')"
    ;;
esac

command -v docker >/dev/null 2>&1 || die "docker is required for container smoke tests"
docker info >/dev/null 2>&1 || die "docker daemon is not reachable"

TIER_DIR="${REPO_ROOT}/packaging/${TIER}"
[ -d "$TIER_DIR" ] || die "packaging directory not found for tier '${TIER}': ${TIER_DIR}"

if [ -n "$DAEMONS_RAW" ]; then
  IFS=',' read -r -a DAEMONS <<< "$DAEMONS_RAW"
else
  mapfile -t DAEMONS < <(
    find "$TIER_DIR" -mindepth 2 -maxdepth 2 -name nfpm.yaml -printf '%h\n' \
      | xargs -r -n1 basename \
      | LC_ALL=C sort
  )
fi
[ "${#DAEMONS[@]}" -gt 0 ] || die "no daemons found for tier '${TIER}'"

WORK_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

if [ -z "$BIN_DIR" ]; then
  BIN_DIR="${WORK_DIR}/bins"
  mkdir -p "$BIN_DIR"
  for daemon in "${DAEMONS[@]}"; do
    printf '#!/bin/sh\necho "%s"\n' "$daemon" > "${BIN_DIR}/${daemon}"
    chmod 0755 "${BIN_DIR}/${daemon}"
  done
else
  # Only real binaries can serve; the placeholders above cannot.
  install -m 0755 "${REPO_ROOT}/scripts/smoke-test-edge-ui.sh" "${WORK_DIR}/smoke-test-edge-ui.sh"
fi

OUT_V1="${WORK_DIR}/v1"
OUT_V2="${WORK_DIR}/v2"
DAEMONS_CSV="$(IFS=,; echo "${DAEMONS[*]}")"

"${REPO_ROOT}/scripts/package-deb-rpm.sh" \
  --tier "$TIER" --arch "$ARCH" --version "$V1" \
  --daemons "$DAEMONS_CSV" --bin-dir "$BIN_DIR" --output "$OUT_V1"

"${REPO_ROOT}/scripts/package-deb-rpm.sh" \
  --tier "$TIER" --arch "$ARCH" --version "$V2" \
  --daemons "$DAEMONS_CSV" --bin-dir "$BIN_DIR" --output "$OUT_V2"

CONFLICT_TIER_A=""
CONFLICT_DAEMON_A=""
CONFLICT_TIER_B=""
CONFLICT_DAEMON_B=""
if [ -n "$CONFLICT_SPEC" ]; then
  if [[ ! "$CONFLICT_SPEC" =~ ^([a-z0-9-]+)/([a-z0-9-]+):([a-z0-9-]+)/([a-z0-9-]+)$ ]]; then
    die "--conflict must match <tier_a>/<daemon_a>:<tier_b>/<daemon_b> (got '${CONFLICT_SPEC}')"
  fi
  CONFLICT_TIER_A="${BASH_REMATCH[1]}"
  CONFLICT_DAEMON_A="${BASH_REMATCH[2]}"
  CONFLICT_TIER_B="${BASH_REMATCH[3]}"
  CONFLICT_DAEMON_B="${BASH_REMATCH[4]}"

  CONFLICT_BINS="${WORK_DIR}/conflict-bins"
  mkdir -p "$CONFLICT_BINS"
  for c_daemon in "$CONFLICT_DAEMON_A" "$CONFLICT_DAEMON_B"; do
    if [ -f "${BIN_DIR}/${c_daemon}" ]; then
      cp "${BIN_DIR}/${c_daemon}" "${CONFLICT_BINS}/${c_daemon}"
    else
      printf '#!/bin/sh\necho "%s"\n' "$c_daemon" > "${CONFLICT_BINS}/${c_daemon}"
      chmod 0755 "${CONFLICT_BINS}/${c_daemon}"
    fi
  done

  "${REPO_ROOT}/scripts/package-deb-rpm.sh" \
    --tier "$CONFLICT_TIER_A" --arch "$ARCH" --version "$V1" \
    --daemons "$CONFLICT_DAEMON_A" --bin-dir "$CONFLICT_BINS" --output "${WORK_DIR}/conflict_a"

  "${REPO_ROOT}/scripts/package-deb-rpm.sh" \
    --tier "$CONFLICT_TIER_B" --arch "$ARCH" --version "$V1" \
    --daemons "$CONFLICT_DAEMON_B" --bin-dir "$CONFLICT_BINS" --output "${WORK_DIR}/conflict_b"
fi

echo "==> Running Debian container smoke test (debian:bookworm-slim) for ${DAEMONS[*]}"
docker run --rm \
  -v "${WORK_DIR}:/pkgs:ro" \
  -e "DAEMONS=${DAEMONS[*]}" \
  -e "V1=${V1}" \
  -e "V2=${V2}" \
  -e "DEB_ARCH=${DEB_ARCH}" \
  -e "EDGE_ARGS=${EDGE_ARGS}" \
  -e "CONFLICT_DAEMON_A=${CONFLICT_DAEMON_A}" \
  -e "CONFLICT_DAEMON_B=${CONFLICT_DAEMON_B}" \
  debian:bookworm-slim \
  sh -eu -c '
    for daemon in $DAEMONS; do
      deb_v1="/pkgs/v1/${daemon}_${V1}_${DEB_ARCH}.deb"
      deb_v2="/pkgs/v2/${daemon}_${V2}_${DEB_ARCH}.deb"

      dpkg -i "$deb_v1"

      case "$daemon" in
        zetik-edge*)
          /usr/bin/zetik-edge-setup --help >/dev/null
          test -r /usr/share/zetik-edge/parcel-shipping.zetik.json
          if [ -x /pkgs/smoke-test-edge-ui.sh ]; then
            /pkgs/smoke-test-edge-ui.sh "/usr/bin/${daemon}" 4175 $EDGE_ARGS
          fi
          ;;
      esac
      test -x "/usr/bin/${daemon}"
      test -f "/usr/lib/systemd/system/${daemon}.service"
      test -f "/etc/zetik/${daemon}.env"
      id zetik >/dev/null
      test -d /var/lib/zetik
      test "$(stat -c "%U:%G" /var/lib/zetik)" = "zetik:zetik"

      # Simulate operator conffile customization and persisted runtime state.
      printf "\n# OPERATOR_CUSTOM_SETTING=keep_me\n" >> "/etc/zetik/${daemon}.env"
      printf "ledger-sentinel-%s\n" "$daemon" > "/var/lib/zetik/${daemon}.sentinel"
      chown zetik:zetik "/var/lib/zetik/${daemon}.sentinel"

      # Upgrade non-interactively preserving modified conffile.
      dpkg -i --force-confdef --force-confold "$deb_v2"
      installed_ver="$(dpkg-query -W -f="\${Version}" "$daemon")"
      test "$installed_ver" = "${V2}-1"
      grep -q "OPERATOR_CUSTOM_SETTING=keep_me" "/etc/zetik/${daemon}.env"

      # Uninstall and purge must preserve /var/lib/zetik and its contents.
      dpkg -r "$daemon"
      test -d /var/lib/zetik
      test -f "/var/lib/zetik/${daemon}.sentinel"
      grep -q "ledger-sentinel-${daemon}" "/var/lib/zetik/${daemon}.sentinel"
      dpkg -P "$daemon"
      test -d /var/lib/zetik
      test -f "/var/lib/zetik/${daemon}.sentinel"
      grep -q "ledger-sentinel-${daemon}" "/var/lib/zetik/${daemon}.sentinel"
    done
    echo "Debian smoke test OK"

    if [ -n "${CONFLICT_DAEMON_A}" ] && [ -n "${CONFLICT_DAEMON_B}" ]; then
      deb_a="/pkgs/conflict_a/${CONFLICT_DAEMON_A}_${V1}_${DEB_ARCH}.deb"
      deb_b="/pkgs/conflict_b/${CONFLICT_DAEMON_B}_${V1}_${DEB_ARCH}.deb"

      dpkg -i "$deb_a"
      if dpkg -i "$deb_b" >/dev/null 2>&1; then
        echo "ERROR: dpkg allowed installing ${CONFLICT_DAEMON_B} alongside ${CONFLICT_DAEMON_A}" >&2
        exit 1
      fi
      if dpkg-query -W -f="\${Status}\n" "${CONFLICT_DAEMON_B}" 2>/dev/null | grep -q "install ok installed"; then
        echo "ERROR: ${CONFLICT_DAEMON_B} should not be installed after conflict" >&2
        exit 1
      fi
      dpkg -P "${CONFLICT_DAEMON_A}"

      dpkg -i "$deb_b"
      if dpkg -i "$deb_a" >/dev/null 2>&1; then
        echo "ERROR: dpkg allowed installing ${CONFLICT_DAEMON_A} alongside ${CONFLICT_DAEMON_B}" >&2
        exit 1
      fi
      if dpkg-query -W -f="\${Status}\n" "${CONFLICT_DAEMON_A}" 2>/dev/null | grep -q "install ok installed"; then
        echo "ERROR: ${CONFLICT_DAEMON_A} should not be installed after reverse conflict" >&2
        exit 1
      fi
      dpkg -P "${CONFLICT_DAEMON_B}"
      echo "Debian conflict test OK"
    fi
  '

echo "==> Running Rocky Linux container smoke test (rockylinux:9-minimal) for ${DAEMONS[*]}"
docker run --rm \
  -v "${WORK_DIR}:/pkgs:ro" \
  -e "DAEMONS=${DAEMONS[*]}" \
  -e "V1=${V1}" \
  -e "V2=${V2}" \
  -e "RPM_ARCH=${RPM_ARCH}" \
  -e "EDGE_ARGS=${EDGE_ARGS}" \
  -e "CONFLICT_DAEMON_A=${CONFLICT_DAEMON_A}" \
  -e "CONFLICT_DAEMON_B=${CONFLICT_DAEMON_B}" \
  rockylinux:9-minimal \
  sh -eu -c '
    for daemon in $DAEMONS; do
      rpm_v1="/pkgs/v1/${daemon}-${V1}-1.${RPM_ARCH}.rpm"
      rpm_v2="/pkgs/v2/${daemon}-${V2}-1.${RPM_ARCH}.rpm"

      rpm -ivh "$rpm_v1"

      case "$daemon" in
        zetik-edge*)
          /usr/bin/zetik-edge-setup --help >/dev/null
          test -r /usr/share/zetik-edge/parcel-shipping.zetik.json
          if [ -x /pkgs/smoke-test-edge-ui.sh ]; then
            /pkgs/smoke-test-edge-ui.sh "/usr/bin/${daemon}" 4175 $EDGE_ARGS
          fi
          ;;
      esac
      test -x "/usr/bin/${daemon}"
      test -f "/usr/lib/systemd/system/${daemon}.service"
      test -f "/etc/zetik/${daemon}.env"
      id zetik >/dev/null
      test -d /var/lib/zetik
      test "$(stat -c "%U:%G" /var/lib/zetik)" = "zetik:zetik"

      # Simulate operator conffile customization and persisted runtime state.
      printf "\n# OPERATOR_CUSTOM_SETTING=keep_me\n" >> "/etc/zetik/${daemon}.env"
      printf "ledger-sentinel-%s\n" "$daemon" > "/var/lib/zetik/${daemon}.sentinel"
      chown zetik:zetik "/var/lib/zetik/${daemon}.sentinel"

      # Upgrade must preserve modified %config(noreplace) conffile.
      rpm -Uvh "$rpm_v2"
      installed_ver="$(rpm -q --qf "%{VERSION}" "$daemon")"
      test "$installed_ver" = "$V2"
      grep -q "OPERATOR_CUSTOM_SETTING=keep_me" "/etc/zetik/${daemon}.env"

      # Uninstall must preserve /var/lib/zetik and its contents.
      rpm -e "$daemon"
      ! rpm -q "$daemon" >/dev/null 2>&1
      test -d /var/lib/zetik
      test -f "/var/lib/zetik/${daemon}.sentinel"
      grep -q "ledger-sentinel-${daemon}" "/var/lib/zetik/${daemon}.sentinel"
    done
    echo "Rocky Linux smoke test OK"

    if [ -n "${CONFLICT_DAEMON_A}" ] && [ -n "${CONFLICT_DAEMON_B}" ]; then
      rpm_a="/pkgs/conflict_a/${CONFLICT_DAEMON_A}-${V1}-1.${RPM_ARCH}.rpm"
      rpm_b="/pkgs/conflict_b/${CONFLICT_DAEMON_B}-${V1}-1.${RPM_ARCH}.rpm"

      rpm -ivh "$rpm_a"
      if rpm -ivh "$rpm_b" >/dev/null 2>&1; then
        echo "ERROR: rpm allowed installing ${CONFLICT_DAEMON_B} alongside ${CONFLICT_DAEMON_A}" >&2
        exit 1
      fi
      if rpm -q "${CONFLICT_DAEMON_B}" >/dev/null 2>&1; then
        echo "ERROR: ${CONFLICT_DAEMON_B} should not be installed after conflict" >&2
        exit 1
      fi
      rpm -e "${CONFLICT_DAEMON_A}"

      rpm -ivh "$rpm_b"
      if rpm -ivh "$rpm_a" >/dev/null 2>&1; then
        echo "ERROR: rpm allowed installing ${CONFLICT_DAEMON_A} alongside ${CONFLICT_DAEMON_B}" >&2
        exit 1
      fi
      if rpm -q "${CONFLICT_DAEMON_A}" >/dev/null 2>&1; then
        echo "ERROR: ${CONFLICT_DAEMON_A} should not be installed after reverse conflict" >&2
        exit 1
      fi
      rpm -e "${CONFLICT_DAEMON_B}"
      echo "Rocky Linux conflict test OK"
    fi
  '

echo "All container smoke tests passed for tier '${TIER}' (${ARCH})"
