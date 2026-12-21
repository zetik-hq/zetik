# Changelog

All notable changes to Zetik are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.2.0] - 2026-12-20

Phase 0 feature and hygiene release adding public Cloudflare Workers deployments (`zetik.io`, `studio.zetik.io`, `docs.zetik.io`), the industrial graphite WCAG 2.2 AA redesign, Studio `?template=<id>` deep links, a deterministic offline documentation archive (`zetik-docs-1.2.0.tar.gz`), Hyper-V Gen2 dynamic `.vhdx` appliance images, and neutral shareable TCO simulator URLs.

### Added

- **Public Cloudflare Workers Static Deployments (`apps/web-portal`, `apps/studio`, `scripts/smoke-test-cloudflare.py`, `scripts/check-cloudflare-bundles.py`, `scripts/check-python-bounded-input.py`)**: Published `zetik.io` and `studio.zetik.io` on Cloudflare Workers Static Assets with SEO prerendering, strict CSP/COOP/HSTS headers, `/releases/*` edge redirects, bundle hygiene verification, and bounded-input Python AST guards (Spec `#257`, PR `#271`, PR `#273`, PR `#274`).
- **Bilingual EN/FR Diátaxis Documentation Portal (`apps/docs`, `e2e/docs.spec.ts`)**: Launched `docs.zetik.io` on Astro Starlight with English and French locales, local Inter and JetBrains Mono fonts, offline Pagefind search, deterministic `docs/` ADR/ops/migrate sync, and strict air-gapped Playwright verification (Spec `#262`, PR `#275`, PR `#276`, PR `#277`).
- **Industrial Graphite Redesign & WCAG 2.2 AA Overhaul (`packages/ui`, `packages/compliance-ui`, `apps/web-portal`, `apps/studio`, `apps/docs`, `apps/station`, `apps/edge-ui`, `apps/hub-ui`, `apps/portal-ui`, `e2e/a11y-helper.ts`)**: Rolled out the matte industrial graphite dark default and warm technical-paper light mode, shared `<ZetikLogo />` mark, CSS-only motion gated by `prefers-reduced-motion: reduce`, redesigned Studio IDE chrome, and zero-dependency Playwright WCAG 2.2 AA checks (Spec `#278`, PR `#286`).
- **Studio `?template=<id>` Deep Links (`apps/studio`)**: Added strictly client-side resolution of `?template=<id>` against the 25 bundled `templates-catalog/manifest.json` entries with `#ir=` taking precedence, non-blocking EN/FR fallback notices for unknown or malformed IDs, and zero runtime network requests (`#290`).
- **Docs Template Deep-Link Mapping (`apps/docs/scripts/template-catalog.mjs`, `apps/docs/src/content.config.ts`, `apps/docs/src/components/overrides/TableOfContents.astro`)**: Added optional frontmatter `templateId` validation against `templates-catalog/manifest.json`, emitting `https://studio.zetik.io/?template=<id>` links across five EN/FR tutorial and guide pages with `verify-dist` and Playwright enforcement (`#293`).
- **Deterministic Offline Documentation Archive (`scripts/package-docs-archive.py`, `crates/zetik-os/src/release.rs`, `apps/docs/src/components/OfflineDocsLink.astro`, `apps/web-portal/src/pages/DownloadsPage.tsx`)**: Added reproducible `zetik-docs-<version>.tar.gz` packaging (EN/FR HTML, offline Pagefind index, and local fonts without Cloudflare metadata or sourcemaps), Community release workflow integration, `documentation` release manifest classification (`zetik-docs-offline`), home/footer archive links on `apps/docs`, Cloudflare bundle archive bans, and conditional `/downloads` rendering with dynamic NIS2 section numbering (`#294`).
- **Hyper-V Gen2 Dynamic `.vhdx` Appliance Images (`os/scripts/package.sh`, `os/scripts/check-artifacts.sh`, `crates/zetik-os/src/release.rs`, `.github/workflows/appliance-images.yml`)**: Added dynamic `.vhdx` disk image generation via `qemu-img`, `qemu-img info`/`check` validation gates, edition-isolated Community/Enterprise release manifest classification, and EN/FR Hyper-V Gen2 documentation noting that live Windows Hyper-V boot is not measured in CI (`#292`).
- **Neutral Shareable TCO Simulator URL (`apps/web-portal/src/tco/tco-share-url.ts`, `apps/web-portal/src/components/CopyButton.tsx`, `apps/web-portal/src/pages/TcoPage.tsx`)**: Serialized 11 bounded numeric and boolean 36-month TCO inputs into neutral query parameters (zero competitor trademarks) with safe clamping, `replaceState` history sync, and a reusable copy-link button (`#291`).

