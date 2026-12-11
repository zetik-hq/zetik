# Zetik — Execution Progress

- **Current Epic:** EPIC 3.3 — Full Air-Gap Diagnostics (`.zdiag`/`.zfix`), PQC Licenses & `Zetik OS` Appliance (EPIC 3.2 Complete)
- **Last Validated Sub-task:** EPIC 3.2 — Four-Eyes Quality Governance, GHS/CLP Chemistry & IQ/OQ (`crates/enterprise/zetik-compliance`) (`DRAFT -> QA_REVIEW -> APPROVED_PROD` lifecycle for templates and Master Fragments with 21 CFR Part 11 composite PQC (Ed25519 + ML-DSA) approval manifests, enumerated `signature_meaning`, mandatory regulatory reason, single-use step-up re-auth (PIN/SSO/LDAP) with a per-user failure lockout, self-approval and unapproved-dependency denials checked inside the transition transaction, and Edge-side manifest verification against a pinned Compliance PQC Authority Key; shared `@zetik/compliance-ui` `FourEyesComparator` with IR structural diff (including ink-channel changes) in `apps/studio` and `apps/hub-ui`; GHS/CLP chemistry engine with BS 5609 bicolor, empty-diamond suppression, and multilingual H/P phrases; Hub "Sanitary Inspection" view with tenant-scoped, paginated lot/SSCC search over `print_inspection_index` and a sealed PDF/A-2b dossier; one-click PDF/A IQ/OQ auto-qualification reports and a signed CycloneDX SBOM export; covered by the Playwright air-gap suite and the full CI DoD in `scripts/verify.sh`)
- **Previously Validated:** EPIC 3.1 — EPIC 3.1 — Central Control Plane (`crates/enterprise/zetik-hub`), Offline Leases & HA Cluster (`zetik-edge` migration v16 with 64-byte SHA-512 `content_hash`, 4-state `lifecycle_state`, and neutral Open Core extension ports; `zetik-hub` Control Plane on PostgreSQL 17+ with `tenant -> site -> line -> edge_node/pool` hierarchy, 7-role RBAC with downward inheritance, and audited break-glass admin; central `serial_pools` and non-reissuable offline Range Leases with 70% watermark pre-fetch, strict offline exhaustion blocking, and standalone high-water-mark migration; S3 Object Lock WORM archive in `COMPLIANCE` mode with an idempotent outbox and cryptographic `Ledger Segment` verification; internal Hub PKI with single-use Enrollment Tokens, automatic mTLS renewal, revocation denylist, and BYO-CA; pure-Rust Enterprise SSO connectors for OIDC, SAML 2.0 XML-DSig/C14N, and LDAP/AD over LDAPS/StartTLS with dynamic IdP group-to-RBAC mapping; bidirectional Hub-to-Edge gRPC sync over PQC `X25519MLKEM768` mTLS 1.3 with optional CNSA 2.0 `ML-KEM-1024` payload envelopes; Active/Passive 3-voter `openraft` Edge HA Cluster with `Edge Witness`, `LanLeaderProxy`, and `< 500 ms` failover composed inside `zetik-edge-enterprise` so only the active Raft leader maintains Hub sync; embedded `apps/hub-ui` administration SPA verified under the Playwright air-gap guard; and full PG17 CI DoD in `scripts/verify.sh` and `.github/workflows/ci.yml`)
- **Immediate Next Action:** Begin EPIC 3.3 (50 MB Flight Recorder with encrypted `.zdiag` export and geometric PII Scrubber, signed `.zfix` patches, `.zlic` PQC license verifier with 3-QR Fountain Code activation, and immutable A/B `Zetik OS` appliance images)

---

## Milestone 1 — Zetik Community (AGPLv3), Zetik Pro (Single-Site), GS1 Checker & Official Odoo Connector

### EPIC 1.1 — Monorepo Bootstrap & Post-Quantum Crypto Foundation (`zetik-crypto`)
- [x] Initialize Rust Cargo workspace (edition 2024) and TypeScript `pnpm` workspace matching architecture contract `00.1`, with `crates/enterprise/` physically separated from Day 1.
- [x] Create `PROGRESS.md` at repository root and configure strict linters (`clippy -D warnings`, `rustfmt`, `cargo-deny` license/security policy, Open Core boundary check).
- [x] Implement `zetik-crypto`: self-describing `SuiteId`, strict domain separation, composite signatures (`Ed25519 + ML-DSA-65`, `Ed25519 + ML-DSA-87`), cold signatures (`Ed25519 + SLH-DSA-SHA2-256s`), hybrid KEM (`X25519 + ML-KEM-768`, `X25519 + ML-KEM-1024`) + `AES-256-GCM` AEAD, chained `SHA-512` audit ledger links, and `KMAC256` Base32 Crockford short anti-counterfeit tags.
- [x] Verify DoD: `cargo test -p zetik-crypto` 100% green (including 1-bit negative tamper tests on both classical and post-quantum components) and valid `wasm32-unknown-unknown` cross-compilation.

