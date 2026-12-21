#!/usr/bin/env bash
# Validates the artifact set that os/scripts/package.sh wrote, without booting:
#
#   - the raw disk inside <base>.img.zst is under 2 GB (2147483648 bytes)
#   - <base>.ova passes `zetik-image verify-ova`
#   - <base>.qcow2 is a qcow2 image of the same virtual size
#   - <base>.vhdx passes `qemu-img info` (format `vhdx`, matching virtual size,
#     clean dirty flag) and `qemu-img check -f vhdx`
#   - <base>.img.zst passes `zstd -t`
#   - <base>.zos passes `zetik-image verify-zos` for the expected edition when
#     <base>.trust-root.pub is present
#   - SHA256SUMS matches all five files, <base>.zos included
#
# Usage:
#   os/scripts/check-artifacts.sh --dir DIR --base NAME [--edition <community|enterprise>]
#
#   --dir      output directory of package.sh
#   --base     artifact base name, e.g. zetik-os-community-1.0.0-x86_64
#   --edition  expected edition (default: community)
#
# Set ZETIK_IMAGE to the zetik-image binary when it is not on PATH.
set -euo pipefail

readonly MAX_DISK_BYTES=2147483648

usage() {
  sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "check-artifacts.sh: $*" >&2
  exit 1
}

dir=""
base=""
edition="community"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dir) dir="${2:-}"; shift 2 ;;
    --base) base="${2:-}"; shift 2 ;;
    --edition) edition="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) die "unknown argument: $1" ;;
  esac
done
[ -n "${dir}" ] && [ -n "${base}" ] || usage
case "${edition}" in
  community | enterprise) ;;
  *) die "unsupported edition ${edition} (community or enterprise)" ;;
esac
case "${base}" in
  "zetik-os-${edition}-"*) ;;
  *) die "artifact base ${base} does not match edition ${edition} (expected zetik-os-${edition}-*)" ;;
esac

zetik_image="${ZETIK_IMAGE:-zetik-image}"
for tool in qemu-img zstd sha256sum "${zetik_image}"; do
  command -v "${tool}" >/dev/null || die "${tool} is not installed"
done

for ext in ova qcow2 vhdx img.zst zos; do
  [ -f "${dir}/${base}.${ext}" ] || die "missing ${dir}/${base}.${ext}"
done
[ -f "${dir}/SHA256SUMS" ] || die "missing ${dir}/SHA256SUMS"

(
  cd "${dir}"
  sha256sum --check --strict SHA256SUMS
)

zstd -q -t "${dir}/${base}.img.zst"
disk_bytes="$(zstd -dc "${dir}/${base}.img.zst" | wc -c)"
if [ "${disk_bytes}" -ge "${MAX_DISK_BYTES}" ]; then
  die "disk image is ${disk_bytes} bytes, the limit is under ${MAX_DISK_BYTES}"
fi
echo "disk image: ${disk_bytes} bytes (< ${MAX_DISK_BYTES})"

qcow2_info="$(qemu-img info --output=json "${dir}/${base}.qcow2")"
grep -q '"format": "qcow2"' <<<"${qcow2_info}" || die "${base}.qcow2 is not a qcow2 image"
grep -q "\"virtual-size\": ${disk_bytes}," <<<"${qcow2_info}" ||
  die "${base}.qcow2 virtual size differs from the raw disk (${disk_bytes} bytes)"

vhdx_info="$(qemu-img info --output=json "${dir}/${base}.vhdx")"
grep -q '"format": "vhdx"' <<<"${vhdx_info}" || die "${base}.vhdx is not a vhdx image"
grep -q "\"virtual-size\": ${disk_bytes}," <<<"${vhdx_info}" ||
  die "${base}.vhdx virtual size differs from the raw disk (${disk_bytes} bytes)"
if grep -q '"dirty-flag": true' <<<"${vhdx_info}"; then
  die "${base}.vhdx has dirty-flag set"
fi
qemu-img check -f vhdx "${dir}/${base}.vhdx" >/dev/null ||
  die "${base}.vhdx failed qemu-img check"

"${zetik_image}" verify-ova "${dir}/${base}.ova"

if [ -f "${dir}/${base}.trust-root.pub" ]; then
  arch="${base##*-}"
  case "${arch}" in
    x86_64 | aarch64)
      "${zetik_image}" verify-zos --trust-root "${dir}/${base}.trust-root.pub" \
        --arch "${arch}" --edition "${edition}" --zos "${dir}/${base}.zos"
      ;;
    *) die "cannot infer arch from base ${base} (expected -x86_64 or -aarch64)" ;;
  esac
fi

echo "artifacts OK: ${base} (${edition})"