### Changed

- **Retrospective CI & Verification Guardrails (`scripts/verify.sh`, `e2e/`)**: Fixed E2E timing races, hardened accessibility/UI/documentation guards, and expanded `verify.sh --scoped` coverage (PR `#287`).
- **Pricing Download Version Parity (`apps/web-portal/src/pricing/pricing-data.ts`, `apps/web-portal/src/pages/PricingPage.tsx`)**: Parameterized the `/pricing` bottom download card copy with `RELEASE_MANIFEST.releaseVersion` so it stays aligned with the sealed manifest shown on `/downloads`.
- **Fail-Closed `.vhdx` & Offline Docs Archive Leakage Scanning (`scripts/check-community-leakage.py`)**: Extended the ADR-0019 Community export zero-leakage gate to scan `.vhdx` appliance filenames and enforce narrow fail-closed validation on `zetik-docs-<version>.tar.gz` archives (`#292`, `#294`).
- **Workspace & SBOM Version Alignment**: Bumped the Rust workspace, lockfile, all ten workspace frontend applications and shared TypeScript packages, current-release documentation examples, and the embedded CycloneDX 1.6 SBOM to `1.2.0` while keeping unchanged External ERP Addons (Odoo, ERPNext, Dolibarr) at `1.0.0` (`#295`).

### Security

- **`css-what` Build-Time Override (`package.json`, `pnpm-lock.yaml`, `crates/enterprise/zetik-compliance/sbom/zetik.cdx.json`)**: Pinned `css-what` to `8.1.0` via `pnpm.overrides` to remediate three medium-severity build-time advisories (`GHSA-9j36-46c5-8qff`, `GHSA-2xp8-p559-r942`, `GHSA-4x64-245j-54h4`) transitively pulled by `svgo` and `css-select` in `apps/docs` (`#289`).

## [1.1.0] - 2026-12-18

Post-MVP feature release adding Modbus TCP server mode in the OT Bridge, reproducible native Debian and RPM packages, GPG-signed `apt`/`yum` repositories, and CI workflow secret-cleanup guardrails.

### Added

- **Modbus TCP Server Mode (`crates/enterprise/zetik-ot`, `crates/enterprise/zetik-edge-enterprise`, `crates/zetik-edge`, `crates/enterprise/zetik-hub`, `apps/edge-ui`, `apps/hub-ui`)**: Wired Modbus TCP server mode into the OT Bridge with leader-gated Raft HA lifecycle management, persistent SQLite configuration, IPv4/IPv6 bind-address validation, and Edge/Hub supervision UI support (Spec `#243`).
- **Native Community & Enterprise `.deb`/`.rpm` Packages (`packaging/`, `scripts/package-deb-rpm.sh`, `scripts/ensure-nfpm.sh`, `scripts/smoke-test-deb-rpm.sh`)**: Added reproducible `nFPM` package definitions, hardened `systemd` service units, maintainer lifecycle scripts, mutual `zetik-edge` / `zetik-edge-enterprise` conflict enforcement, and containerized Debian/Rocky install smoke tests (Spec `#243`).
- **GPG-Signed `apt`/`yum` Package Repositories & Offline Enterprise Archive (`scripts/build-pkg-repos.py`, `.github/workflows/release-enterprise.yml`, `scripts/export-community.py`)**: Added deterministic GPG-signed Debian (`InRelease`, `Release.gpg`, `Packages.gz`) and RPM (`repomd.xml`, `repomd.xml.asc`) repository generation, private offline Enterprise repository tarball publishing, and split Community/Enterprise release workflow integration (Spec `#243`).
- **Scoped Local CI & Workflow Secret-Cleanup Guardrails (`scripts/verify.sh`, `scripts/check-workflow-guards.py`)**: Added `verify.sh --scoped` mode for non-code packaging, script, workflow, and documentation diffs, plus automated workflow checks enforcing `EXIT` trap cleanup on temporary directories holding signing keys (PR `#247`).

