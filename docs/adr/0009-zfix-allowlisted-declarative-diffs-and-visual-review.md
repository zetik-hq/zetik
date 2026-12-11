---
status: accepted
---

# Strictly allowlisted declarative .zfix patches with digest-bound visual review

Signed Configuration Patches (`.zfix`, signed with `Ed25519 + SLH-DSA-SHA2-256s` under `Domain::ColdRelease`) may carry only typed, allowlisted declarative mutations: printer endpoint tuning (DPI, offsets, protocol, registration), printer pool failover thresholds, watched-folder and MQTT operational tuning, and optional template or fragment imports strictly into `DRAFT` state (never `APPROVED_PROD`). Applying a `.zfix` requires a two-step preview-then-apply flow: the dry-run preview renders a human-readable diff and issues a confirmation token bound to the `.zfix` `SHA-512` digest, and atomic application logs a `SUPPORT_ASSIST_ACTION` entry in `print_ledger`.

## Considered Options

- **Allow `.zfix` to directly update `APPROVED_PROD` templates or run arbitrary SQL/system commands once signed by Cold Root.** Rejected because it creates a remote-code-execution surface and violates FDA 21 CFR Part 11 Four-Eyes separation of duties.
- **Typed allowlisted declarative diffs + `DRAFT`-only template imports + SHA-512 digest-bound preview confirmation** (chosen).

## Consequences

- Support patches can never bypass Four-Eyes QA review or execute arbitrary host commands, even with a valid Cold Root signature.
- Every applied `.zfix` is cryptographically traceable in the chained `print_ledger` by its `SHA-512` digest and confirming administrator.
