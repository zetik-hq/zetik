#!/usr/bin/env bash
# Builds the Zetik OS image and boots it under QEMU on this machine, the way
# the appliance-images CI job does, so an image fix is tested locally before
# it is pushed.
#
#   1. cargo builds the static appliance binaries for --arch (skipped with
#      --bin-dir)
#   2. a throwaway Cold Root key is made for this run
#   3. build-in-container.sh builds the image with mkosi in Docker
#   4. the raw disk is grown to 1900 MiB and converted to qcow2
#   5. qemu-smoke.sh boots it and checks repart, /var, and /healthz
#
# Usage:
#   os/scripts/local-smoke.sh [--arch x86_64|aarch64] [--edition community] \
#       [--bin-dir DIR] [--extra-unit FILE] [--skip-build] [--timeout SECONDS]
#
#   --arch        default: the host architecture
#   --edition     community (default)
#   --bin-dir     prebuilt musl binaries (zetik-edge,
#                 zetik-os, zetik-tui, zetik-dr, zetik-image) instead of a cargo build
#   --extra-unit  a systemd unit to run in the guest, passed to qemu-smoke.sh;
#                 its console output lands in serial.log
#   --skip-build  boot the image left by the previous run
#   --timeout     seconds to wait for the probe, passed to qemu-smoke.sh
#
# Everything goes under target/os-local-smoke/<arch>/: build.log, the image,
# and qemu/serial.log. Needs Docker, qemu-system-<arch>, qemu-img, and OVMF
# (x86_64) or AAVMF (aarch64).
set -euo pipefail

usage() {
  sed -n '2,27p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "local-smoke.sh: $*" >&2
  exit 1
}

cd "$(dirname "$0")/../.."

arch="$(uname -m)"
edition="community"
bin_dir=""
extra_unit=""
skip_build=0
timeout=900
while [ "$#" -gt 0 ]; do
  case "$1" in
    --arch) arch="${2:-}"; shift 2 ;;
    --edition) edition="${2:-}"; shift 2 ;;
    --bin-dir) bin_dir="${2:-}"; shift 2 ;;
    --extra-unit) extra_unit="${2:-}"; shift 2 ;;
    --skip-build) skip_build=1; shift ;;
    --timeout) timeout="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) die "unknown argument: $1" ;;
  esac
done
case "${arch}" in
  x86_64 | aarch64) ;;
  *) die "unsupported arch ${arch} (x86_64 or aarch64)" ;;
esac
case "${edition}" in
  community) edge_pkg="zetik-edge"; edge_bin="zetik-edge" ;;
  *) die "unsupported edition ${edition} (community only in Zetik Community)" ;;
esac
[ -z "${extra_unit}" ] || [ -f "${extra_unit}" ] || die "missing ${extra_unit}"

target="${arch}-unknown-linux-musl"
work="target/os-local-smoke/${edition}/${arch}"
image_dir="${work}/mkosi"
qcow2="${work}/zetik-os-${edition}-${arch}.qcow2"
log="${work}/build.log"
mkdir -p "${work}"

# Runs a build phase with its output in build.log; prints the tail on failure.
phase() {
  local title="$1"
  shift
  echo "== ${title}"
  if ! "$@" >>"${log}" 2>&1; then
    tail -n 30 "${log}" >&2
    die "${title} failed; full log in ${log}"
  fi
}

# Grows the raw disk to the shipped virtual size, as package.sh does.
to_qcow2() {
  local disk="${work}/disk.raw"
  cp --sparse=always "${image_dir}/zetik-os.raw" "${disk}"
  qemu-img resize -q -f raw "${disk}" 1900M
  qemu-img convert -c -f raw -O qcow2 "${disk}" "${qcow2}"
  rm -- "${disk}"
}

if [ "${skip_build}" -eq 0 ]; then
  : >"${log}"
  if [ -z "${bin_dir}" ]; then
    bin_dir="target/${target}/release"
    # shellcheck source=scripts/musl-cc.sh
    source scripts/musl-cc.sh
    trap '[ -z "${MUSL_CC_TMPDIR}" ] || rm -r -- "${MUSL_CC_TMPDIR}"' EXIT
    configure_musl_cc "${arch}"
    phase "cargo build (${edition}, ${target})" cargo build --release --locked --target "${target}" \
      -p "${edge_pkg}" --bin "${edge_bin}" \
      -p zetik-os --bin zetik-os --bin zetik-tui --bin zetik-dr --bin zetik-image
  fi
  for bin in "${edge_bin}" zetik-os zetik-tui zetik-dr zetik-image; do
    [ -x "${bin_dir}/${bin}" ] || die "missing ${bin_dir}/${bin}"
  done

  # Sealing a dummy bundle is the packager's way to export the verifying key.
  keys="${work}/cold-root"
  mkdir -p "${keys}"
  chmod 700 "${keys}"
  head -c 64 /dev/urandom >"${keys}/seed"
  printf 'x' >"${keys}/dummy"
  phase "throwaway Cold Root" "${bin_dir}/zetik-image" zos --version 0.0.0 --arch "${arch}" \
    --edition "${edition}" --min-schema 1 --roothash "$(printf '0%.0s' $(seq 64))" \
    --rootfs "${keys}/dummy" --verity "${keys}/dummy" --uki "${keys}/dummy" \
    --seed-file "${keys}/seed" --out "${keys}/dummy.zos" \
    --public-key-out "${keys}/trust-root.pub"

  phase "mkosi image (container, ${edition})" os/scripts/build-in-container.sh --arch "${arch}" \
    --edition "${edition}" --bin-dir "${bin_dir}" --trust-root "${keys}/trust-root.pub" \
    --out "${image_dir}"

  phase "qcow2 (1900 MiB)" to_qcow2
fi
[ -f "${qcow2}" ] || die "no image at ${qcow2}; run without --skip-build"

smoke=(--arch "${arch}" --edition "${edition}" --qcow2 "${qcow2}" --work "${work}/qemu" --timeout "${timeout}")
[ -z "${extra_unit}" ] || smoke+=(--extra-unit "${extra_unit}")
echo "== QEMU boot (serial log: ${work}/qemu/serial.log)"
os/scripts/qemu-smoke.sh "${smoke[@]}"
