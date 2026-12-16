#!/usr/bin/env bash
# Boots a packaged Zetik OS qcow2 under QEMU + UEFI with 512 MB of RAM and
# checks the first boot:
#
#   - systemd-repart runs and /var is mounted from its own volume
#   - the edge daemon answers GET /healthz with 200
#
# The edge daemon listens on loopback only, so a probe unit runs inside the
# guest. It is passed as a systemd credential (systemd.extra-unit.*) in an
# SMBIOS type 11 string, since fw_cfg caps file names at 55 characters, and
# pulled in through the kernel command line, which reaches the UKI the same
# way; the image is not modified. The probe prints `zetik-ci:` lines on the
# serial console.
#
# Usage:
#   os/scripts/qemu-smoke.sh --arch <x86_64|aarch64> [--edition <community|enterprise>] \
#       --qcow2 FILE --work DIR [--timeout SECONDS] [--extra-unit FILE]
#
#   --edition     expected edition in /usr/lib/zetik/edition (default: community)
#
#   --work        scratch directory: overlay disk, UEFI vars, serial.log
#   --timeout     seconds to wait for the probe, default 900 (TCG is slow)
#   --extra-unit  another systemd unit to inject and start the same way, for
#                 debugging a boot; set StandardOutput=journal+console in it
#                 to see its output in serial.log
set -euo pipefail

readonly MEMORY_MB=512
readonly PROBE_UNIT=zetik-ci-probe.service

usage() {
  sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

die() {
  echo "qemu-smoke.sh: $*" >&2
  exit 1
}

arch=""
edition="community"
qcow2=""
work=""
timeout=900
extra_unit=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --arch) arch="${2:-}"; shift 2 ;;
    --edition) edition="${2:-}"; shift 2 ;;
    --qcow2) qcow2="${2:-}"; shift 2 ;;
    --work) work="${2:-}"; shift 2 ;;
    --timeout) timeout="${2:-}"; shift 2 ;;
    --extra-unit) extra_unit="${2:-}"; shift 2 ;;
    -h | --help) usage ;;
    *) die "unknown argument: $1" ;;
  esac
done
[ -n "${arch}" ] && [ -n "${qcow2}" ] && [ -n "${work}" ] || usage
case "${edition}" in
  community | enterprise) ;;
  *) die "unsupported edition ${edition} (community or enterprise)" ;;
esac
[ -f "${qcow2}" ] || die "missing ${qcow2}"
[ -z "${extra_unit}" ] || [ -f "${extra_unit}" ] || die "missing ${extra_unit}"

case "${arch}" in
  x86_64)
    qemu="qemu-system-x86_64"
    machine=(-machine q35)
    console=ttyS0
    code=/usr/share/OVMF/OVMF_CODE_4M.fd
    vars=/usr/share/OVMF/OVMF_VARS_4M.fd
    ;;
  aarch64)
    qemu="qemu-system-aarch64"
    # Avoid `-cpu max` under TCG: QEMU 10.2 + AAVMF 2025.11 stalls in firmware
    # init before BdsDxe when newer ARMv8/v9 extensions are exposed. Native
    # aarch64 with KVM still overrides this with `-cpu host` below.
    machine=(-machine virt -cpu cortex-a72)
    console=ttyAMA0
    code=/usr/share/AAVMF/AAVMF_CODE.fd
    vars=/usr/share/AAVMF/AAVMF_VARS.fd
    ;;
  *) die "unsupported arch ${arch} (x86_64 or aarch64)" ;;
esac
for tool in "${qemu}" qemu-img; do
  command -v "${tool}" >/dev/null || die "${tool} is not installed"
done
for file in "${code}" "${vars}"; do
  [ -f "${file}" ] || die "missing UEFI firmware ${file}"
done

accel=(-accel tcg)
if [ -w /dev/kvm ] && [ "$(uname -m)" = "${arch}" ]; then
  accel=(-accel kvm -cpu host)
fi

mkdir -p "${work}"
overlay="${work}/disk.qcow2"
serial="${work}/serial.log"
qemu-img create -q -f qcow2 -F qcow2 -b "$(realpath "${qcow2}")" "${overlay}"
cp "${vars}" "${work}/vars.fd"
: >"${serial}"

