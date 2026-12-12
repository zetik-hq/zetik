---
status: accepted
---

# Open Core split for Air-Gap Diagnostics and PQC Licensing

Flight Recorder, geometric PII Scrubber, `.zdiag`/`.zfix` codecs, and `zetik assist replay` live in `crates/zetik-assist` under `AGPL-3.0-only`, while their HTTP and UI exposure in `zetik-edge` is gated behind the existing neutral `EdgeCapability::AirGapDiagnostics` entitlement port (disabled in `CommunityEntitlementProvider`, enabled via `.zlic` in `zetik-edge-enterprise`). Commercial `.zlic` verification, the 30-day non-blocking grace state machine, hardware fingerprinting, and Fountain Code QR activation live in a dedicated commercial crate `crates/enterprise/zetik-license` consumed by `zetik-edge-enterprise` and `zetik-hub`. This preserves architecture contract `00.1`, keeps `zetik-edge` Community completely free of license enforcement, and lets NIS2/pharma CISOs audit the exact PII Scrubber implementation in public AGPL source.

## Considered Options

- **Place all diagnostics and licensing in `crates/enterprise/*`.** Rejected because it breaks contract `00.1` and prevents customers from auditing the PII Scrubber in the open-source core.
- **Place `.zlic` verification in `AGPL-3.0-only` crates.** Rejected because commercial license enforcement belongs strictly in `crates/enterprise/*` to preserve Open Core purity.
- **AGPL diagnostic library + neutral Enterprise capability gate + commercial `crates/enterprise/zetik-license`** (chosen).

## Consequences

- `scripts/check-open-core-boundary.sh` continues to enforce zero Community-to-Enterprise dependencies.
- `zetik-edge-enterprise` replaces its static `EnterpriseEntitlementProvider` with a `.zlic`-backed provider from `zetik-license`.
- An AGPL fork could theoretically re-wire `zetik-assist` codecs locally, which is an accepted trade-off under AGPLv3 copyleft in exchange for CISO auditability.
