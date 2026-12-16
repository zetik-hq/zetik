---
status: accepted
---

# Open Core boundary for OT and ERP integrations

All PLC, Closed-Loop Vision, and Inline Coder runtimes live in the commercial `crates/enterprise/zetik-ot` crate (`LICENSE-COMMERCIAL`, `publish = false`), composed inside `zetik-edge-enterprise`. Community `zetik-edge` owns only neutral vocabulary in its `ot` module: ISO Grade DTOs in integer tenths, the PLC Handshake Profile, the Vision Escalation Policy, the `OtBridgePort` trait with its Community `DisabledOtBridgePort` default, the ledger event types `VISION_GRADED`, `VISION_REJECTED`, `PLC_LINE_STOP`, and `CODER_DISPATCHED`, and the OT schema of migration `020_ot_bridge_schema`. Four Enterprise capabilities gate the feature: `OtPlcConnectors`, `VisionClosedLoop`, `InlineCoders`, and `EnterpriseErp`. Community refuses them with `403 Forbidden` naming the Enterprise edition. `zetik-license` enables them in `Valid`, `Grace`, and `Expired` states, because a lapsed license must never stop a line (ADR-0008, Zero Factory Stoppage). This extends ADR-0003 to OT and ERP.

## Considered Options

- **Put the PLC protocols in an AGPL crate and gate only the UI.** Rejected: the protocol runtimes are the commercial value, and gating only the UI leaves them usable by any AGPL build.
- **Stop OT runtimes once the grace period expires.** Rejected: stopping a packaging line over a license date violates the Zero Factory Stoppage contract that `HubSync` and `CompliancePart11` already follow.
- **Neutral DTOs and ports in Community `zetik-edge`, runtimes in commercial `zetik-ot`, non-blocking Enterprise capabilities** (chosen).

## Consequences

- `scripts/check-open-core-boundary.sh` keeps enforcing zero Community-to-Enterprise dependencies and adds `zetik-edge/src/ot.rs` and `zetik-ot/src/lib.rs` to its no-float list.
- Community stores and migrates the OT tables, so a site that upgrades to Enterprise keeps its rows and ledger chain.
- `zetik-ot` depends on `zetik-edge`, never the reverse; Enterprise composes the runtime by setting `EdgeServerConfig::ot_bridge`.
