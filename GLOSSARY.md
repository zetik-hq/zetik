# Zetik

Zetik is an industrial labeling, GS1 compliance, and post-quantum secure edge-printing platform designed for autonomous and air-gapped factories.

## Language

### Air-Gap Diagnostics & Support

**Flight Recorder**:
A bounded local circular buffer (50 MB, up to 1,000 recent transactions) that continuously captures diagnostic telemetry for offline incident reproduction.
_Avoid_: black box log, debug dump

**PII Scrubber**:
A geometry-preserving redaction pass that replaces sensitive variable payloads with same-length placeholder characters while keeping GS1 Application Identifiers and `0x1D`/FNC1 separators intact.
_Avoid_: anonymizer, masker

**Air-Gap Diagnostic Bundle**:
An encrypted `.zdiag` archive exported from the Flight Recorder for offline support replay without network connectivity.
_Avoid_: crash dump, support archive

**Signed Configuration Patch**:
A cold-signed `.zfix` artifact carrying a human-reviewable declarative configuration diff applied only after visual confirmation.
_Avoid_: hotfix, binary patch

### Offline Licensing

**Offline PQC License**:
A post-quantum signed `.zlic` token authorizing commercial Pro or Enterprise capabilities for a site or fleet with a 30-day non-blocking grace period.
_Avoid_: activation key, dongle

**License Delegation Certificate**:
A cold-signed authorization binding an operational `Ed25519 + ML-DSA-87` License Authority key to the pinned offline Zetik Cold Root for a bounded validity window.
_Avoid_: intermediate CA, license root

**Hardware Fingerprint**:
A short, human-readable node identifier (`NODE-XXXX-XXXX-XXXX`) derived from a stable site or appliance identity and bound inside an Offline PQC License.
_Avoid_: machine hash, MAC lock

**Fountain Code Frame**:
A self-describing Base45-encoded QR payload representing either a systematic slice or an XOR repair combination of an Offline PQC License for optical air-gap activation.
_Avoid_: QR chunk, barcode packet

### Zetik OS Appliance

**Zetik OS Appliance**:
The turnkey, pre-hardened Zetik Edge host shipped as an immutable A/B image for hypervisors (`.ova`, `.qcow2`) and DIN-rail `x86_64`/`ARM64` hardware (`.img.zst`), managed only through typed `zetik-os` APIs and the zero-shell local console.
_Avoid_: Zetik VM, appliance distro, Zetik Linux

**A/B Root Slot**:
One of two read-only, `dm-verity`-protected root filesystem partitions (Slot A, Slot B) paired with its own Unified Kernel Image; updates are written only to the passive slot while the active slot keeps printing.
_Avoid_: partition, bank, side

**Boot Assessment Window**:
The strict 5-second post-startup deadline, measured from userspace start and distinct from hypervisor or firmware POST time, in which `zetik-boot-assess` must confirm `zetik-edge` health, the spooler self-test, and SQLite integrity before blessing a newly booted A/B Root Slot.
_Avoid_: boot timeout, POST time, grace period

**OS Update Bundle**:
A self-describing `.zos` file carrying a Cold Root signed CBOR `OsUpdateManifest` and the Zstd-compressed rootfs, `dm-verity` hash tree, and Unified Kernel Image streams for one A/B Root Slot.
_Avoid_: firmware image, OTA package, patch

**DR Snapshot Archive**:
A post-quantum encrypted `.zdr` file holding an atomic SQLite `VACUUM INTO` snapshot and auxiliary appliance configuration, sealed to a DR Recovery Keypair for restore onto replacement hardware.
_Avoid_: backup file, dump, export

**DR Recovery Keypair**:
A customer-owned `X25519 + ML-KEM-1024` keypair whose public encapsulation key lives on the appliance for unattended DR Snapshot Archive exports and whose private decapsulation key is exported once offline and never stored on the appliance.
_Avoid_: backup password, recovery key, master key

### OT Bridge (EPIC 4.1)

**OT Bridge**:
The Enterprise runtime in `crates/enterprise/zetik-ot` that links Zetik Edge to shop-floor operational technology: PLCs over OPC-UA, Modbus TCP, or Sparkplug B, vision cameras, and inline coders.
_Avoid_: PLC gateway, OT connector, SCADA bridge

**PLC Handshake Profile**:
The declarative per-line mapping (`PlcHandshakeProfile`) from the handshake fields `trigger_seq`, `ack_seq`, `reject_code`, `line_stop`, and label variables to protocol addresses, driving the idempotent `TRIGGER_SEQ -> PRINTING -> VISION_VERIFIED -> ACK_SEQ | REJECT_CODE` state machine.
_Avoid_: tag map, PLC config, register map

**Closed-Loop Vision**:
Verification of every printed code by a vision camera, whose ISO Grade drives the PLC acknowledgment, the `VOID` of rejected labels, and standby printer failover under the line's Vision Escalation Policy.
_Avoid_: barcode check, scan verification, camera QA

**ISO Grade**:
The ISO/IEC 15415 or 15416 print quality letter `A`, `B`, `C`, `D`, or `F` (`IsoGrade`), carried as integer tenths `0..=40`; `C` raises an optical drift warning, and `D` or `F` rejects the carton.
_Avoid_: quality score, scan grade, float grade