### Changed

- **Fail-Closed Archive Leakage Scanning (`scripts/check-community-leakage.py`)**: Extended the ADR-0019 Community export zero-leakage gate to inspect packaged `.deb`, `.rpm`, `.gz`, and `.tar.gz` artifacts and fail closed on unreadable or corrupt archives.
- **Workspace & SBOM Version Alignment**: Bumped the Rust workspace, lockfile, all nine workspace frontend applications and shared TypeScript packages, and the embedded CycloneDX 1.6 SBOM to `1.1.0` while keeping unchanged External ERP Addons (Odoo, ERPNext, Dolibarr) at `1.0.0`.

## [1.0.0] - 2026-12-17

First General Availability (GA) release of the Zetik industrial thermal labeling, GS1 Sunrise 2027 / Digital Product Passport (DPP), and post-quantum Air-Gap printing platform.

### Added

#### Milestone 1 — Core Engine, Studio, Edge Daemon & Odoo Connector
- **Post-Quantum Cryptography (`crates/zetik-crypto`)**: Pure-Rust hybrid composite signatures (`Ed25519 + ML-DSA-65/87`, `Ed25519 + SLH-DSA-SHA2-256s`), hybrid KEM (`X25519 + ML-KEM-768/1024` + `AES-256-GCM`), strict domain separation, chained `SHA-512` audit ledger links, and `KMAC256` Base32 Crockford anti-counterfeit tags, cross-compiling cleanly to `wasm32-unknown-unknown`.
- **Integer-Geometry IR & Regulatory Expressions (`crates/zetik-ir`, `crates/zetik-expr`)**: Signed `i64` micrometer `LabelDocument` schema with canonical `BTreeMap` `SHA-512` commit hashes, cycle-free Master Fragment resolution, 1.2 mm EU INCO legal font floor validation, deterministic date arithmetic, and EU INCO 1169/2011 14-allergen highlighting across 6 languages.
- **GS1 Sunrise 2027 & DPP Engine (`crates/zetik-gs1`)**: Full GS1 Application Identifier dictionary, Modulo-10 check digits (GTIN-8/12/13/14, SSCC-18), GS1-128 optimizer, and GS1 Digital Link URI builder/validator with `KMAC256` AI `91` anti-counterfeit tags.
- **Nanometer Rasterizer, Printer Backends & Wasm (`crates/zetik-render`, `crates/zetik-backends`, `crates/zetik-wasm`)**: Integer-nanometer dot-snapping for 203/300/600 dpi, 1-bit monochrome rasterizer with embedded fonts and Atkinson dithering, native transpilers for ZPL II, TSPL2, SBPL, DPL, and vector PDF/A, plus isomorphic browser Wasm bindings.
- **Zetik Studio & Pre-Certified Templates (`apps/studio`, `templates-catalog/`)**: Precision 2D designer with mm rulers, hatched Quiet Zones, instant multi-DPI Wasm preview, real-time GS1 Grade A audit badge, and 25 pre-certified industrial templates.
- **Autonomous Edge Daemon, Spooler & Zero-SSH Support (`crates/zetik-edge`, `crates/zetik-spool`, `crates/zetik-assist`, `relay/zetik-relay`, `apps/edge-ui`)**: SQLite WAL persistence with append-only chained `print_ledger`, sub-second Printer Pool failover, TCP 9100 thermal printer simulator, Watched Folders, MQTT client, and outbound HTTPS 443 PQC WSS/Yamux tele-maintenance with Kill Switch.
- **Official Odoo 16–19 Addon Family (`addons/odoo_zetik_print*`)**: 1-click pairing, stock/barcode/MRP/delivery SSCC workflows, Chatter audit trail, and visual field mapper.

