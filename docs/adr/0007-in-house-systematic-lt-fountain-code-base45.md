---
status: accepted
---

# In-house pure-Rust systematic LT Fountain Code with Base45 QR framing

Optical air-gap `.zlic` activation uses a ~250-LOC pure-Rust, zero-`unsafe`, zero-dependency systematic Luby Transform (LT) Fountain Code with Base45 (RFC 9285) uppercase alphanumeric framing and a `SHA-512` integrity check via `zetik-crypto`. The encoder emits pure systematic slices for `seq = 1..=k` followed by deterministic XOR repair combinations for `seq > k`, and a single decoder accepts any `k >= 1`—defaulting to `k = 3` (1-second 3-QR loop, QR Version 30-L) for crisp displays with a High-Legibility mode (`k = 8..10`, QR Version 17–19) for rugged shop-floor 2D scanners. Primary-source auditing disqualified `raptorq` (Qualcomm IETF IPR #2554 patent risk and internal `unsafe`), `bc-ur` (`BSD-2-Clause-Patent`, rejected by `deny.toml`), and `ur 0.5.2` (transitively pulls `minicbor` under `BlueOak-1.0.0`, rejected by `deny.toml`, plus `bitcoin_hashes`).

## Considered Options

- **Add `BlueOak-1.0.0` to `deny.toml` and adopt `ur 0.5.2`.** Rejected because it requires modifying the workspace license policy, drags `bitcoin_hashes` into the pharma/NIS2 CycloneDX SBOM, and uses Bytewords (2 chars/byte -> QR Version 36-L at `k = 3`).
- **Adopt `raptorq 2.0.2` (RFC 6330).** Rejected due to Qualcomm IPR #2554 patent exposure outside WWAN standards, internal `unsafe` code, and unnecessary GF(256) complexity for ~5 KB payloads.
- **In-house pure-Rust systematic LT Fountain Code + Base45 framing** (chosen).

## Consequences

- Adds zero third-party Rust crates, passes `cargo deny check`, compiles cleanly to native, `musl`, and `wasm32-unknown-unknown`, and keeps the CycloneDX SBOM free of cryptocurrency dependencies.
- Base45 reduces QR character density by 25% compared to Bytewords (1.5 vs 2.0 chars/byte).
- Wire format is Zetik-specific rather than Blockchain Commons UR-interoperable, which is acceptable because both encoder (Portal/CLI/Wasm) and decoder (`zetik-license`/Station/Edge UI) are Zetik-owned.
