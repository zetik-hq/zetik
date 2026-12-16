---
status: accepted
---

# Non-blocking 30-day .zlic grace period, monotonic clock guard, and VM-resilient fingerprint

Offline PQC Licenses (`.zlic`) transition through a three-state machine: `Valid`, `Grace` (`J+1` through `J+30`, displaying UI banners while keeping 100% of production printing and automation active), and `Expired` (`> J+30`, locking Enterprise authoring, new Hub enrollments, and Air-Gap diagnostics while preserving `EdgePrint` and existing template printing under the Zero Factory Stoppage doctrine). To detect clock rollback without internet NTP or false halts on an uninitialized RTC, `zetik-license` persists a monotonic wall-clock high-water mark anchored to SQLite and `print_ledger` timestamps; a large backward clock jump transitions the node into a `Grace`/warning state rather than halting production. Within one process, the mark advances at most by the elapsed monotonic time plus the drift tolerance, so a transient forward clock spike cannot persist a far-future mark that would expire the license; the spike is audited as a forward-jump warning. Hardware Fingerprints (`NODE-XXXX-XXXX-XXXX`) derive from a persisted node seed combined with machine-id/DMI signals (the Hub stores its seed in PostgreSQL encrypted under the CA master key) and provide an explicit administrator re-bind workflow for VM live migrations on XCP-ng, Proxmox, and VMware.

## Considered Options

- **Strict hardware-locked fingerprint (DMI + MAC + disk serial) with hard lockout on rollback or J+30 expiration.** Rejected because VM live migrations or administrative renewal delays would halt active 3x8 factory lines.
- **Pure wall-clock check with no monotonic high-water mark and no hardware binding.** Rejected because trivial OS clock adjustments would bypass expiration indefinitely.
- **Three-state non-blocking lifecycle + monotonic `print_ledger` high-water mark + persisted node seed with admin re-bind** (chosen).

## Consequences

- Existing production label printing is never interrupted by license expiration, clock drift, or hypervisor migration.
- A root attacker rolling the OS clock backward triggers an auditable grace/warning transition rather than a hard spooler stop, an intentional trade-off favoring factory continuity.
