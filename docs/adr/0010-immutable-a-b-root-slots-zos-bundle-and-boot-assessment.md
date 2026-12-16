---
status: accepted
---

# Immutable A/B Root Slots, cold-signed `.zos` bundles, and a 5-second Boot Assessment Window

The Zetik OS Appliance boots from one of two read-only, `dm-verity`-protected A/B Root Slots, each paired with its own Unified Kernel Image, chosen by `systemd-boot` from Boot Loader Specification entries on the ESP. Updates ship as a single OS Update Bundle (`.zos`): 8-byte magic `ZTK\x01OS\x00\x00`, 1-byte `SuiteId` `0x03` (`Ed25519SlhDsaSha2_256s`), a canonical RFC 8949 CBOR `OsUpdateManifest`, a composite Cold Root signature over `magic || suite_id || manifest_cbor` under `Domain::ColdRelease`, and Zstd-compressed rootfs, `dm-verity`, and UKI streams. The pure-Rust updater verifies both signatures and every `SHA-512` digest before it writes the passive slot, takes a pre-update SQLite snapshot of `/var`, and arms a single-shot boot entry (`+1-0`, one try). On the next boot `zetik-boot-assess` has a 5-second Boot Assessment Window, measured from userspace start and distinct from hypervisor or firmware POST time, to confirm `zetik-edge` loopback health, the spooler self-test, and SQLite integrity. Success blesses the entry and appends `SYSTEM_UPDATE_BLESSED` to `print_ledger`; failure or timeout reboots, `systemd-boot` skips the now-bad entry, and the previously blessed slot appends `SYSTEM_UPDATE_ROLLBACK`.

## Considered Options

- **Package-manager updates on a mutable root (`apt`).** Rejected: an interrupted or partial upgrade can leave a line unable to print, and the result is not reproducible or verifiable as one artifact.
- **Separate rootfs, verity, and kernel downloads.** Rejected: air-gapped file transfers can mismatch the three pieces.
- **Multi-try boot counting (`+3`).** Rejected: a broken release would reboot up to three times on a running packaging line before rolling back.
- **Immutable A/B Root Slots, one cold-signed `.zos` bundle, single-shot boot counting, and a 5-second Boot Assessment Window** (chosen).

## Consequences

- The `.zos` signature reuses the offline Zetik Cold Root and `Domain::ColdRelease` shared with the IQ `ReleaseManifest`, keeping the two-tier trust chain of ADR-0005 unchanged.
- Boot counting is plain BLS file renaming, so `zetik-os` emulates it in a directory-backed `ApplianceHost` and the whole update, bless, and rollback flow runs inside `scripts/verify.sh`; real firmware boots stay in the dedicated QEMU workflow of ADR-0002.
- The pre-update SQLite snapshot keeps a rollback to the previous binary safe from forward-only schema migrations.
- `SYSTEM_UPDATE_BLESSED` and `SYSTEM_UPDATE_ROLLBACK` are canonical `print_ledger` event types exported by `zetik-edge`.
