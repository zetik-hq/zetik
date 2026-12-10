# Zetik — Execution Progress

- **Current Epic:** EPIC 2.3 — `Zetik Migrate` Suite, Shadow Mode & 100-Label Golden Corpus (EPIC 2.2 Complete)
- **Last Validated Sub-task:** EPIC 2.2 — UHF Gen2 RFID Encoding (RAIN) & Dead-Chip Handling (bit-level EPC Gen2 `SSCC-96`/`SGTIN-96`/raw-hex encoding in `zetik-gs1` checked against the GS1 TDS 2.3 vectors, plus an NFC NDEF Digital Link URI record; IR 1.1 `rfid` block with filter value and EPC lock; ZPL II `^RS`/`^RFW`/`^RFR`/`^HV` read-after-write, TSPL2/SBPL/DPL native write and VOID with `UnsupportedFeature` for read-back, and a PDF `RfidIgnored` warning; per-label send-and-verify in `zetik-spool` with automatic `VOID` overstrike, gap-free serial re-issue, `VOID_RFID` ledger rows, and per-job VOID counters; failover to an RFID-capable backup after consecutive VOIDs, or a `PAUSED` job when none exists; `~RV` counter reconciliation of lost read-backs with a Station operator decision; printer RFID calibration (migration v11) and VOID log in `edge-ui`; EPC bank lock with a per-tag HMAC access password derived from the edge secret; defective-antenna golden corpus shared by the backends and the virtual printer, a full-job dead-chip + lost read-back + failover acceptance test proving a contiguous duplicate-free serial range and a verified `print_ledger` hash chain, and Studio, edge-ui, and Station RFID Playwright tests under the air-gap guard in `scripts/verify.sh`)
- **Previously Validated:** EPIC 2.1 — Touch Application (`Zetik Station`) & Certified Scales (certified industrial scale drivers for Mettler Toledo SICS, Ohaus, Sartorius, and Precia Molen over TCP and RS-232/USB-Serial with pure-integer `i64` milligram metrology and opt-in Tare/Zero; `apps/station` embedded Air-Gap dark-mode glove-friendly touch kiosk served at `/station/` with 1-second badge/PIN auth, local product reference photos, focus-free USB HID keyboard-wedge barcode capture, and live 1-bit monochrome thermal preview; server-side Auto-Print on Stable Weight with debounce, tolerance gating, zero-return anti-duplicate hysteresis, and GS1 `310n` weight injection; Controlled Reprint with per-operator RBAC, inline supervisor override, canonical reasons, per-job caps, and `LABEL_REPRINTED` ledger chaining; Pre-Print and Post-Print Match & Verify with full-screen Safety Red lock, supervisor-only unlock, and `MATCH_VERIFY_FAILED` / `MATCH_VERIFY_UNLOCKED` ledger chaining; no-code `Stations` builder tab in `edge-ui`; and full-stack Playwright Kiosk E2E DoD harness verified in `scripts/verify.sh`)
- **Immediate Next Action:** Begin EPIC 2.3 (`zetik-migrate` reverse decompiler, passive Shadow Mode, and the 100-label golden corpus in CI)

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
- [ ] Build reverse decompiler `zetik-migrate` (`.zpl`/`.prn`/`.tspl` to clean `Zetik IR`).
- [ ] Implement passive Shadow Mode and pixel-by-pixel optical equivalence PDF certificate generator.
- [x] Automate the 100-label golden corpus in CI (> 90% geometric fidelity on 25 BarTender torture cases).

---

## Milestone 3 — Multi-Site Governance, Pharma 21 CFR Part 11, Air-Gap & `Zetik OS`

### EPIC 3.1 — Central Control Plane (`crates/enterprise/zetik-hub`), Offline Leases & HA Cluster
- [ ] Implement `zetik-hub` on PostgreSQL 17+ and S3 Object Lock storage.
- [ ] Implement bidirectional Hub-to-Edge gRPC sync over PQC mTLS 1.3 with Zstd `print_ledger` upload.
- [ ] Implement central `serial_leases` (Range Leases) and Active/Passive Raft HA cluster (< 500 ms failover).
- [ ] Integrate Enterprise SSO (OIDC, SAML 2.0, LDAP/AD) and per-site/line RBAC.

### EPIC 3.2 — Four-Eyes Quality Governance, GHS/CLP Chemistry & IQ/OQ (`crates/enterprise/zetik-compliance`)
- [ ] Build Four-Eyes visual revision diff comparator in `apps/studio`.
- [ ] Implement `DRAFT -> QA_REVIEW -> APPROVED_PROD` workflow with 21 CFR Part 11 composite PQC signatures.
- [ ] Implement GHS/CLP regulatory chemistry engine (BS 5609 bicolor, empty diamond suppression, multilingual H/P phrases).
- [ ] Build one-click PDF/A IQ/OQ auto-qualification reports and signed CycloneDX SBOM export.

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