# Every `$$` is a literal `$` for bash once systemd has parsed the unit.
cat >"${work}/${PROBE_UNIT}" <<'UNIT'
[Unit]
Description=CI first-boot probe
After=zetik-edge.service local-fs.target
Wants=zetik-edge.service

[Service]
Type=oneshot
StandardOutput=journal+console
ExecStart=/usr/bin/bash -c 'echo "zetik-ci: edition=$$(tr -d "[:space:]" </usr/lib/zetik/edition 2>/dev/null || echo missing)"; echo "zetik-ci: var-source=$$(findmnt -n -o SOURCE /var)"; for _ in $$(seq 1 120); do if status=$$( (printf "GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n" >&3; head -n 1 <&3) 3<>/dev/tcp/127.0.0.1/4175 2>/dev/null ); then echo "zetik-ci: healthz=$${status}"; exit 0; fi; sleep 1; done; echo "zetik-ci: healthz=unreachable"; exit 1'
UNIT

cmdline="console=${console} systemd.journald.forward_to_console=1 systemd.wants=${PROBE_UNIT}"
probe_b64="$(base64 -w0 "${work}/${PROBE_UNIT}")"
smbios=(
  -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.${PROBE_UNIT}=${probe_b64}"
)
if [ -n "${extra_unit}" ]; then
  extra_name="$(basename "${extra_unit}")"
  cmdline="${cmdline} systemd.wants=${extra_name}"
  smbios+=(
    -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.${extra_name}=$(base64 -w0 "${extra_unit}")"
  )
fi

"${qemu}" "${machine[@]}" "${accel[@]}" -m "${MEMORY_MB}" -smp 2 \
  -nographic -no-reboot \
  -drive "if=pflash,format=raw,readonly=on,file=${code}" \
  -drive "if=pflash,format=raw,file=${work}/vars.fd" \
  -drive "if=virtio,format=qcow2,file=${overlay}" \
  -netdev user,id=net0 -device virtio-net-pci,netdev=net0,romfile= \
  -smbios "type=11,value=io.systemd.stub.kernel-cmdline-extra=${cmdline}" \
  "${smbios[@]}" \
  -serial "file:${serial}" -monitor none -display none &
qemu_pid=$!
trap 'kill "${qemu_pid}" 2>/dev/null || true' EXIT

deadline=$((SECONDS + timeout))
until grep -q 'zetik-ci: healthz=' "${serial}"; do
  kill -0 "${qemu_pid}" 2>/dev/null || die "QEMU exited before the probe ran; see ${serial}"
  [ "${SECONDS}" -lt "${deadline}" ] || die "no probe result after ${timeout} s; see ${serial}"
  sleep 5
done

failed=0
if grep -q 'systemd-repart' "${serial}"; then
  echo "first boot: systemd-repart ran"
else
  echo "first boot: no systemd-repart output on the console" >&2
  failed=1
fi
var_source="$(grep -o 'zetik-ci: var-source=[^[:space:]]*' "${serial}" | head -n 1 | cut -d= -f2)"
if [ -n "${var_source}" ]; then
  echo "first boot: /var is mounted from ${var_source}"
else
  echo "first boot: /var is not a separate mount" >&2
  failed=1
fi
found_edition="$(grep -o 'zetik-ci: edition=[^[:space:]]*' "${serial}" | head -n 1 | cut -d= -f2)"
if [ "${found_edition}" = "${edition}" ]; then
  echo "first boot: edition=${found_edition}"
else
  echo "first boot: expected edition=${edition}, got '${found_edition}'" >&2
  failed=1
fi
if grep -Eq 'zetik-ci: healthz=HTTP/1\.[01] 200' "${serial}"; then
  echo "first boot: /healthz answered 200"
else
  echo "first boot: /healthz did not answer 200" >&2
  grep 'zetik-ci: healthz=' "${serial}" >&2
  failed=1
fi
[ "${failed}" -eq 0 ] || die "first-boot smoke failed; see ${serial}"
echo "QEMU smoke OK (${edition}, ${arch}, ${MEMORY_MB} MB)"
