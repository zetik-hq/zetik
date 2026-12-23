---
status: accepted
---

# Private Monorepo and Clean-History Public Community Mirror

Zetik separates source-code visibility from licensing by operating a **Private Monorepo** (`zetik-hq/zetik-monorepo`) paired with an automated, **Clean-History Public Community Mirror** (`zetik-hq/zetik`). This supersedes the initial public-monorepo visibility assumption for commercial modules while preserving full `AGPL-3.0-only` openness for Zetik Community and `LGPL-3` (Odoo) or `GPL-3.0-or-later` (ERPNext, Dolibarr) openness for **External ERP Addons**.

All commercial Enterprise source code (`crates/enterprise/*`, `apps/hub-ui`, `apps/portal-ui`, Enterprise `Zetik OS Appliance` overlays under `os/mkosi/editions/enterprise/`, Enterprise OCI/Compose stacks under `docker/zetik-hub`, `docker/zetik-portal`, `docker/compose/zetik-hub`, and `docker/compose/zetik-portal`, `crates/enterprise/LICENSE-COMMERCIAL`, and Enterprise-only E2E suites and workflows) remains strictly inside the private `zetik-hq/zetik-monorepo`. Every public Community release and main-branch sync is materialized deterministically by `scripts/export-community.py` into a standalone, self-building tree containing strictly `AGPL-3.0-only` crates, apps, Community appliance recipes, templates, public docs/ADRs, and `LGPL-3` or `GPL-3.0-or-later` **External ERP Addons**, along with filtered workspace manifests (`Cargo.toml`, `package.json`), standalone lockfiles (`Cargo.lock`, `pnpm-lock.yaml`), and Community CI workflows.

Before any exported tree is pushed to `zetik-hq/zetik`, `scripts/check-community-leakage.py` runs as a mandatory zero-leakage gate and fails if any commercial crate directory, commercial web app, commercial license file, commercial license marker, or commercial crate reference in manifests, lockfiles, scripts, Docker/OS recipes, E2E suites, or CI workflows appears in the exported tree.

Regulated Enterprise customers (21 CFR Part 11 pharmaceutical manufacturers, NIS2 CISOs, and accredited industrial integrators) retain full source-code auditability through two complementary paths:

- **Public AGPL/GPL auditability:** Every cryptographic primitive (`zetik-crypto`), deterministic renderer (`zetik-render`, `zetik-ir`, `zetik-gs1`), printer spooler/backends (`zetik-spool`, `zetik-backends`), geometric PII scrubber (`zetik-assist`), Community edge runtime (`zetik-edge`), appliance OS verifier (`zetik-os`), and external ERP addon (`addons/*`) is publicly auditable in `zetik-hq/zetik` with zero registration or NDA.
- **NDA read-only Enterprise audit access:** Customers and third-party auditors requiring source inspection of commercial crates (`crates/enterprise/*`, `apps/hub-ui`, `apps/portal-ui`) receive time-bounded, read-only access to tagged snapshots of `zetik-hq/zetik-monorepo` under a standard mutual NDA without publishing proprietary commercial modules to the public internet.

## Considered Options

- **Keep commercial Enterprise source code inside a public monorepo.** Rejected because public visibility of `crates/enterprise/*`, `apps/hub-ui`, and `apps/portal-ui` exposes proprietary OT/ERP runtimes, commercial portal billing logic, and licensing internals to trivial unauthorized redistribution while offering no additional compliance benefit over NDA read-only audit access.
- **Maintain two permanently diverging repositories (`zetik` and `zetik-enterprise`) with manual cross-repo syncing.** Rejected because splitting the engineering workspace breaks atomic cross-crate refactoring, duplicates CI and dependency management, and invites drift between Community ports (`EdgeCapability`, `OtBridgePort`, `ErpBridgePort`) and Enterprise implementations.
- **Private monorepo (`zetik-hq/zetik-monorepo`) with deterministic, clean-history public Community mirror (`zetik-hq/zetik`) and NDA read-only audit access** (chosen).

## Consequences

- Engineering develops atomically inside `zetik-hq/zetik-monorepo`, where `scripts/check-open-core-boundary.sh` continues to enforce zero Community-to-Enterprise dependencies on every commit and PR.
- `zetik-hq/zetik` receives clean-history commits containing zero commercial history, zero commercial files, and zero commercial references in manifests, lockfiles, scripts, or CI workflows.
- The exported Community workspace builds and tests independently (`cargo check`, Community unit tests, Wasm build, and frontend lint/typecheck/build) without requiring PostgreSQL 19 or any commercial crate.
- External community contributors submit pull requests against `zetik-hq/zetik` under the existing CLA, and maintainers import accepted contributions into `zetik-hq/zetik-monorepo` before the next deterministic mirror sync.
