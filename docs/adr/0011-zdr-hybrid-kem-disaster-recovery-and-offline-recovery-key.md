---
status: accepted
---

# `.zdr` Disaster Recovery sealed to an offline hybrid-KEM recovery key

The Zetik OS Appliance exports a daily DR Snapshot Archive (`.zdr`): 8-byte magic `ZTK\x01DR\x00\x00`, 1-byte `SuiteId` `0x12` (`X25519MlKem1024Aes256Gcm`), a cleartext canonical CBOR header (`schema_version`, `created_at_utc`, `source_version`, `recovery_key_id`, `payload_sha512`) bound as AEAD associated data, and a `HybridEnvelope` under `Domain::Envelope` wrapping a `miniz_oxide`-compressed archive. The payload is an atomic SQLite `VACUUM INTO` snapshot (templates, commit history, quality approval certificates, serial counters, printer fleet configuration, `print_ledger`) plus auxiliary appliance configuration. Archives are sealed to a customer-owned DR Recovery Keypair: the public encapsulation key lives on the appliance for unattended exports, and the private decapsulation key is exported once offline during setup and never stored on the appliance. Restore verifies the archive, decrypts with the offline key, runs `PRAGMA integrity_check` and `print_ledger` chain verification, swaps `/var/lib/zetik/` atomically, and mints a fresh Hardware Fingerprint, so printing resumes in under 60 seconds under the 30-day non-blocking grace period.

## Considered Options

- **Symmetric passphrase encryption.** Rejected: the appliance would hold the secret needed for unattended exports, so a stolen mini-PC could decrypt every historical backup.
- **Copying the SQLite file while `zetik-edge` runs.** Rejected: the copy can be torn under WAL writers; stopping printing for backups is unacceptable on 3x8 lines.
- **Restoring the original Hardware Fingerprint.** Rejected: it would let one `.zlic` be cloned onto several machines.
- **Hybrid-KEM `.zdr` sealed to an offline DR Recovery Keypair, `VACUUM INTO` snapshots, and a fresh Hardware Fingerprint on restore** (chosen).

## Consequences

- The envelope reuses the `X25519 + ML-KEM-1024 + AES-256-GCM` suite and custody model of ADR-0004; all cryptography stays in `zetik-crypto`.
- A fresh Hardware Fingerprint enters the grace state machine of ADR-0008, so a restored appliance prints immediately while license cloning stays blocked.
- Losing the offline private key makes archives unrecoverable by design; setup must make the one-time export explicit.
- SMB/NFS destinations are systemd mount units, not embedded protocol clients; S3 Object Lock reuses the pure-Rust SigV4 pattern from `zetik-hub`.
