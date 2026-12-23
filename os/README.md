# Zetik OS Appliance image recipes

Declarative, rootless recipes for the Zetik OS Appliance disk image, plus the
packager that turns a built image into its distribution formats. See ADR-0010
(A/B slots, `.zos`, Boot Assessment) and ADR-0012 (`zetik-os`, zero-shell
console).

These recipes are decoupled from `scripts/verify.sh` (ADR-0002). The local
gate only lints the scripts (`scripts/check-os-recipes.sh`) and checks the
recipe files and the packager through Rust tests in `crates/zetik-os/tests/`
(`os_recipes.rs`, `image_cli.rs`, `ova_packaging.rs`). None of these need root,
KVM, or `mkosi`. Building and booting real images runs in the containerized
QEMU workflow.

To test an image change before pushing it, run `os/scripts/local-smoke.sh`.
It builds the binaries and the image the way the CI job does and boots the
image with `qemu-smoke.sh`; its `--help` lists the options. To debug a boot,
pass a systemd unit with `--extra-unit`: it is injected through SMBIOS like
the CI probe, without modifying the image, and its output lands in
`serial.log`.

## Targets

| Target | Value |
| --- | --- |
| Architectures | x86_64 (UEFI), aarch64 (Arm EBBR) |
| Disk | < 2 GB: 1900 MiB virtual disk by default |
| RAM | >= 512 MB guest memory (1024 MiB default in the OVF) |
| Boot Assessment Window | 5 s, measured from userspace |

**aarch64 requires Arm EBBR firmware**: UEFI boot services with a devicetree
or ACPI handoff, as U-Boot's EFI loader or EDK2 provide. systemd-boot and the
Unified Kernel Image need nothing else. Boards without EBBR firmware are not
supported.

**The 5 s Boot Assessment Window is not the boot time.** It starts when
`zetik-boot-assess.service` runs in userspace and covers only the edge
probes. Hypervisor or board firmware POST, the bootloader, and the kernel
come before it and do not count against it. A slow POST never fails an
assessment; a slot whose edge cannot pass its probes within 5 s of userspace
reaching that unit does.

## Disk layout

GPT, built by `systemd-repart` from `mkosi/mkosi.repart/`:

| Partition | Size | Content |
| --- | --- | --- |
| ESP (vfat) | 256 MiB | systemd-boot, UKIs of both slots |
| Slot A root | 512 MiB | read-only erofs, dm-verity data |
| Slot A verity | 32 MiB | dm-verity hash tree |
| Slot B root | 512 MiB | empty (`_empty` label) until the first update |
| Slot B verity | 32 MiB | empty |
| /var | rest of the disk | created on first boot |

The image itself is 1344 MiB. The packager grows the virtual disk to 1900 MiB,
so /var gets about 550 MiB; give the VM a larger disk and /var takes the extra
space on first boot.

`zetik-var-setup.service` (`/usr/lib/zetik/var-setup.sh`) creates /var on the
first boot:

- `/dev/tpmrm0` present: LUKS2, bound to the TPM2 (PCR 7) by
  `systemd-repart --tpm2-device=auto`, opened with `systemd-cryptsetup`.
- No TPM2: an unencrypted ext4 volume. Secrets under `/var/lib/zetik` keep
  their application-level encryption.

On later boots it opens whichever volume exists. A TPM2-bound volume whose
TPM2 has disappeared fails closed; the script never creates a fresh plain
volume next to it.

Only partitions of the boot disk count: the disk that holds the ESP
systemd-boot reports in `LoaderDevicePartUUID`. A USB stick or second disk
carrying a `zetik-var` label is ignored. The unit is ordered after
`tpm2.target`, which `systemd-tpm2-generator` pulls in only when the firmware
reports a TPM2; it then waits for `/dev/tpmrm0`, so a slow TPM driver cannot
make the first boot pick a plain volume.

## Units

All in `mkosi/mkosi.extra/usr/lib/systemd/system/`, enabled by
`10-zetik.preset`:

| Unit | Role |
| --- | --- |
| `zetik-var-setup.service`, `var.mount` | first-boot /var, then mount |
| `zetik-boot-prepare.service` | keeps or restores the pre-update database before the edge starts |
| `zetik-edge.service` | the edge daemon; the console's proxy drop-in lands in `zetik-edge.service.d/` |
| `zetik-boot-assess.service` | Boot Assessment, `Before=boot-complete.target`, reboots on failure |
| `zetik-tui.service` | the console on tty1 |
| `zetik-dr-backup.timer` | daily `.zdr` DR export |

Boot order: `zetik-var-setup` -> `var.mount` -> `zetik-boot-prepare` ->
`zetik-edge` -> `zetik-boot-assess` -> `boot-complete.target`.

systemd-boot counts tries on the UKI entry of an updated slot. Reaching
`boot-complete.target` lets `systemd-bless-boot.service` mark it good. A
failed assessment exits 2 (or hits the 10 s unit timeout backstop) and
triggers `reboot.target` without blessing, so systemd-boot falls back to the
previous slot.

The console has no login or shell behind it: `mkosi.postinst.chroot` masks
every getty, `debug-shell`, `rescue`, and `emergency`, locks root, and sets its
shell to `nologin` (`RootShell=` in `mkosi.conf` does the same).

The daily DR export runs only once a DR Recovery Keypair is installed
(`/var/lib/zetik/dr/recovery.ek`). It writes to `/var/lib/zetik/dr-exports`
unless `ZETIK_DR_EXPORT_DIR` in `/var/lib/zetik/dr/export.env` points at a
mounted share.

## Build (rootless)

Both `community` (default, `AGPL-3.0-only`, bundles `zetik-edge`) and
`enterprise` (Commercial, built from the private Enterprise repository per ADR-0019) share the same immutable A/B Root Slot
foundation:

```sh
os/scripts/build.sh --arch x86_64 --edition community \
    --bin-dir target/x86_64-unknown-linux-musl/release \
    --trust-root cold-root.pub --out build/community/x86_64
```

The script refuses to run as root. mkosi builds the image in a user namespace
with the programs installed on the host, without a tools tree.
`os/scripts/build-in-container.sh` provides them in a Debian trixie container.

Both scripts accept `--package-cache DIR` to keep the downloaded Debian packages
between builds. Release builds leave it out, so they never read a package that
an earlier build stored.

## Package (no ovftool)

```sh
ZETIK_IMAGE=target/release/zetik-image os/scripts/package.sh --arch x86_64 \
    --edition community --version 1.4.0 --min-schema 7 \
    --image-dir build/community/x86_64 \
    --seed-file /media/offline/cold-root.seed --out dist
```

Outputs `zetik-os-<edition>-<version>-<arch>`:

- `.ova`: DSP0243 archive with the OVF descriptor first, the SHA-256 `.mf`
  manifest, and a streamOptimized VMDK from `qemu-img`. `zetik-image ova`
  writes it; `zetik-image verify-ova` checks it.
- `.qcow2`: `qemu-img convert -c`.
- `.vhdx`: dynamic Hyper-V Gen2 VHDX (`qemu-img convert -f raw -O vhdx -o subformat=dynamic`).
- `.img.zst`: the raw disk, zstd-compressed.
- `.zos`: the signed update bundle (slot A rootfs, verity tree, UKI, roothash),
  which `zetik-os update` verifies against the trust root.
- `SHA256SUMS`.
