---
status: accepted
---

# Hybrid KEM encryption and key custody for .zdiag bundles

Air-Gap Diagnostic Bundles (`.zdiag`) are encrypted with `SuiteId::X25519MlKem1024Aes256Gcm` (`0x12`) under `Domain::Envelope` in `zetik-crypto`. By default, exports seal to Zetik Support's pinned public encapsulation key, with a cleartext `recipient_key_id` in the unencrypted header to enable clean key rotation across releases. Operators may also configure a customer or integrator public encapsulation key so Defense/Pharma sites can decrypt and inspect scrubbed `.zdiag` exports locally before forwarding them to Zetik Support.

## Considered Options

- **Hardcode a single Zetik Support key with no override.** Rejected because regulated Defense and Pharma sites often require local CISO verification of exported archives before they leave an air-gapped facility.
- **Implement `SecP384r1 + ML-KEM-1024` (`SuiteId 0x13`) in `zetik-crypto` first.** Rejected because `X25519 + ML-KEM-1024 + AES-256-GCM` (`0x12`) already matches contract `00.1` and EPIC 3.1 CNSA mode without introducing new cryptographic surface.
- **`X25519 + ML-KEM-1024 + AES-256-GCM` with pinned Support key (`recipient_key_id`) plus optional operator-configured recipient key** (chosen).

## Consequences

- Reuses existing `HybridEncapsulationKey::seal` and `HybridDecapsulationKey::open` in `zetik-crypto` with zero new cryptographic primitives.
- Pinned Zetik Support encapsulation keys must be versioned and rotated via `recipient_key_id`.
- `SuiteId::SecP384r1MlKem1024Aes256Gcm` (`0x13`) remains deferred until an explicit OIV requirement mandates NIST P-384 over X25519.
