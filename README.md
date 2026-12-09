# Zetik

**Open Core industrial thermal labeling, GS1 Sunrise 2027 / Digital Product Passport (DPP) compliance, and post-quantum Air-Gap printing platform.**

Zetik is 100% Linux-native, written in pure Rust and TypeScript/WebAssembly, designed for bit-identical thermal rendering across `x86_64`, `aarch64`, and browser Wasm with zero external cloud dependencies at runtime.

## Architectural Invariants

1. **Zero Floating-Point Geometry (`i64` + `BTreeMap`)**: `zetik-ir` stores all dimensions and coordinates in signed integer micrometers (`1 mm = 1,000 um`) and uses `BTreeMap` exclusively for canonical `SHA-512` commit hashes. `zetik-render` quantizes to printer dots in integer nanometers (`i64`).
2. **Zero External Cloud Calls at Runtime**: 100% local and Air-Gap ready. All label rendering and previewing in Zetik Studio runs locally in the browser via `zetik-wasm`.
3. **Strict Open Core Separation**: Community crates (`crates/zetik-*`, `relay/zetik-relay`, `apps/*`, `addons/*`) are licensed under `GNU AGPL-3.0-only`. Enterprise multi-site and regulated modules are physically isolated in `crates/enterprise/*` and verified by CI (`scripts/check-open-core-boundary.sh`).
4. **Native Hybrid Post-Quantum Cryptography (`zetik-crypto`)**: All cryptographic operations are isolated in `zetik-crypto` following ANSSI and NSA CNSA 2.0 guidance (`Ed25519 + ML-DSA-65/87`, `Ed25519 + SLH-DSA-SHA2-256s`, `X25519 + ML-KEM-768/1024` + `AES-256-GCM`, chained `SHA-512`, `KMAC256` Base32 Crockford).
5. **Zero SSH for Support (`zetik-assist`)**: Outbound client-initiated WSS/Yamux over PQC TLS 1.3 on HTTPS port 443 with Kill Switch, plus `.zdiag`/`.zfix` Air-Gap artifacts.
6. **Pure Rust Cross-Compilation**: No OpenSSL or unwanted C dependencies — builds cleanly for Linux native, `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, and `wasm32-unknown-unknown`.
7. **Final Data Structures from Day 1**: No throwaway prototypes; IR and persistence schemas include fields for RFID, fragments, chained audit logs, and offline serial leases from Milestone 1.

## Monorepo Layout

```text
zetik/
├── crates/
│   ├── zetik-crypto/         # [AGPL-3.0-only] Hybrid PQC primitives & audit chain
│   ├── zetik-ir/             # [AGPL-3.0-only] Integer micrometer IR & validator
│   ├── zetik-gs1/            # [AGPL-3.0-only] GS1-128, Digital Link, Sunrise 2027, EPC
│   ├── zetik-expr/           # [AGPL-3.0-only] Deterministic dates & EU INCO allergens
│   ├── zetik-render/         # [AGPL-3.0-only] Nanometer dot-snapping & 1-bit rasterizer
│   ├── zetik-backends/       # [AGPL-3.0-only] ZPL II, TSPL2, SBPL, DPL, PDF/A
│   ├── zetik-wasm/           # [AGPL-3.0-only] Isomorphic browser Wasm bindings
│   ├── zetik-spool/          # [AGPL-3.0-only] Tokio spooler, pools, failover, simulator
│   ├── zetik-migrate/        # [AGPL-3.0-only] Reverse ZPL/TSPL decompiler & optical diff
│   ├── zetik-assist/         # [AGPL-3.0-only] HTTPS 443 PQC support & .zdiag/.zfix
│   ├── zetik-edge/           # [AGPL-3.0-only] Autonomous factory daemon (SQLite WAL)
│   └── enterprise/           # [Commercial] Isolated Zetik Pro / Enterprise modules
│       ├── zetik-hub/        # Multi-site control plane (PostgreSQL 17+, Range Leases)
│       ├── zetik-compliance/ # Four-Eyes 21 CFR Part 11, GHS/CLP, IQ/OQ PDF/A
│       ├── zetik-ot/         # OPC-UA, Modbus TCP, Sparkplug B, Vision cameras
│       └── zetik-erp/        # SAP BC-XOM/IDoc, Dynamics 365, Sage X3
├── apps/
│   ├── studio/               # Zetik Studio web designer & fleet cockpit
│   ├── station/              # Touch shop-floor kiosk & certified scale UI
│   └── web-portal/           # Product-led portal, GS1 Checker & Wasm Playground
├── addons/odoo_zetik_print/  # Official Odoo 16-19 connector
├── templates-catalog/        # 25 pre-certified industrial templates + 100 golden cases
└── relay/zetik-relay/        # [AGPL-3.0-only] Stateless blind relay on port 443
```

## Quick Start

```bash
# Rust workspace checks
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo deny check advisories bans licenses sources
bash scripts/check-open-core-boundary.sh
cargo build -p zetik-crypto --target wasm32-unknown-unknown

# Frontend workspace checks
pnpm install --frozen-lockfile
pnpm lint
pnpm typecheck
```

## Documentation

Operator and project guides are indexed in [docs/README.md](docs/README.md).

## Licensing & Contributions

- Community core: [GNU AGPL-3.0-only](LICENSE)
- Enterprise modules (`crates/enterprise/*`): [Zetik Commercial License](crates/enterprise/LICENSE-COMMERCIAL)
- All contributors must accept the [Dual-License CLA](CLA.md) before pull requests can be merged. See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.
