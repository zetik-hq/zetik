#!/usr/bin/env bash
set -euo pipefail

# Deterministic static musl .tar.zst tarball packager for Zetik Community (AGPL-3.0-only).
# Usage:
#   scripts/package-musl-tarballs.sh --tier community --arch <x86_64|aarch64> \
#     [--version <semver>] [--bins <b1,b2,...>] [--bin-dir <path>] [--build] [--output <path>]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1767225600}"
TIER="community"
ARCH=""
VERSION=""
BINS_RAW=""
BIN_DIR=""
DO_BUILD=0
OUTPUT_DIR=""

COMMUNITY_BINS=(zetik-edge zetik-relay zetik-os zetik-tui zetik-dr zetik-image zetik-printer-sim)

die() {
  echo "ERROR: $*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --tier) TIER="${2:-}"; shift 2 ;;
    --arch) ARCH="${2:-}"; shift 2 ;;
    --version) VERSION="${2:-}"; shift 2 ;;
    --bins) BINS_RAW="${2:-}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:-}"; shift 2 ;;
    --build) DO_BUILD=1; shift ;;
    --output) OUTPUT_DIR="${2:-}"; shift 2 ;;
    *) die "unknown argument: $1" ;;
  esac
done

[ "${TIER}" = "community" ] || die "unsupported tier ${TIER} (community only)"
case "${ARCH}" in
  x86_64) TARGET="x86_64-unknown-linux-musl" ;;
  aarch64) TARGET="aarch64-unknown-linux-musl" ;;
  *) die "--arch must be x86_64 or aarch64" ;;
esac

if [ -z "${VERSION}" ]; then
  VERSION="$(python3 -c 'import tomllib, pathlib; print(tomllib.loads(pathlib.Path("Cargo.toml").read_text())["workspace"]["package"]["version"])')"
fi

if [ -z "${OUTPUT_DIR}" ]; then
  OUTPUT_DIR="${REPO_ROOT}/dist/musl-community-${ARCH}"
fi

if [ -n "${BINS_RAW}" ]; then
  IFS=',' read -r -a SELECTED_BINS <<<"${BINS_RAW}"
else
  SELECTED_BINS=("${COMMUNITY_BINS[@]}")
fi

for bin in "${SELECTED_BINS[@]}"; do
  allowed=0
  for ok_bin in "${COMMUNITY_BINS[@]}"; do
    if [ "${bin}" = "${ok_bin}" ]; then
      allowed=1
      break
    fi
  done
  [ "${allowed}" -eq 1 ] || die "binary ${bin} is not a Community AGPL-3.0-only binary"
done

if [ "${DO_BUILD}" -eq 1 ]; then
  case " ${SELECTED_BINS[*]} " in
    *" zetik-edge "*) scripts/check-ui-dist.sh edge-ui station ;;
  esac
  # shellcheck source=scripts/musl-cc.sh disable=SC1091
  source scripts/musl-cc.sh
  trap '[ -z "${MUSL_CC_TMPDIR}" ] || rm -rf -- "${MUSL_CC_TMPDIR}"' EXIT
  configure_musl_cc "${ARCH}"
  for bin in "${SELECTED_BINS[@]}"; do
    case "${bin}" in
      zetik-edge) pkg="zetik-edge" ;;
      zetik-relay) pkg="zetik-relay" ;;
      zetik-os|zetik-tui|zetik-dr|zetik-image) pkg="zetik-os" ;;
      zetik-printer-sim) pkg="zetik-spool" ;;
      *) die "unknown package for binary ${bin}" ;;
    esac
    cargo build --release --locked --target "${TARGET}" -p "${pkg}" --bin "${bin}"
  done
fi

if [ -z "${BIN_DIR}" ]; then
  BIN_DIR="${REPO_ROOT}/target/${TARGET}/release"
fi

mkdir -p "${OUTPUT_DIR}"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf -- "${WORK_DIR}"' EXIT

for bin in "${SELECTED_BINS[@]}"; do
  src_bin="${BIN_DIR}/${bin}"
  [ -f "${src_bin}" ] || die "missing binary ${src_bin}"
  base="${bin}-${VERSION}-${TARGET}"
  stage="${WORK_DIR}/${base}"
  mkdir -p "${stage}"
  install -m 0755 "${src_bin}" "${stage}/${bin}"
  install -m 0644 "${REPO_ROOT}/LICENSE" "${stage}/LICENSE"
  if [ "${bin}" = "zetik-edge" ]; then
    install -m 0755 "${REPO_ROOT}/packaging/scripts/zetik-edge-setup.sh" "${stage}/zetik-edge-setup"
    install -m 0644 -t "${stage}" "${REPO_ROOT}/templates-catalog/logistics/parcel-shipping.zetik.json"
  fi
  tar --sort=name \
    --mtime="@${SOURCE_DATE_EPOCH}" \
    --owner=0 --group=0 --numeric-owner \
    --format=gnu \
    -C "${WORK_DIR}" -cf - "${base}" \
    | zstd -19 -T1 -q -o "${OUTPUT_DIR}/${base}.tar.zst"
done

(
  cd "${OUTPUT_DIR}"
  LC_ALL=C sha512sum -- *.tar.zst | LC_ALL=C sort -k2 >SHA512SUMS
)