### EPIC 1.2 — Geometric Model (`zetik-ir`) & Regulatory Expression Engine (`zetik-expr`)
- [x] Implement all `LabelDocument` structures in `zetik-ir` using signed integer micrometers (`i64`) and deterministic `BTreeMap` maps.
- [x] Implement geometric validator (media overflow, minimum module width, 1200 um EU INCO legal font floor) and canonical `SHA-512` commit hash.
- [x] Implement versioned Master Fragment resolution (cycle-free recursive inclusion with relative positioning).
- [x] Implement `zetik-expr`: sandboxed deterministic date arithmetic (best-before + N days/months, end-of-month, Sunday/holiday exclusions) and EU INCO 1169/2011 14-allergen formatter (FR, EN, DE, ES, IT, NL).

### EPIC 1.3 — Normative Engine (`zetik-gs1`: GS1-128, Sunrise 2027 & DPP)
- [x] Implement complete official GS1 Application Identifier (AI) dictionary (fixed vs variable length, allowed charsets, implicit decimal weights `310n`).
- [x] Implement Modulo-10 check digit calculator/validator (GTIN-8/12/13/14, SSCC-18) and `YYMMDD` date validator accepting `DD=00`.
- [x] Implement GS1 string optimizer (fixed-length AIs first, omit trailing `FNC1` `0x1D`).
- [x] Implement GS1 Digital Link URI builder/validator (Sunrise 2027 & EU Battery Passport 2027) with `KMAC256` anti-counterfeit tag in AI `91`.

### EPIC 1.4 — Thermal Quantification (`zetik-render`), Transpilers (`zetik-backends`) & `zetik-wasm`
- [x] Implement nanometer (`i64`) Dot-Snapping engine for 203, 300, and 600 dpi ensuring integer dots per bar and margin redistribution to Quiet Zones.
- [x] Implement local 1-bit monochrome rasterizer (embedded TTF/OTF fonts, INCO rich text, `auto_shrink`, 1D/2D barcodes, Atkinson dithering).
- [x] Implement native transpilers in `zetik-backends`: ZPL II (with compressed `^GFA`), TSPL2, SBPL, DPL, and vector PDF/A.
- [x] Expose browser bindings in `zetik-wasm`: `render_preview_rgba()`, `compile_to_printer_lang()`, `audit_gs1_and_dpi()`.

### EPIC 1.5 — Zetik Studio Web v1, 25 Pre-Certified Templates & GS1 Sunrise 2027 Checker
- [x] Build `apps/studio`: precision 2D canvas, mm rulers, snap-to-grid, hatched Quiet Zones, instant 203/300/600 dpi Wasm preview, real-time GS1 Grade A badge.
- [x] Add left panel (Master Fragments, ERP Variables, domain components) and right inspector (mm dimensions, 1.2 mm legal floor, DLC formula wizard, CSV/JSON preview stepping).
- [x] Author 25 pre-certified industrial templates in `templates-catalog/`.
- [x] Build 100% client-side Wasm "GS1 & Sunrise 2027 Readiness Checker" in `apps/web-portal` with one-click open in Zetik Studio.

### EPIC 1.6 — Edge Factory Daemon (`zetik-edge`), HA Spooler & Tele-Maintenance (`zetik-assist`)
- [x] Create local SQLite WAL database with all `00.1` tables and append-only chained `print_ledger` (`SHA-512`).
- [x] Implement `zetik-spool` + virtual TCP 9100 thermal printer simulator (Zebra `~HS` / SNMP faults, paper/ribbon out).
- [x] Implement Printer Pools with < 1s automatic failover and `head_odometer_mm` wear tracking.
- [x] Expose `zetik-edge` REST API with idempotency keys, transactional Watched Folders (CSV/XML/TXT), MQTT client, and Supervision & Fleet UI.
- [x] Implement `zetik-assist` Level 1 & 2 + stateless `zetik-relay`: `ZTK-XXX-YYY` ephemeral code, outbound HTTPS 443 PQC WSS/Yamux tunnel, active banner, and Kill Switch.

### EPIC 1.7 — Official Odoo Connector (`odoo_zetik_print`)
- [x] Build Python/OWL module targeting Odoo 17/18 (with v16/v19 adapters) for Community & Enterprise.
- [x] Implement 1-click pairing with `zetik-edge` (LAN direct + outbound channel for Odoo.sh/Cloud).
- [x] Integrate 5 workflows: `stock.picking`, `stock_barcode`, `mrp.workorder`, `stock.quant.package` (SSCC + EDI), and real-time Chatter audit trail.
- [x] Build no-code visual field mapper with live thermal preview.

---

## Milestone 2 — Shop-Floor Excellence, RFID & Migration (`Zetik Migrate`)

### EPIC 2.1 — Touch Application (`Zetik Station`) & Certified Scales
- [x] Build `apps/station` industrial dark-mode glove-friendly touch UI with controlled reprint reasons.
- [x] Implement industrial scale drivers (Mettler Toledo SICS, Ohaus, Sartorius, Precia Molen) with Auto-Print on Stable Weight and Match & Verify.

