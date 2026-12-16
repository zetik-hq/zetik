#!/bin/bash
# Provisions and opens the persistent /var volume (zetik-var-setup.service).
#
# First boot: create the partition in the free space after slot B.
#   - /dev/tpmrm0 present: LUKS2 bound to the TPM2 (PCR 7).
#   - no TPM2: an unencrypted ext4 volume; secrets keep their app-level
#     encryption.
# Later boots: open the volume that exists. An encrypted volume whose TPM2 is
# gone fails closed: the script never falls back to a fresh plain volume, which
# would hide the existing data.
#
# Only partitions of the boot disk count: the disk holding the ESP that
# systemd-boot reports in LoaderDevicePartUUID. A disk plugged in later that
# carries a zetik-var label is never opened, linked, or provisioned.
#
# Either way the volume ends up behind /dev/zetik/var for var.mount.
#
# ZETIK_VAR_SETUP_ROOT prefixes every /dev and /sys path; the tests point it
# at a fake tree. It is unset on the appliance.
set -euo pipefail

readonly ROOT="${ZETIK_VAR_SETUP_ROOT:-}"
readonly DEFINITIONS=/usr/lib/zetik/repart.d
readonly LUKS_LABEL=zetik-var-luks
readonly PLAIN_LABEL=zetik-var
readonly MAPPING=zetik-var
readonly LINK_DIR="${ROOT}/dev/zetik"
readonly UDEV_RULE="${ROOT}/run/udev/rules.d/90-zetik-var.rules"
readonly TPM_DEVICE="${ROOT}/dev/tpmrm0"
readonly TPM_PCRS=7
readonly LOADER_PART_UUID="${ROOT}/sys/firmware/efi/efivars/LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"

# Kernel name of the boot disk (e.g. vda, nvme0n1). The partition UUID comes
# from udev's by-partuuid links: kernels before 6.13 leave PARTUUID out of a
# partition's uevent.
boot_disk() {
  local uuid link name part
  if [ ! -r "${LOADER_PART_UUID}" ]; then
    echo "zetik-var-setup: the boot loader did not report the boot partition" >&2
    return 1
  fi
  # 4 attribute bytes, then a NUL-terminated UTF-16LE string. efivarfs
  # refuses to seek, so tail reads it from a pipe rather than the file.
  # shellcheck disable=SC2002
  uuid="$(cat "${LOADER_PART_UUID}" | tail -c +5 | tr -d '\0')"
  link="${ROOT}/dev/disk/by-partuuid/${uuid,,}"
  udevadm wait --settle --timeout=60 "${link}" || true
  if [ -L "${link}" ]; then
    name="$(basename "$(readlink -f "${link}")")"
    for part in "${ROOT}"/sys/block/*/"${name}"; do
      if [ -d "${part}" ]; then
        basename "$(dirname "${part}")"
        return 0
      fi
    done
  fi
  echo "zetik-var-setup: boot partition ${uuid} not found" >&2
  return 1
}

# Device path of the boot-disk partition labeled $1, or nothing. The label
# comes from udev's probe of the GPT: a partition systemd-repart adds through
# BLKPG has no PARTNAME in its uevent.
by_label() {
  local uevent name label
  for uevent in "${ROOT}/sys/block/${BOOT_DISK}/${BOOT_DISK}"*/uevent; do
    [ -r "${uevent}" ] || continue
    name="$(sed -n 's/^DEVNAME=//p' "${uevent}")"
    label="$(udevadm info --query=property --property=ID_PART_ENTRY_NAME \
      --value "${ROOT}/dev/${name}")" || continue
    if [ "${label}" = "$1" ]; then
      printf '%s/dev/%s' "${ROOT}" "${name}"
      return 0
    fi
  done
}

provision() {
  local flavor="$1"
  shift
  echo "zetik-var-setup: creating the ${flavor} /var volume on ${BOOT_DISK}"
  systemd-repart --dry-run=no --definitions="${DEFINITIONS}/${flavor}" "$@" \
    "${ROOT}/dev/${BOOT_DISK}"
  udevadm settle
}

# systemd only sees a /dev symlink as a device once udev owns it, so the link
# also goes into a runtime udev rule; without it dev-zetik-var.device never
# shows up and var.mount times out.
link_var() {
  local kernel_name
  mkdir -p "${LINK_DIR}"
  ln -sfn "$1" "${LINK_DIR}/var"
  kernel_name="$(basename "$(readlink -f "$1")")"
  mkdir -p "$(dirname "${UDEV_RULE}")"
  printf 'SUBSYSTEM=="block", KERNEL=="%s", SYMLINK+="zetik/var"\n' \
    "${kernel_name}" > "${UDEV_RULE}"
  udevadm control --reload
  udevadm trigger --settle --action=change "$1"
}

BOOT_DISK="$(boot_disk)"
readonly BOOT_DISK

if [ -z "$(by_label "${LUKS_LABEL}")" ] && [ -z "$(by_label "${PLAIN_LABEL}")" ]; then
  if [ -c "${TPM_DEVICE}" ]; then
    provision tpm2 --tpm2-device=auto --tpm2-pcrs="${TPM_PCRS}"
  else
    provision plain
  fi
fi

luks="$(by_label "${LUKS_LABEL}")"
plain="$(by_label "${PLAIN_LABEL}")"
if [ -n "${luks}" ]; then
  if [ ! -c "${TPM_DEVICE}" ]; then
    echo "zetik-var-setup: /var is TPM2-bound but ${TPM_DEVICE} is missing" >&2
    exit 1
  fi
  if [ ! -e "${ROOT}/dev/mapper/${MAPPING}" ]; then
    systemd-cryptsetup attach "${MAPPING}" "${luks}" - tpm2-device=auto
  fi
  link_var "${ROOT}/dev/mapper/${MAPPING}"
elif [ -n "${plain}" ]; then
  link_var "${plain}"
else
  echo "zetik-var-setup: no /var volume after provisioning" >&2
  exit 1
fi
