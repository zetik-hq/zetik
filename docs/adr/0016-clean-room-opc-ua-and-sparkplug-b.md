---
status: accepted
---

# Clean-room OPC-UA and Sparkplug B implementations

`zetik-ot` implements the OPC-UA binary protocol (`opc.tcp`) and MQTT Sparkplug B v3.0 itself, in pure Rust, from the public specifications. The OPC-UA subset covers UACP (`HEL`, `ACK`, `OPN`, `MSG`, `CLO`), `SecurityPolicy::None` and `Basic256Sha256`, and the `Read`, `Write`, and `CreateSubscription`/`Publish` services a PLC tag handshake needs. All of its cryptography goes through `zetik-crypto`. Sparkplug B encodes payloads with the workspace `prost` crate over the workspace `rumqttc` client. Modbus TCP uses `tokio-modbus` 0.17 (`MIT OR Apache-2.0`, pure Rust), the only new third-party crate. Every socket read goes through the bounded readers of `zetik_ot::frame`.

## Considered Options

- **Depend on an existing OPC-UA stack.** Rejected: it would bring `openssl` or C FFI, or an `MPL-2.0` exception in `deny.toml`. Either breaks the static musl build or the zero-exception license policy.
- **Depend on a third-party Sparkplug B crate.** Rejected: Sparkplug B is a small protobuf schema over MQTT, and the workspace already vets `prost` and `rumqttc`. Another crate adds supply-chain surface for little code.
- **Clean-room subsets on vetted workspace crates, crypto through `zetik-crypto`** (chosen).

## Consequences

- `cargo deny check` passes with zero new license exceptions, and the crate cross-compiles to `x86_64` and `aarch64` musl.
- The OPC-UA subset is not the full OPC-UA 1.04 specification. Field rollout waits for interop tests against Siemens S7, Schneider, and Rockwell OPC-UA servers, outside air-gapped CI.
- Every frame limit is explicit, so a malformed shop-floor frame cannot exhaust memory.
