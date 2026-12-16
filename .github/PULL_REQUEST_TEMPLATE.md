## Summary

<!-- Describe what this PR changes and why. -->

## Related Issue / Epic

<!-- Link the issue or Epic from PROGRESS.md (e.g., Closes #12, EPIC 1.1). -->

## Architectural Invariants Checklist (Blocking)

- [ ] **Integer Geometry (`i64` + `BTreeMap`)**: Zero `f32`/`f64` layout or geometry math in `zetik-ir` / `zetik-render`; serialized IR uses `BTreeMap` exclusively.
- [ ] **Zero External Runtime Calls**: No calls to external APIs, remote fonts, or CDNs at runtime (100% offline / Air-Gap compatible).
- [ ] **Open Core Boundary**: All Community crates (`crates/zetik-*`, `relay/zetik-relay`) remain strictly `AGPL-3.0-only` with zero proprietary dependencies.
- [ ] **Post-Quantum Crypto Isolation**: All cryptographic operations go through `zetik-crypto`; no raw primitives in business crates.
- [ ] **Pure Rust Cross-Compilation**: No OpenSSL or non-portable C dependencies; `wasm32-unknown-unknown` and `musl` targets remain clean.
- [ ] **Testing & TDD**: Unit/integration tests added (including negative PQC tests where applicable); `cargo test --workspace` and frontend checks pass locally.
- [ ] **Dual-License CLA**: I have signed (or will sign via PR comment) the [Zetik Dual-License CLA](CLA.md).
