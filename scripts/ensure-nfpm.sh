#!/usr/bin/env bash
set -euo pipefail

# Ensures the checksum-pinned nfpm binary is available and prints its path.
#
# Checks NFPM_BIN (if provided), the local cache under XDG_CACHE_HOME, and
# downloads + SHA-256-verifies the pinned release tarball from GitHub if absent.

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION_FILE="${REPO_ROOT}/packaging/nfpm-version.env"

die() {
  echo "ERROR: $*" >&2
  exit 2
}

[ -f "$VERSION_FILE" ] || die "missing nfpm version pin file: ${VERSION_FILE}"
# shellcheck disable=SC1090
source "$VERSION_FILE"

[ -n "${NFPM_VERSION:-}" ] || die "NFPM_VERSION is not set in ${VERSION_FILE}"

matches_pinned_version() {
  local bin="$1"
  [ -x "$bin" ] || return 1
  local out
  out="$("$bin" --version 2>&1 || true)"
  case "$out" in
    *"${NFPM_VERSION}"*) return 0 ;;
    *) return 1 ;;
  esac
}

if [ -n "${NFPM_BIN:-}" ]; then
  if matches_pinned_version "$NFPM_BIN"; then
    printf '%s\n' "$NFPM_BIN"
    exit 0
  fi
  die "NFPM_BIN=${NFPM_BIN} is not executable or does not match pinned nfpm ${NFPM_VERSION}"
fi

CACHE_BASE="${XDG_CACHE_HOME:-${HOME}/.cache}/zetik/nfpm/v${NFPM_VERSION}"
CACHED_BIN="${CACHE_BASE}/nfpm"
if matches_pinned_version "$CACHED_BIN"; then
  printf '%s\n' "$CACHED_BIN"
  exit 0
fi

HOST_UNAME="$(uname -m)"
case "$HOST_UNAME" in
  x86_64 | amd64)
    TAR_ARCH="x86_64"
    EXPECTED_SHA256="${NFPM_SHA256_X86_64:-}"
    ;;
  aarch64 | arm64)
    TAR_ARCH="arm64"
    EXPECTED_SHA256="${NFPM_SHA256_ARM64:-}"
    ;;
  *)
    die "unsupported host architecture for nfpm download: ${HOST_UNAME}"
    ;;
esac

[ -n "$EXPECTED_SHA256" ] || die "missing pinned SHA-256 for host arch ${TAR_ARCH}"

command -v curl >/dev/null 2>&1 || die "curl is required to download pinned nfpm ${NFPM_VERSION}"
command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required to verify nfpm ${NFPM_VERSION}"
command -v tar >/dev/null 2>&1 || die "tar is required to extract nfpm ${NFPM_VERSION}"

TAR_NAME="nfpm_${NFPM_VERSION}_Linux_${TAR_ARCH}.tar.gz"
DOWNLOAD_URL="https://github.com/goreleaser/nfpm/releases/download/v${NFPM_VERSION}/${TAR_NAME}"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

TAR_PATH="${TMP_DIR}/${TAR_NAME}"
curl -fsSL --retry 3 --retry-delay 2 -o "$TAR_PATH" "$DOWNLOAD_URL" \
  || die "failed to download ${DOWNLOAD_URL}"

printf '%s  %s\n' "$EXPECTED_SHA256" "$TAR_PATH" | sha256sum -c - >/dev/null \
  || die "SHA-256 mismatch for ${TAR_NAME} (expected ${EXPECTED_SHA256})"

tar -xzf "$TAR_PATH" -C "$TMP_DIR" nfpm || die "failed to extract nfpm binary from ${TAR_NAME}"
[ -f "${TMP_DIR}/nfpm" ] || die "extracted archive did not contain nfpm binary"

mkdir -p "$CACHE_BASE"
TMP_INSTALL="${CACHE_BASE}/.nfpm.$$"
install -m 0755 "${TMP_DIR}/nfpm" "$TMP_INSTALL"
mv -f "$TMP_INSTALL" "$CACHED_BIN"

matches_pinned_version "$CACHED_BIN" \
  || die "extracted nfpm binary failed version check for ${NFPM_VERSION}"

printf '%s\n' "$CACHED_BIN"