#### Milestone 2 — Shop-Floor Kiosk, UHF Gen2 RFID & Zetik Migrate
- **Zetik Station & Certified Scales (`apps/station`)**: Glove-friendly dark-mode shop-floor touch UI with controlled reprint reasons and Mettler Toledo SICS, Ohaus, Sartorius, and Precia Molen scale drivers (Auto-Print on Stable Weight and Match & Verify).
- **UHF Gen2 RFID Encoding & Dead-Chip Handling (`crates/zetik-gs1`, `crates/zetik-backends`, `crates/zetik-edge`)**: Bit-level EPC Gen2 (`SSCC-96`, `SGTIN-96`, NFC) encoding with Read-After-Write verification, automatic `VOID` overstrike, and gap-free serial re-issue.
- **Zetik Migrate & 100-Label Golden Corpus (`crates/zetik-migrate`)**: Reverse ZPL II / TSPL2 decompiler to clean Zetik IR, passive Shadow Mode, pixel-by-pixel optical equivalence PDF certificates, and CI-verified 100-label golden corpus.

#### Milestone 3 — Multi-Site Governance, 21 CFR Part 11 Compliance, Air-Gap & Zetik OS Appliance
- **Central Control Plane & Raft HA (`crates/enterprise/zetik-hub`, `crates/enterprise/zetik-edge-ha`, `crates/enterprise/zetik-edge-enterprise`, `apps/hub-ui`)**: PostgreSQL 19 + S3 Object Lock WORM storage, bidirectional PQC mTLS 1.3 Hub-to-Edge gRPC sync, central offline Range Leases, Active/Passive Raft HA (< 500 ms failover), and Enterprise SSO (OIDC, SAML 2.0, LDAP/AD).
- **Four-Eyes Quality Governance, GHS/CLP & IQ/OQ (`crates/enterprise/zetik-compliance`, `packages/compliance-ui`)**: Visual revision diff comparator, `DRAFT -> QA_REVIEW -> APPROVED_PROD` workflow with 21 CFR Part 11 composite PQC signatures, GHS/CLP chemistry engine (BS 5609 bicolor), one-click PDF/A IQ/OQ qualification dossiers, sanitary inspection search/export, and signed CycloneDX 1.6 SBOM export.
- **Air-Gap Diagnostics & PQC Licensing (`crates/zetik-assist`, `crates/enterprise/zetik-license`)**: 50 MB Flight Recorder, hybrid-KEM encrypted `.zdiag` export with mandatory geometric PII Scrubber, Cold-Root-signed `.zfix` declarative patches, `.zlic` PQC license verification with 30-day non-blocking grace period, and systematic LT Fountain Code Base45 QR activation.
- **Immutable A/B Zetik OS Appliance (`crates/zetik-os`, `os/`)**: `mkosi` and `systemd-repart` appliance recipes (XCP-ng, KVM/Proxmox, VMware, DIN-rail `x86_64`/`aarch64`), dm-verity A/B root slots with Cold-Root-signed `.zos` updates and 5-second Boot Assessment Window rollback, zero-shell `zetik-tui` console (ADR-0012), encrypted `.zdr` disaster recovery, and Level-3 allowlisted maintenance RPCs.

