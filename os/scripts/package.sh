#!/usr/bin/env bash
# Packages a built Zetik OS image into its distribution formats, without
# ovftool and without root:
#
#   <base>.ova      DSP0243 OVA: OVF descriptor, SHA-256 manifest, and a
#                   streamOptimized VMDK made by qemu-img
#   <base>.qcow2    compressed qcow2 (qemu-img convert -c)
#   <base>.vhdx     dynamic VHDX for Hyper-V Gen2 (qemu-img convert -O vhdx -o subformat=dynamic)
#   <base>.img.zst  raw disk image, zstd-compressed
#   <base>.zos      signed update bundle (slot rootfs, verity, UKI)
#   SHA256SUMS      checksums of the five files above
#
# Usage:
#   os/scripts/package.sh --arch <x86_64|aarch64> [--edition <community|enterprise>] \
#       --version V --min-schema N --image-dir DIR --seed-file FILE --out DIR \
#       [--disk-size SIZE]
#
#   --edition     Appliance edition: community (default) or enterprise.
#                 Artifacts are named zetik-os-<edition>-<version>-<arch>.*.
#   --image-dir   mkosi output directory from os/scripts/build.sh
#   --seed-file   64-byte Cold Root seed that signs the .zos bundle; keep it
#                 offline, it is never copied
#   --disk-size   virtual disk size, default 1900M (under the 2 GB target);
#                 the free space after slot B becomes /var on first boot
#
# Set ZETIK_IMAGE to the zetik-image binary when it is not on PATH.
set -euo pipefail

readonly IMAGE_ID=zetik-os

usage() {
  sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "package.sh: $*" >&2
  exit 1
}

require() {
  [ -f "$1" ] || die "missing $1"
}

arch=""
edition="community"
version=""
min_schema=""
image_dir=""
seed_file=""
out_dir=""
disk_size="1900M"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --arch) arch="${2:-}"; shift 2 ;;
    --edition) edition="${2:-}"; shift 2 ;;
    --version) version="${2:-}"; shift 2 ;;
    --min-schema) min_schema="${2:-}"; shift 2 ;;
    --image-dir) image_dir="${2:-}"; shift 2 ;;
    --seed-file) seed_file="${2:-}"; shift 2 ;;
    --out) out_dir="${2:-}"; shift 2 ;;
    --disk-size) disk_size="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) die "unknown argument: $1" ;;
  esac
done

for value in "${arch}" "${version}" "${min_schema}" "${image_dir}" "${seed_file}" "${out_dir}"; do
  [ -n "${value}" ] || usage
done
case "${arch}" in
  x86_64 | aarch64) ;;
  *) die "unsupported arch ${arch} (x86_64 or aarch64)" ;;
esac
case "${edition}" in
  community | enterprise) ;;
  *) die "unsupported edition ${edition} (community or enterprise)" ;;
esac

zetik_image="${ZETIK_IMAGE:-zetik-image}"
for tool in qemu-img zstd sha256sum "${zetik_image}"; do
  command -v "${tool}" >/dev/null || die "${tool} is not installed"
done

raw="${image_dir}/${IMAGE_ID}.raw"
rootfs="${image_dir}/${IMAGE_ID}.root.raw"
verity="${image_dir}/${IMAGE_ID}.root-verity.raw"
uki="${image_dir}/${IMAGE_ID}.efi"
roothash_file="${image_dir}/${IMAGE_ID}.roothash"
for file in "${raw}" "${rootfs}" "${verity}" "${uki}" "${roothash_file}" "${seed_file}"; do
  require "${file}"
done
roothash="$(tr -d '[:space:]' <"${roothash_file}")"

base="${IMAGE_ID}-${edition}-${version}-${arch}"
mkdir -p "${out_dir}"
work="$(mktemp -d)"
trap 'rm -r -- "${work}"' EXIT

# Grow the raw disk to its virtual size; never shrink it below the image.
disk="${work}/${base}.raw"
cp --sparse=always "${raw}" "${disk}"
qemu-img resize -f raw "${disk}" "${disk_size}"

qemu-img convert -f raw -O vmdk -o subformat=streamOptimized "${disk}" "${work}/${base}.vmdk"
"${zetik_image}" ova --name "${IMAGE_ID}-${edition}" --version "${version}" --arch "${arch}" \
  --vmdk "${work}/${base}.vmdk" --out "${out_dir}/${base}.ova"
"${zetik_image}" verify-ova "${out_dir}/${base}.ova" >/dev/null

qemu-img convert -c -f raw -O qcow2 "${disk}" "${out_dir}/${base}.qcow2"

qemu-img convert -f raw -O vhdx -o subformat=dynamic "${disk}" "${out_dir}/${base}.vhdx"
qemu-img check -f vhdx "${out_dir}/${base}.vhdx" >/dev/null

zstd -q -f -19 -T0 "${disk}" -o "${out_dir}/${base}.img.zst"

"${zetik_image}" zos --version "${version}" --arch "${arch}" --edition "${edition}" \
  --min-schema "${min_schema}" --roothash "${roothash}" --rootfs "${rootfs}" \
  --verity "${verity}" --uki "${uki}" --seed-file "${seed_file}" \
  --out "${out_dir}/${base}.zos" --public-key-out "${out_dir}/${base}.trust-root.pub"

(
  cd "${out_dir}"
  sha256sum "${base}.ova" "${base}.qcow2" "${base}.vhdx" "${base}.img.zst" "${base}.zos" >SHA256SUMS
)
echo "packaged ${base} into ${out_dir}"
