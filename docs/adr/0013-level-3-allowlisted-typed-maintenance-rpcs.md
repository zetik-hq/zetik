---
status: accepted
---

# Level-3 Tele-Maintenance as allowlisted typed RPCs

Enterprise appliance maintenance extends `zetik-assist` with `AssistLevel::Level3`, a closed set of strictly typed RPCs carried over the existing zero-SSH HTTPS 443 Yamux PQC tunnel: `get_slot_status`, bounded `get_unit_logs` restricted to `zetik-*` units, `get_host_diagnostics` (network, disk, NTP, mounts), `restart_zetik_service`, `trigger_ab_rollback`, and `check_dr_status`. There is no interactive shell and no arbitrary command execution. Level 3 is gated by the neutral `EdgeCapability::TeleMaintenanceLevel3` capability: allowed for Enterprise under a `Valid` or `Grace` Offline PQC License, refused with `403 Forbidden` naming the Enterprise edition in Community and when the license is `Expired`. Every Level-3 request, exit status, and truncated output digest is appended to the client's `print_ledger` as `SUPPORT_ASSIST_ACTION`.

## Considered Options

- **Remote root shell over the tunnel.** Rejected: unauditable, and unacceptable to pharma and defense customers.
- **A generic command allowlist (`argv` patterns).** Rejected: argument injection and drift; typed RPCs make the attack surface the Rust enum.
- **Allowlisted typed RPCs behind `EdgeCapability::TeleMaintenanceLevel3`, audited in `print_ledger`** (chosen).

## Consequences

- The capability gate and edition split follow ADR-0003; community `zetik-os` only exposes the typed host operations the enterprise RPCs call.
- Each new maintenance action is a code change reviewed as a new enum variant, never a configuration entry.
- Output is truncated and digested before it reaches the ledger, so audit rows stay bounded.
