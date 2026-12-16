---
status: accepted
---

# Split ERP connectors out of the OT Bridge into EPIC 4.2

EPIC 4.1 delivers only the OT Bridge: the commercial `crates/enterprise/zetik-ot` crate (OPC-UA, Modbus TCP, and Sparkplug B PLC connectors, Closed-Loop Vision, Inline Coders) plus its neutral seams in `zetik-edge`, `zetik-license`, and the UI. The Enterprise ERP Connector crate `zetik-erp` (SAP S/4HANA and ECC IDoc, Microsoft Dynamics 365 OData v4, Sage X3) and the `GPL-3.0-or-later` ERPNext and Dolibarr addons in `addons/` move to EPIC 4.2, and the Web Portal moves to EPIC 4.3. EPIC 4.1 still reserves the ERP seam: the `EdgeCapability::EnterpriseErp` gate and the `ERP` value of `print_jobs.source` ship with migration `020_ot_bridge_schema`, so EPIC 4.2 needs no schema rebuild of `print_jobs`. This extends ADR-0002: orthogonal engineering tracks with different test environments ship in separate EPICs.

## Considered Options

- **Ship OT and ERP connectors together in EPIC 4.1.** Rejected: shop-floor PLC simulators and ERP sandbox fixtures are unrelated test environments, and one EPIC would carry both blast radii.
- **Ship ERP first.** Rejected: the closed vision loop is the safety-relevant feature for pharma lines, and ERP jobs already arrive through the REST API.
- **OT Bridge in EPIC 4.1, ERP connectors in EPIC 4.2, ERP seam reserved now** (chosen).

## Consequences

- EPIC 4.1 stays verifiable with in-process Tokio simulators inside `scripts/verify.sh`.
- `EdgeCapability::EnterpriseErp` exists before any runtime serves it; Community refuses it like the other three OT capabilities.
- `PROGRESS.md` reflects the EPIC 4.1 / 4.2 / 4.3 renumbering when EPIC 4.1 closes.
