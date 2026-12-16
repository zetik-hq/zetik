# Contributing to Zetik

Thank you for contributing to Zetik. Every pull request is validated by automated checks to preserve Zetik's Open Core boundary, deterministic industrial rendering, and post-quantum security guarantees.

## 1. Dual-License CLA Requirement

Before any pull request can be merged, you must electronically sign the [Zetik Dual-License CLA](CLA.md), which authorizes `zetik-hq` to distribute contributions under both `GNU AGPL-3.0-only` (Zetik Community) and Zetik Pro / Enterprise commercial licenses.

The automated `cla-check` bot will comment on your first pull request. Reply with:

```text
I have read the CLA Document and I hereby sign the CLA
```

## 2. The 7 Non-Negotiable Architectural Invariants

1. **Integer Geometry (`i64` + `BTreeMap`)**: No floating-point (`f32`/`f64`) layout or geometry math in `zetik-ir` or `zetik-render` (`#![deny(clippy::float_arithmetic)]` is enforced). Always use `BTreeMap` in serialized IR structures for deterministic `SHA-512` commit hashes.
2. **Zero External Runtime Network Calls**: Everything in Zetik Studio and core crates must work 100% offline / Air-Gap via `zetik-wasm`. Never call external CDNs, remote fonts, or third-party label APIs.
3. **Strict Open Core Boundary**: Community crates (`crates/zetik-*`, `relay/zetik-relay`) must stay `AGPL-3.0-only` and must NEVER depend directly or transitively on `crates/enterprise/*`. Verified automatically by `scripts/check-open-core-boundary.sh`.
4. **Post-Quantum Cryptography Isolation**: Never call cryptographic primitives directly in business crates. All signing, KEM, AEAD, hashing, and KMAC operations go through `zetik-crypto`.
5. **Zero SSH for Support**: Remote support uses client-initiated outbound WSS/Yamux over PQC TLS 1.3 on port 443 (`zetik-assist`), never OpenSSH port 22.
6. **Pure Rust Cross-Compilation**: No OpenSSL or non-portable C dependencies (`cargo-deny` bans `openssl*` and `native-tls`). All core crates must build cleanly on Linux native, `musl`, and `wasm32-unknown-unknown`.
7. **Final Data Structures from Day 1**: Preserve schema compatibility with Milestones 2-4 (RFID, fragments, chained `print_ledger`, offline `serial_leases`).

## 3. Development Methodology

- **Vertical Slices & TDD**: Work in small vertical slices (tracer bullets). Write a failing integration test at the public API seam first (Red), implement the minimal code to pass (Green), then refactor cleanly.
- **Deterministic Tests**: No real network calls, no wall-clock dependence, and seeded RNG for reproducible tests.
- **Rust Guidelines**: Zero `unsafe` code (`#![forbid(unsafe_code)]`), full rustdoc on public items (`#![deny(missing_docs)]`), redacted `Debug` on secret types, and `clippy -D warnings` clean.

## 4. Pull Request & Commit Conventions

- **Conventional Commits**: PR titles MUST follow Conventional Commits (`feat(crypto): ...`, `fix(gs1): ...`, `docs: ...`, `ci: ...`, `chore: ...`). Because `main` uses Squash-only linear history, the PR title becomes the commit message on `main`.
- **Language**: All code, comments, documentation, commit messages, PR titles/bodies, and issues must be written in English.
- **Code Owners**: Changes touching `crates/zetik-crypto/**`, `crates/enterprise/**`, `.github/**`, `CLA.md`, `LICENSE`, or `deny.toml` require `CODEOWNERS` review.

## 5. Local Verification Before Opening a PR

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo test --doc --workspace
cargo deny check advisories bans licenses sources
bash scripts/check-open-core-boundary.sh
cargo build -p zetik-crypto --target wasm32-unknown-unknown
pnpm lint && pnpm typecheck
```
