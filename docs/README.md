# Zetik documentation

## Operations

- [Cold Root ceremony and PQC key lifecycle](ops/cold-root-ceremony.md):
  air-gapped Cold Root generation, License Delegation Certificates, offline
  `seal-release` signing, key rotation/revocation, and backup verification.
- [Central server production deployment](ops/server-deployment.md): deploying
  `zetik-hub`, `zetik-portal`, and `zetik-relay` under `ZETIK_ENV=production`,
  PostgreSQL 19 TLS, S3 Object Lock WORM, CLI TOTP bootstrap, and backup/restore.
- [Shop-floor Edge HA and Zetik OS Appliance operations](ops/edge-appliance-ops.md):
  3-node Raft HA clusters, immutable A/B `.zos` updates and 5-second rollback,
  `.zdr` disaster recovery, `zetik-assist` Kill Switch, `.zdiag`/`.zfix`, and
  `print_ledger` verification.
- [Incident response and 21 CFR Part 11 / NIS2 compliance](ops/incident-response-compliance.md):
  key compromise containment, ERP/PSP secret rotation, Edge mTLS rotation, and
  sanitary inspection audit dossier export.
- [Shadow Mode homologation guide](ops/shadow-mode-homologation.md): run a
  shadow campaign, choose a sink reply mode, issue the optical equivalence
  certificate, and know what the edge stores.
- [RFID lock key](ops/rfid-lock-key.md): where the key lives, backup and
  rotation.

## Migration

- [Legacy import support matrix](migrate/support-matrix.md): the ZPL II and TSPL
  commands the import reads.
- [Batch import of legacy streams](migrate/batch-import.md): one template per
  label structure, on the command line and the HTTP API (Pro edition).

## Decisions

- [ADR 0001: EAN-13 module floor at 0.249 mm with a 12X quiet zone](adr/0001-ean13-module-floor-and-quiet-zone.md)
- [ADR 0002: Split Zetik OS immutable A/B appliance into EPIC 3.4](adr/0002-split-zetik-os-appliance-into-epic-3-4.md)
- [ADR 0003: Open Core split for Air-Gap Diagnostics and PQC Licensing](adr/0003-open-core-split-air-gap-diagnostics-and-pqc-licensing.md)
- [ADR 0004: Hybrid KEM encryption and key custody for `.zdiag` bundles](adr/0004-zdiag-hybrid-kem-encryption-and-key-custody.md)
- [ADR 0005: Two-tier PQC trust chain for `.zfix` and `.zlic` artifacts](adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic.md)
- [ADR 0006: Mandatory geometry-preserving PII Scrubber for `.zdiag` exports](adr/0006-mandatory-geometric-pii-scrubber.md)
- [ADR 0007: In-house pure-Rust systematic LT Fountain Code with Base45 QR framing](adr/0007-in-house-systematic-lt-fountain-code-base45.md)
- [ADR 0008: Non-blocking 30-day `.zlic` grace period, monotonic clock guard, and VM-resilient fingerprint](adr/0008-zlic-grace-state-machine-clock-guard-and-fingerprint.md)
- [ADR 0009: Strictly allowlisted declarative `.zfix` patches with digest-bound visual review](adr/0009-zfix-allowlisted-declarative-diffs-and-visual-review.md)
- [ADR 0010: Immutable A/B Root Slots, cold-signed `.zos` bundles, and a 5-second Boot Assessment Window](adr/0010-immutable-a-b-root-slots-zos-bundle-and-boot-assessment.md)
- [ADR 0011: `.zdr` Disaster Recovery sealed to an offline hybrid-KEM recovery key](adr/0011-zdr-hybrid-kem-disaster-recovery-and-offline-recovery-key.md)
- [ADR 0012: `zetik-os` crate, single `ApplianceHost` port, and a zero-shell console](adr/0012-zetik-os-crate-appliance-host-port-and-zero-shell-console.md)
- [ADR 0013: Level-3 Tele-Maintenance as allowlisted typed RPCs](adr/0013-level-3-allowlisted-typed-maintenance-rpcs.md)
- [ADR 0014: Split ERP connectors out of the OT Bridge into EPIC 4.2](adr/0014-split-erp-connectors-into-epic-4-2.md)
- [ADR 0015: Open Core boundary for OT and ERP integrations](adr/0015-open-core-boundary-for-ot-and-erp.md)
- [ADR 0016: Clean-room OPC-UA and Sparkplug B implementations](adr/0016-clean-room-opc-ua-and-sparkplug-b.md)
- [ADR 0017: Split Commercial Portal Backend and B2B Customer/Partner Portals into EPIC 4.4](adr/0017-split-commercial-portal-into-epic-4-4.md)
- [ADR 0018: Split Self-Service Integrator Partner Portal into EPIC 4.5](adr/0018-split-integrator-partner-portal-into-epic-4-5.md)
- [ADR 0019: Private monorepo and clean-history public Community mirror](adr/0019-private-monorepo-and-public-community-mirror.md)

## Project

- [Changelog](../CHANGELOG.md)
- [Security policy](../SECURITY.md)
- [Domain glossary](../GLOSSARY.md)
- [GitHub governance design](github-init-governance-design.md)
- [Contributing](../CONTRIBUTING.md)
