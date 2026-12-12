---
status: accepted
---

# Mandatory geometry-preserving PII Scrubber for .zdiag exports

Every `.zdiag` export unconditionally passes through a geometry-preserving PII Scrubber with no bypass flag. The scrubber preserves template IR geometry, printer DPI and protocol, GS1 Application Identifiers, `0x1D`/FNC1 separators, fixed template boilerplate, and exact character lengths and character classes (`A-Z` -> `X`, `a-z` -> `x`, `0-9` -> `9`, with valid recomputed GS1 Mod-10 check digits and valid synthetic `YYMMDD` dates). All dynamic ERP variable values (including GTINs, lots, serials, SSCC serial portions, customer names, addresses, and free text), raw printer text fields outside structural commands, operator identifiers, IP addresses, hostnames, and credentials are redacted before hybrid KEM encryption.

## Considered Options

- **Preserve GTIN (AI `01`) and dates (AI `15`/`17`) in cleartext.** Rejected because product GTINs and production dates can still reveal confidential SKU schedules or customer batches in defense and pharma environments.
- **Offer an optional `--unscrubbed` administrator flag.** Rejected because an unredacted escape hatch undermines CISO sign-off for air-gapped exports and invites accidental PII leaks.
- **Mandatory length- and class-preserving scrubbing across all dynamic values with zero bypass** (chosen).

## Consequences

- `zetik assist replay` reproduces exact thermal line wrapping, `auto_shrink`, dot-snapping, and GS1 barcode module counts on synthetic data without exposing confidential production data.
- `zetik-gs1` and `zetik-expr` receive structurally valid synthetic inputs (valid check digits and calendar dates) during replay.
