---
status: accepted
---

# `zetik-os` crate, single `ApplianceHost` port, and a zero-shell console

All Zetik OS Appliance userland lives in one `AGPL-3.0-only` community crate, `zetik-os`: the `.zos` verifier and slot writer, boot assessment, the `.zdr` engine, the `systemd-networkd` drop-in writer, and the static `musl` `zetik-tui` console. Every side effect on the machine (passive A/B Root Slot streams, ESP boot entries, drop-ins, the persistent `/var` state root, the loopback `zetik-edge` API, reboot and bless hooks) goes through a single `ApplianceHost` trait. `FileApplianceHost` implements it over a directory tree, emulating `systemd-boot` boot counting, so the update, rollback, DR, and console flows run in integration tests without root, real disks, or UEFI firmware. Host writes are confined under configured roots without following symlinks, and every uploaded file has a named byte cap checked before allocation. The console uses `ratatui` `0.30.2` and `crossterm` `0.29.0`, talks to `zetik-edge` over loopback HTTP only, and offers no shell escape.

## Considered Options

- **Several small crates (updater, DR, TUI).** Rejected: they share the host port, path guards, and error type, and splitting them would multiply manifests and cross-crate seams for no isolation gain.
- **Shelling out to `systemctl`, `bootctl`, and `ip`.** Rejected: untestable without root, and a shell surface the console must not expose.
- **An `ncurses` console.** Rejected: C dependency, not static-`musl` friendly.
- **One `zetik-os` crate behind a single `ApplianceHost` port with a file-backed test host, and a `ratatui` console** (chosen).

## Consequences

- `zetik-os` depends on no enterprise crate and on no crypto crate other than `zetik-crypto`, preserving ADR-0003; Level-3 maintenance stays in the enterprise tunnel (ADR-0013).
- `ruzstd` and `miniz_oxide` are reused from the workspace; `"Zlib"` joins the `cargo-deny` license allowlist for `foldhash` (via `hashbrown`) under `ratatui`. The `openssl`, `openssl-sys`, `native-tls`, and `openssl-probe` bans stay in place.
- A production host backed by real block devices and `systemd` can replace `FileApplianceHost` without changing update, DR, or console logic.
- Image assembly and QEMU boot tests stay outside `scripts/verify.sh`, as ADR-0002 requires.