### EPIC 2.2 — UHF Gen2 RFID Encoding (RAIN) & Dead-Chip Handling
- [x] Implement bit-level EPC Gen2 encoding (`SSCC-96`, `SGTIN-96`, NFC) in `zetik-gs1` and `zetik-backends`.
- [x] Implement Read-After-Write verification loop with automatic `VOID` overstrike, `print_ledger` logging, and gap-free serial re-issue.

### EPIC 2.3 — `Zetik Migrate` Suite, Shadow Mode & 100-Label Golden Corpus
- [x] Build reverse decompiler `zetik-migrate` (`.zpl`/`.prn`/`.tspl` to clean `Zetik IR`).
- [x] Implement passive Shadow Mode and pixel-by-pixel optical equivalence PDF certificate generator.
- [x] Automate the 100-label golden corpus in CI (> 90% geometric fidelity on 25 BarTender torture cases).

---

## Milestone 3 — Multi-Site Governance, Pharma 21 CFR Part 11, Air-Gap & `Zetik OS`

### EPIC 3.1 — Central Control Plane (`crates/enterprise/zetik-hub`), Offline Leases & HA Cluster
- [x] Implement `zetik-hub` on PostgreSQL 17+ and S3 Object Lock storage.
- [x] Implement bidirectional Hub-to-Edge gRPC sync over PQC mTLS 1.3 with Zstd `print_ledger` upload.
- [x] Implement central `serial_leases` (Range Leases) and Active/Passive Raft HA cluster (< 500 ms failover).
- [x] Integrate Enterprise SSO (OIDC, SAML 2.0, LDAP/AD) and per-site/line RBAC.

### EPIC 3.2 — Four-Eyes Quality Governance, GHS/CLP Chemistry & IQ/OQ (`crates/enterprise/zetik-compliance`)
- [x] Build Four-Eyes visual revision diff comparator in `apps/studio` (shared `@zetik/compliance-ui` `FourEyesComparator`, also lazy-loaded with `@zetik/wasm-client` in the embedded `apps/hub-ui` review slot).
- [x] Implement `DRAFT -> QA_REVIEW -> APPROVED_PROD` workflow with 21 CFR Part 11 composite PQC signatures (step-up re-auth, enumerated `signature_meaning`, regulatory reason, self-approval and unapproved Master Fragment denials, for templates and Master Fragments).
- [x] Implement GHS/CLP regulatory chemistry engine (BS 5609 bicolor, empty diamond suppression, multilingual H/P phrases).
- [x] Build one-click PDF/A IQ/OQ auto-qualification reports and signed CycloneDX SBOM export (Hub "Qualification & Homologation" and "Sanitary Inspection" views with lot/SSCC search and PDF/A-2b dossier; covered by the Playwright air-gap suite).

### EPIC 3.3 — Full Air-Gap Diagnostics (`.zdiag`/`.zfix`), PQC Licenses & `Zetik OS` Appliance
- [ ] Implement 50 MB Flight Recorder, encrypted `.zdiag` export with geometric PII Scrubber, `zetik assist replay`, and signed `.zfix` patches.
- [ ] Implement `.zlic` license verifier (30-day non-blocking grace period) and animated 3-QR Fountain Code activation.
- [ ] Build immutable A/B `Zetik OS` appliance images (XCP-ng, KVM/Proxmox, VMware, DIN-rail ARM64/x86_64) with 5s auto-rollback and TUI console.

---

## Milestone 4 — Industry 4.0 High-Speed OT, Enterprise ERP & Self-Service Portal

### EPIC 4.1 — OT PLCs, ISO Vision Cameras, Inline Coders & Enterprise ERP (`zetik-ot` & `zetik-erp`)
- [ ] Implement native OPC-UA, Modbus TCP, and MQTT Sparkplug B in `crates/enterprise/zetik-ot`.
- [ ] Implement closed-loop ISO/IEC 15415/15416 vision camera integration (Cognex, Keyence, Sick, Datalogic).
- [ ] Add inline CIJ/TIJ/Laser coder drivers (Domino, Markem-Imaje, Videojet).
- [ ] Build certified SAP S/4HANA & ECC (BC-XOM/IDoc), Dynamics 365, Sage X3, ERPNext, and Dolibarr connectors.

### EPIC 4.2 — Product-Led Web Portal, 4-Scenario Playground & Partner Portal
- [ ] Complete `apps/web-portal` with Zetik Studio Live, 4-scenario Wasm Playground, and TCO/ROI PDF simulator.
- [ ] Build B2B Customer & License Portal (VIES VAT quotes, PO upload, SEPA B2B, Factur-X, Air-Gap `.zlic`/QR generator, `.zdiag` dropbox).
- [ ] Build Self-Service Integrator Partner Portal (NFR Enterprise license, 30-day Shadow Mode trials, 20% recurring commission tracking).