**Vision Escalation Policy**:
The per-line rules (`VisionEscalationPolicy`) for a grade `C` read and for consecutive `D`/`F` reads: `grade_c_action`, `diverter_enabled`, and `failover_after_consecutive_failures` (default `3`, Strict Pharma `1`).
_Avoid_: reject policy, vision settings

**Inline Coder**:
A continuous inkjet, thermal transfer overprint, or laser coder (Domino, Markem-Imaje, Videojet) driven as a printer endpoint through a `CODER_*` protocol.
_Avoid_: marking machine, CIJ printer, coder printer

### ERP Bridge (EPIC 4.2)

**ERP Bridge**:
The Enterprise runtime in `crates/enterprise/zetik-erp` that runs inside `zetik-edge-enterprise` behind `ErpBridgePort` to ingest print triggers from SAP, Microsoft Dynamics 365, and Sage X3 with leader-gated pollers, zero plaintext secrets in SQLite, and `print_ledger` sealing.
_Avoid_: ERP middleware, ERP proxy, Windows print gateway

**Enterprise ERP Connector**:
A commercial adapter (EPIC 4.2, `zetik-erp`) that receives print jobs from SAP, Microsoft Dynamics 365, or Sage X3 under the `EnterpriseErp` capability, recorded with `print_jobs.source = 'ERP'`.
_Avoid_: ERP plugin, ERP sync, ERP addon (addons are the open-source ERPNext and Dolibarr modules)

**EdgeWritePort**:
The total async write port in `zetik-edge` for shop-floor state mutations (print job reservation/completion/failure keyed by `idempotency_key`, `print_ledger` appends, SSCC-18 allocation, and OT idempotency state), satisfied by `LocalWritePort` in Community builds (executing SQLite writes via `spawn_blocking`) and `HaReplicatedWritePort` in Enterprise HA Cluster builds (Raft consensus), exposing `is_replicated()` for Signed Configuration Patch (`.zfix`) guards with zero Community-to-Enterprise dependencies.
_Avoid_: ReplicatedWritePort, optional write hook, write replication port

**ErpBridgePort**:
The neutral Community trait in `zetik-edge` that composes the commercial ERP Bridge into `zetik-edge-enterprise` while defaulting to `DisabledErpBridgePort` in Community builds with zero Community-to-Enterprise dependencies.
_Avoid_: ERP interface, ERP hook

**External ERP Addon**:
An open-source module (`LGPL-3` for Odoo, `GPL-3.0-or-later` for ERPNext and Dolibarr) installed inside an external ERP (Odoo, ERPNext, Dolibarr) that talks exclusively to Community `zetik-edge` pairing, REST print dispatch, and webhook contracts without requiring an Enterprise license.
_Avoid_: Enterprise ERP Connector, ERP Bridge plugin

**IDoc XML-HTTP**:
Pure-Rust inbound SAP `SM59` Connection Type `G` / `WE21` XML-over-HTTP ingestion parsing `EDI_DC40` and standard logistics IDoc basic types (`DELVRY07`/`DELVRY05`, `WMMBID02`, `ORDERS05`, `MATMAS05`, `LOIPRO05`, `SHPMNT05`), deduplicated by `(SNDPRN, DOCNUM)` with asynchronous `ALEAUD01` status callbacks.
_Avoid_: SAP RFC bridge, ALE gateway

**BC-XOM CLI Adapter**:
Pure-Rust command-line shim invoked by SAP `SPAD` Access Method `E` (ROMS/LOMS) command sets for `Submit`, `Query`, and `Cancel` over HTTPS using standard `&F`/`&P`/`&I`/`&J`/`&R`/`&C`/`&T` placeholders with zero SAP C SDK dependencies.
_Avoid_: SAP RFC spooler, XOM C library

**BC Webhook Handshake**:
The Microsoft Dynamics 365 Business Central webhook subscription lifecycle that synchronously echoes `validationToken` as `text/plain` HTTP `200 OK` on both `POST` creation and automated 3-day `PATCH` renewals, verifies `clientState` in constant time, and hydrates batched notifications via OData v4.
_Avoid_: BC callback setup, Dynamics poll loop

**Syracuse SOAP Pool**:
A bounded Sage X3 Classic Web Services (`CAdxWebServiceXmlCC`) execution pool identified by `poolAlias` and guarded by a per-pool Tokio semaphore and timeout so Zetik never exhausts Syracuse session slots.
_Avoid_: X3 thread pool, Syracuse worker queue

### Product-Led Web Portal (EPIC 4.3)

**Product-Led Web Portal**:
The 100% static, bilingual (`en`/`fr`) public web application (`apps/web-portal`) hosting Zetik Studio Live, the GS1 Readiness Checker, the Zetik Playground, the 36-Month TCO/ROI Simulator, transparent pricing, and the Air-Gap Download Center, with zero backend services or external runtime network calls (distinct from the EPIC 4.4 Commercial Portal Backend).
_Avoid_: marketing site, SaaS dashboard, customer portal

**Zetik Playground**:
The client-side interactive browser sandbox on `/playground` (and `/fr/playground`) executing four live industrial workflows — Agrifood EU INCO multi-DPI rendering, Zetik Migrate Live optical equivalence decompilation, Zetik Station virtual SICS scale Auto-Print, and Four-Eyes 21 CFR Part 11 `Ed25519 + ML-DSA-65` composite sealing — directly in WebAssembly via `zetik-wasm` with ephemeral in-memory keys and zero server calls.
_Avoid_: demo environment, cloud sandbox, hosted trial
