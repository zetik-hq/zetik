#!/usr/bin/env bash
# Builds the Zetik OS Appliance disk image with mkosi, rootless.
#
# Usage:
#   os/scripts/build.sh --arch <x86_64|aarch64> [--edition community] \
#       --bin-dir DIR --trust-root FILE --out DIR [--package-cache DIR]
#
#   --edition     Appliance edition: community (default, bundles zetik-edge).
#   --bin-dir     Release binaries for the target arch: zetik-edge, zetik-os,
#                 zetik-tui, zetik-dr. Installed into /usr/bin.
#   --trust-root  Composite verifying key that .zos updates must chain to.
#                 Installed as /usr/lib/zetik/trust-root.pub.
#   --out         mkosi output directory (disk image, split partitions, UKI,
#                 roothash).
#   --package-cache
#                 Keep downloaded distribution packages in DIR between builds.
#                 Release builds leave it out and fetch every package.
#
# This script is not part of scripts/verify.sh (ADR-0002). Cross-arch builds
# need qemu-user binfmt on the build host, as mkosi documents.
set -euo pipefail

readonly COMMON_BINARIES=(zetik-os zetik-tui zetik-dr)

usage() {
  sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "build.sh: $*" >&2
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

case "${arch}" in
  x86_64) mkosi_arch=x86-64 ;;
  aarch64) mkosi_arch=arm64 ;;
  *) die "unsupported arch ${arch} (x86_64 or aarch64)" ;;
esac

case "${edition}" in
  community) edge_bin="zetik-edge" ;;
  *) die "unsupported edition ${edition} (community only in Zetik Community)" ;;
esac

if [ "$(id -u)" -eq 0 ]; then
  die "run as an unprivileged user: mkosi builds the image rootless"
fi
command -v mkosi >/dev/null || die "mkosi is not installed"

# shellcheck source=os/scripts/elf-arch.sh
. "$(dirname "$0")/elf-arch.sh"
binaries=("${edge_bin}" "${COMMON_BINARIES[@]}")
for bin in "${binaries[@]}"; do
  [ -x "${bin_dir}/${bin}" ] || die "missing executable ${bin_dir}/${bin}"
  is_elf_for "${arch}" "${bin_dir}/${bin}" || die "${bin_dir}/${bin} is not an ${arch} ELF binary"
done
[ -f "${trust_root}" ] || die "missing trust root ${trust_root}"

recipe_dir="$(cd "$(dirname "$0")/../mkosi" && pwd)"
stage="$(mktemp -d)"
trap 'rm -r -- "${stage}"' EXIT

install -d "${stage}/usr/bin" "${stage}/usr/lib/zetik"
for bin in "${binaries[@]}"; do
  install -m 0755 "${bin_dir}/${bin}" "${stage}/usr/bin/${bin}"
done
install -m 0644 "${trust_root}" "${stage}/usr/lib/zetik/trust-root.pub"
printf '%s\n' "${edition}" >"${stage}/usr/lib/zetik/edition"
chmod 0644 "${stage}/usr/lib/zetik/edition"


mkdir -p "${out_dir}"
# mkosi resolves a relative --output-directory against --directory.
out_dir="$(cd "${out_dir}" && pwd -P)"
mkosi_args=(
  --directory "${recipe_dir}"
  --architecture "${mkosi_arch}"
  --extra-tree "${stage}"
  --output-directory "${out_dir}"
  --force
)
if [ -n "${package_cache}" ]; then
  mkdir -p "${package_cache}"
  mkosi_args+=(--package-cache-dir "$(cd "${package_cache}" && pwd -P)")
fi
mkosi "${mkosi_args[@]}" build
