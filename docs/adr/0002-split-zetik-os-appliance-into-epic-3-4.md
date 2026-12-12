---
status: accepted
---

# Split Zetik OS immutable A/B appliance into EPIC 3.4

Zetik OS immutable A/B appliance images (XCP-ng, KVM/Proxmox, VMware, DIN-rail ARM64/x86_64), bootloader auto-rollback, local TUI console, and 60-second encrypted DR backup/restore are split out of EPIC 3.3 into a dedicated EPIC 3.4. EPIC 3.3 delivers Air-Gap Diagnostics (`.zdiag`, Flight Recorder, geometric PII Scrubber, `zetik assist replay`, `.zfix`), PQC Offline Licensing (`.zlic`, 30-day non-blocking grace period, Fountain Code animated QR activation), and the `ReleaseManifest` / Level-3 contract seams consumed by EPIC 3.4. Keeping OS image pipelines separate prevents coupling `scripts/verify.sh` (Rust, TypeScript, Playwright) to host OS image builders (`mkosi`, `systemd-repart`, `qemu-img`, multi-arch UEFI/EBBR boot verification) that are absent from standard developer environments.

## Considered Options

- **Keep all of Zetik OS inside EPIC 3.3.** Rejected because it mixes two orthogonal engineering tracks and CI environments, inflating blast radius and delaying air-gap diagnostics and PQC licensing.
- **Keep Rust appliance userland (TUI, A/B updater crate, DR backup CLI) in EPIC 3.3 and move only OS image builders to EPIC 3.4.** Rejected because building an A/B boot controller and TUI without a bootable image to test them on creates unverified OS coupling.
- **Split all Zetik OS appliance deliverables into EPIC 3.4** (chosen).

## Consequences

- EPIC 3.3 remains 100% verifiable within `scripts/verify.sh`.
- Turnkey VM and DIN-rail appliance images ship in EPIC 3.4; EPIC 3.3 preserves the `ReleaseManifest` and Level-3 assist seams they rely on.
- `PROGRESS.md` will reflect the EPIC 3.3 / EPIC 3.4 split when EPIC 3.3 closes.
