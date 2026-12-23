# Zetik Community

**Open-source industrial thermal labeling, GS1 Sunrise 2027 / Digital Product Passport (DPP) compliance, and post-quantum Air-Gap printing platform (`GNU AGPL-3.0-only`).**

Zetik is 100% Linux-native, written in pure Rust and TypeScript/WebAssembly, designed for bit-identical thermal rendering across `x86_64`, `aarch64`, and browser Wasm with zero external cloud dependencies at runtime.

## Architectural Invariants

1. **Zero Floating-Point Geometry (`i64` + `BTreeMap`)**: `zetik-ir` stores all dimensions and coordinates in signed integer micrometers (`1 mm = 1,000 um`) and uses `BTreeMap` exclusively for canonical `SHA-512` commit hashes. `zetik-render` quantizes to printer dots in integer nanometers (`i64`).
2. **Zero External Cloud Calls at Runtime**: 100% local and Air-Gap ready. All label rendering and previewing in Zetik Studio runs locally in the browser via `zetik-wasm`.
3. **Native Hybrid Post-Quantum Cryptography (`zetik-crypto`)**: All cryptographic operations are isolated in `zetik-crypto` (`Ed25519 + ML-DSA-65/87`, `Ed25519 + SLH-DSA-SHA2-256s`, `X25519 + ML-KEM-768/1024` + `AES-256-GCM`, chained `SHA-512`, `KMAC256` Base32 Crockford).
4. **Zero SSH for Support (`zetik-assist`)**: Outbound client-initiated WSS/Yamux over PQC TLS 1.3 on HTTPS port 443 with Kill Switch, plus `.zdiag`/`.zfix` Air-Gap artifacts and geometric PII scrubbing.
5. **Pure Rust Cross-Compilation**: Builds cleanly for Linux native, `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, and `wasm32-unknown-unknown`.

## Quick Start

```bash
# Rust workspace checks
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features

# Frontend workspace checks
pnpm install --frozen-lockfile
pnpm build:wasm
pnpm lint
pnpm typecheck
pnpm test
VITE_STUDIO_URL=http://127.0.0.1:4173/ pnpm build
```

## Documentation & Governance

- Operator guides and Architecture Decision Records are indexed in [docs/README.md](docs/README.md).
- Release history is tracked in [CHANGELOG.md](CHANGELOG.md); security policy and offline Cold Root verification are in [SECURITY.md](SECURITY.md).
- Repository topology and Enterprise NDA audit access are documented in [ADR-0019](docs/adr/0019-private-monorepo-and-public-community-mirror.md).

## Licensing & Contributions

- Community core (`crates/zetik-*`, `relay/zetik-relay`, `apps/*`, `packages/*`, `os/*`): [GNU AGPL-3.0-only](LICENSE)
- External ERP Addons (`addons/*`): Odoo modules under `LGPL-3`; ERPNext and Dolibarr modules under `GPL-3.0-or-later` (see each addon's manifest/license)
- All contributors must accept the [Dual-License CLA](CLA.md) before pull requests can be merged. See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.
