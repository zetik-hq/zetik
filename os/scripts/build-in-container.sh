#!/usr/bin/env bash
# Runs os/scripts/build.sh inside a Debian trixie container, so the host
# needs only Docker (or Podman with the docker CLI shim), not mkosi.
#
# The container installs mkosi at a pinned upstream commit and runs the build as an
# unprivileged user, as build.sh requires. It runs privileged because
# mkosi's rootless build needs user and mount namespaces.
#
# Usage:
#   os/scripts/build-in-container.sh --arch <x86_64|aarch64> \
#       [--edition <community|enterprise>] --bin-dir DIR \
#       --trust-root FILE --out DIR [--package-cache DIR]
#
# The arguments are those of build.sh; paths must sit inside the repository.
# Set ZETIK_BUILD_IMAGE to override the container image.
set -euo pipefail

readonly DEFAULT_IMAGE=debian:trixie
# mkosi v26: the first release that accepts SplitArtifacts=roothash, which
# os/mkosi/mkosi.conf needs. Trixie ships v25, so the distribution package
# only brings in the dependencies and this pinned commit shadows it.
readonly MKOSI_COMMIT=84af20892b61c8e177e391f997ded8b4cb5514f2

usage() {
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "build-in-container.sh: $*" >&2
  exit 1
}

arch=""
edition="community"
bin_dir=""
trust_root=""
out_dir=""
package_cache=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --arch) arch="${2:-}"; shift 2 ;;
    --edition) edition="${2:-}"; shift 2 ;;
    --bin-dir) bin_dir="${2:-}"; shift 2 ;;
    --trust-root) trust_root="${2:-}"; shift 2 ;;
    --out) out_dir="${2:-}"; shift 2 ;;
    --package-cache) package_cache="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) die "unknown argument: $1" ;;
  esac
done
[ -n "${arch}" ] && [ -n "${bin_dir}" ] && [ -n "${trust_root}" ] && [ -n "${out_dir}" ] || usage
case "${edition}" in
  community | enterprise) ;;
  *) die "unsupported edition ${edition} (community or enterprise)" ;;
esac
command -v docker >/dev/null || die "docker is not installed"

repo="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "${repo}/${out_dir}"
[ -z "${package_cache}" ] || mkdir -p "${repo}/${package_cache}"
uid="$(id -u)"
gid="$(id -g)"

docker run --rm --privileged \
  --volume "${repo}:/src" --workdir /src \
  --env ARCH="${arch}" --env EDITION="${edition}" --env BIN_DIR="${bin_dir}" \
  --env TRUST_ROOT="${trust_root}" --env OUT_DIR="${out_dir}" \
  --env PACKAGE_CACHE="${package_cache}" \
  --env HOST_UID="${uid}" --env HOST_GID="${gid}" \
  --env MKOSI_COMMIT="${MKOSI_COMMIT}" \
  "${ZETIK_BUILD_IMAGE:-${DEFAULT_IMAGE}}" \
  bash -euo pipefail -c '
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
      mkosi systemd systemd-repart systemd-ukify systemd-boot systemd-boot-efi \
      cryptsetup-bin python3-pefile cpio kmod zstd xz-utils openssl apt-utils \
      dosfstools mtools erofs-utils squashfs-tools debian-archive-keyring \
      uidmap ca-certificates qemu-user-static git python3 >/dev/null
    git init -q /opt/mkosi
    git -C /opt/mkosi fetch -q --depth 1 https://github.com/systemd/mkosi "${MKOSI_COMMIT}"
    git -C /opt/mkosi checkout -q --detach FETCH_HEAD
    [ "$(git -C /opt/mkosi rev-parse HEAD)" = "${MKOSI_COMMIT}" ]
    for tool in mkosi mkosi-addon mkosi-initrd mkosi-sandbox; do
      ln -sf "/opt/mkosi/bin/${tool}" "/usr/local/bin/${tool}"
    done
    mkosi --version
    groupadd --gid "${HOST_GID}" builder 2>/dev/null || true
    useradd --uid "${HOST_UID}" --gid "${HOST_GID}" --create-home builder
    echo "builder:100000:65536" >>/etc/subuid
    echo "builder:100000:65536" >>/etc/subgid
    runuser -u builder -- os/scripts/build.sh --arch "${ARCH}" --edition "${EDITION}" \
      --bin-dir "${BIN_DIR}" --trust-root "${TRUST_ROOT}" --out "${OUT_DIR}" \
      ${PACKAGE_CACHE:+--package-cache "${PACKAGE_CACHE}"}
  '