#### Milestone 4 — Industry 4.0 OT, Enterprise ERP & Self-Service Portals
- **OT PLCs, ISO Vision Cameras & Inline Coders (`crates/enterprise/zetik-ot`)**: Clean-room OPC-UA, Modbus TCP, and MQTT Sparkplug B clients, closed-loop ISO/IEC 15415/15416 vision camera integration (Cognex, Keyence, Sick, Datalogic), and inline CIJ/TIJ/Laser coder drivers (Domino, Markem-Imaje, Videojet).
- **Enterprise ERP Connectors & External Addons (`crates/enterprise/zetik-erp`, `addons/erpnext_zetik_print`, `addons/dolibarr_zetik_print`)**: Certified SAP S/4HANA & ECC (BC-XOM/IDoc), Microsoft Dynamics 365, and Sage X3 connectors plus official `GPL-3.0-or-later` ERPNext and Dolibarr addons.
- **Product-Led Web Portal (`apps/web-portal`)**: 100% static air-gap-safe bilingual EN/FR portal featuring Home Zetik Studio Live, `/checker`, 4-scenario Wasm Playground, 36-month integer euro-cent TCO/ROI simulator, transparent pricing, and static Air-Gap Download Center.
- **Commercial Customer & Integrator Partner Portals (`crates/enterprise/zetik-portal`, `apps/portal-ui`)**: Authenticated B2B portal with `HttpOnly` sessions, CSRF, 5-role RBAC, mandatory TOTP for `ZetikOperator`, EU VIES VAT quotes, Purchase Orders, PSP webhook reconciliation, Factur-X EN 16931 PDF/A-3b invoicing, Mode A/B `.zlic` licensing, `.zdiag`/`.zfix` dropbox, Customer Document Vault, and Self-Service Integrator Partner Portal (NFR licenses, 30-day Trial Claim Tokens, scoped technical delegation, Buy-Resell, and cash-basis commission ledger).

#### Release Readiness & v1.0 Hardening
- **Leader-Gated OT Bridge & Persistent Idempotency**: Wired leader-gated OT Bridge lifecycle into the Enterprise Edge Raft HA runtime and persisted the OT idempotency replay window (`session_epoch`, `trigger_seq`) in Edge SQLite across restarts and leader failovers.
- **Shop-Floor RFID Recovery & Restart Persistence**: Added authorized `PAUSED` RFID job resume API and Station/Edge UI actions resuming from the next unallocated SSCC without gaps, plus SQLite persistence for per-printer `~RV` counter baselines and pending reconciliation decisions.
- **Production Fail-Closed Hardening & CLI TOTP Bootstrap (`crates/zetik-http-guard`)**: Enforced `ZETIK_ENV=production` fail-closed startup guards (PostgreSQL TLS, `Secure` cookies, non-in-memory PSP/email adapters, Cold Root key presence), built-in HTTP rate limiting (`429 Too Many Requests` + `Retry-After`) with trusted-proxy verification, security headers (`HSTS`, `CSP`, `X-Content-Type-Options`, `X-Frame-Options`), and `zetik-hub bootstrap` / `zetik-portal bootstrap` CLI commands with mandatory RFC 6238 TOTP enrollment.
- **Split Open Core Release Pipeline, Dual-Edition Appliances & Packaging**: Added private monorepo / clean-history public Community mirror (`zetik-hq/zetik`, ADR-0019) via `scripts/export-community.py` and `scripts/check-community-leakage.py`, dual-edition (`community`/`enterprise`) Zetik OS Appliance builds, static musl `.tar.zst` tarballs, multi-arch OCI Dockerfiles and production Compose stacks (`docker/`), deterministic ERP addon packagers, offline Cold Root `zetik-image seal-release` / `verify-release` and web portal manifest regeneration, enforced CycloneDX 1.6 SBOM `--check` drift gate, and GitHub SLSA Build Provenance attestations on Community releases.
- **Executable Production Runbooks & GA Security Policy**: Authored production runbooks in `docs/ops/` (Cold Root ceremony, central server deployment, shop-floor Edge HA & Zetik OS Appliance ops, and 21 CFR Part 11 / NIS2 incident response), updated `SECURITY.md` for `v1.x` GA support and offline Cold Root verification, and synchronized root documentation and ADRs `0001`–`0019`.
