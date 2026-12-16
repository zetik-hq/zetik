---
status: accepted
---

# Two-tier PQC trust chain for .zfix and .zlic artifacts

Deployed binaries pin one offline Zetik Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`, matching `zetik-compliance` `IQ-02`), which signs `.zfix` configuration patches directly under `Domain::ColdRelease` and signs short-lived operational License Delegation Certificates (`Ed25519 + ML-DSA-87` with `key_id` and validity window). Operational license-issuing keys sign `.zlic` tokens under `Domain::License`, referencing their delegation certificate by `key_id` so `.zlic` artifacts stay around 5 KB for optical QR activation instead of embedding a ~30 KB SLH-DSA signature. This allows rotating or revoking operational license-signing keys without rebuilding air-gapped Edge binaries while keeping the hash-based Cold Root strictly offline.

## Considered Options

- **Flat pinned root keys.** Simpler wire format, but rotating an operational `.zlic` signing key requires upgrading every deployed air-gapped plant.
- **Reuse the Hub internal PKI or Compliance PQC Authority Key.** Rejected because customers must not self-issue commercial `.zlic` licenses or `.zfix` vendor patches.
- **Offline Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`) + signed License Delegation Certificates (`Ed25519 + ML-DSA-87`)** (chosen).

## Consequences

- `.zlic` payloads carry `issuer_key_id` rather than embedding the ~30 KB SLH-DSA delegation signature; delegation certificates are bundled in releases and importable offline.
- A direct pinned license-key mode remains available for deterministic tests and local development.
- Both `.zfix` and `IQ-02` `ReleaseManifest` share the same Cold Root trust anchor under `Domain::ColdRelease`.
