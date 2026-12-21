# Cold Root Ceremony and PQC Key Lifecycle

This runbook covers the offline lifecycle of the Zetik Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`), operational License Delegation Certificates (`Ed25519 + ML-DSA-87`) for `zetik-portal`, offline release sealing with `zetik-image seal-release`, key rotation and revocation, and offline backup verification.

## Trust-Chain Invariants (ADR-0005, ADR-0010)

- The Cold Root private seed (64 raw bytes) is generated and used strictly on an air-gapped signing workstation with networking hardware disabled or removed.
- CI workflows (`.github/workflows/release-enterprise.yml`, `.github/workflows/release-community-mirror.yml`, and `.github/workflows/appliance-images.yml`) never hold or touch the Cold Root seed. CI builds deterministic artifacts and CI-seeded `.zos` bundles; the offline ceremony re-seals them under `Domain::ColdRelease`.
- Operational license issuance uses a short-lived `Ed25519 + ML-DSA-87` key pair backed by a Cold Root-signed License Delegation Certificate (`Domain::ColdRelease`), and signs `.zlic` tokens under `Domain::License`. Operational keys can be rotated or revoked without rebuilding air-gapped Edge binaries.

## Prerequisites

- Organization `Actions` and `Packages` billing budgets on `zetik-hq` are non-zero (not `Usage blocked` at `$0.00`), and self-hosted `[self-hosted, linux, x64, zetik]` runners are online.
- Air-gapped workstation booted from verified read-only live media (no Wi-Fi, Bluetooth, or Ethernet connected).
- Prebuilt static `zetik-image` binary transferred via read-only media (built from `crates/zetik-os/src/bin/zetik-image.rs` via `scripts/package-musl-tarballs.sh`).
- Two encrypted offline storage media (primary + fireproof offsite backup) for the 64-byte Cold Root seed and recovery checklist.
- Two witnesses present to sign the ceremony log (dual custody).

## 1. Generate the Air-Gapped Cold Root Seed

Create the 64-byte seed in RAM (`/dev/shm`), set strict permissions, and never write it unencrypted to a persistent disk:

```bash
umask 077
mkdir -p /dev/shm/zetik-ceremony
head -c 64 /dev/urandom > /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed
chmod 600 /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed
wc -c /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed
```

Verify the byte count is exactly `64`. Immediately create an AES-256 symmetrically encrypted offline backup and verify round-trip decryption in `/dev/shm` before ever shredding the RAM copy, and record the `SHA-512` of the public verifying key exported during the first sealing run (never record or print the seed itself):

```bash
umask 077
mkdir -p "${HOME}/zetik-cold-root-backups"
gpg --symmetric --cipher-algo AES256 \
  --output "${HOME}/zetik-cold-root-backups/zetik-cold-root-2026-v2.seed.gpg" \
  /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed
gpg --decrypt --pinentry-mode loopback \
  --output /dev/shm/zetik-ceremony/verify.seed \
  "${HOME}/zetik-cold-root-backups/zetik-cold-root-2026-v2.seed.gpg"
cmp -s /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed /dev/shm/zetik-ceremony/verify.seed
shred -u /dev/shm/zetik-ceremony/verify.seed
```

Copy the encrypted `.seed.gpg` archive to both offline backup media (primary + fireproof offsite backup) before shredding `/dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed`. Pass `--pinentry-mode loopback` when decrypting in headless or non-GUI TTY sessions so GPG prompts reliably for the passphrase.

## 2. Issue an Operational License Delegation Certificate (`zetik-portal`)

`zetik-portal` signs `.zlic` artifacts with an operational `Ed25519 + ML-DSA-87` key pair (64-byte operational seed) delegated by the Cold Root per `docs/adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic.md`.

1. Generate a fresh 64-byte operational seed on the air-gapped workstation:

```bash
head -c 64 /dev/urandom > /dev/shm/zetik-ceremony/op-license-2026-q4.seed
chmod 600 /dev/shm/zetik-ceremony/op-license-2026-q4.seed
```

2. Sign the `LicenseDelegationCertificate` (binding `issuer_key_id`, operational `Ed25519 + ML-DSA-87` verifying key, and `not_before` / `not_after` validity window, typically 12 months) with the Cold Root under `Domain::ColdRelease` using `crates/enterprise/zetik-license` delegation primitives.
3. Wrap the 64-byte operational seed at rest with AES-256-GCM using `ZETIK_PORTAL_SECRET_KEY_HEX` and AAD `zetik-portal:license-signer:v1:<issuer_key_id>` (see `crates/enterprise/zetik-portal/src/license_signer.rs`).
4. Provision `zetik-portal` with the three production environment variables (never use `ZETIK_PORTAL_LICENSE_SIGNER_SEED_HEX` in production):
   - `ZETIK_PORTAL_LICENSE_ISSUER_KEY_ID` (for example `zetik-license-op-2026-q4`)
   - `ZETIK_PORTAL_LICENSE_DELEGATION_CERT_B64` (base64-encoded Cold Root-signed delegation certificate)
   - `ZETIK_PORTAL_LICENSE_SIGNER_ENCRYPTED_SEED_B64` (base64-encoded AES-256-GCM wrapped operational seed)
5. Shred the plaintext operational seed from `/dev/shm`:

```bash
shred -u /dev/shm/zetik-ceremony/op-license-2026-q4.seed
```

## 3. Offline Release Sealing Ceremony (`seal-release`)

After `.github/workflows/release-enterprise.yml` publishes a private draft release on `zetik-hq/zetik-monorepo` and `.github/workflows/release-community-mirror.yml` triggers the public Community release on `zetik-hq/zetik`, transfer the downloaded release directory onto the air-gapped workstation via clean media.

1. Verify the pre-ceremony checksums and SLSA provenance on an online staging machine before transferring the archive offline:

```bash
sha512sum -c SHA512SUMS
gh attestation verify <artifact-file> --repo zetik-hq/zetik
```

2. On the air-gapped workstation, use the interactive step-by-step wrapper `scripts/cold-root-ceremony.sh` (which checks RAM free space, refuses symlinked seeds, verifies both channels share the same Cold Root fingerprint, and confirms before shredding) or invoke `scripts/seal-release.sh` directly against the staged release directory:

```bash
# Option A: Guided step-by-step ceremony (recommended)
# Allocate >= 14 GB free on /dev/shm to keep staging, work copies, and exported
# .zos bundles all in RAM. If /dev/shm is smaller, override SEALED_OUT_DIR to a
# disk path for the already-signed public outputs ONLY (never the plaintext seed).
export EXPECTED_SHA512="<pinned-sha512-from-previous-release-manifest>"
scripts/cold-root-ceremony.sh all

# Option B: Direct low-level sealing wrapper
export ZETIK_IMAGE=/media/tools/zetik-image

scripts/seal-release.sh seal \
  --release-dir /dev/shm/release-v1.2.0 \
  --seed-file /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed \
  --key-id zetik-cold-root-2026-v2 \
  --version 1.2.0 \
  --date 2026-12-21 \
  --channel community \
  --url-prefix /releases/v1.2.0 \
  --manifest-out /dev/shm/release-v1.2.0/release-manifest.json
```

`zetik-image seal-release` performs all steps atomically and deterministically:
- Verifies every decompressed and compressed payload `SHA-512` inside each `*.zos` bundle and re-signs the canonical CBOR header under `Domain::ColdRelease`.
- Validates and signs every `*.cdx.json` CycloneDX 1.6 SBOM (`<sbom>.sig`).
- Exports `zetik-cold-root-2026-v2.pub` and computes its canonical `SHA-512` fingerprint.
- Generates deterministic GNU-format `SHA512SUMS` and `SHA512SUMS.sig`.
- Regenerates `release-manifest.json` for `apps/web-portal/src/downloads/release-manifest.json`.

Repeat `seal` and `verify` for the private Enterprise artifact directory with `--channel enterprise` (omitting `--manifest-out`) using the same Cold Root seed before shredding it.

3. Verify the sealed output offline before leaving the air-gapped workstation:

```bash
scripts/seal-release.sh verify \
  --release-dir /dev/shm/release-v1.2.0 \
  --trust-root /dev/shm/release-v1.2.0/zetik-cold-root-2026-v2.pub \
  --manifest /dev/shm/release-v1.2.0/release-manifest.json
```

4. Copy only the signed outputs (`*.zos`, `*.cdx.json.sig`, `SHA512SUMS`, `SHA512SUMS.sig`, `zetik-cold-root-2026-v2.pub`, and `release-manifest.json`) to the outbound transfer medium.
5. Shred the in-RAM seed copy and power off the air-gapped workstation:

```bash
shred -u /dev/shm/zetik-ceremony/zetik-cold-root-2026-v2.seed
```

6. On the online workstation, commit the updated `apps/web-portal/src/downloads/release-manifest.json`, validate it with `pnpm --filter @zetik/web-portal test`, and upload the sealed artifacts to the release.

## 4. Key Rotation and Revocation

### Planned Operational Key Rotation (Annual)

1. At least 30 days before `not_after`, generate a new operational `Ed25519 + ML-DSA-87` key pair and issue a new Cold Root-signed `LicenseDelegationCertificate` with a distinct `issuer_key_id`.
2. Distribute the new delegation certificate to air-gapped deployments via `POST /api/v1/license/delegations` on `zetik-hub` and `zetik-edge-enterprise` (and bundle it in the next release).
3. Switch `zetik-portal` environment variables to the new `issuer_key_id`, delegation cert, and encrypted seed, then restart `zetik-portal`.
4. Existing `.zlic` tokens signed by the previous key remain valid until their own expiry, preserving ADR-0008 Zero Factory Stoppage.

### Emergency Operational Key Revocation

1. Stop `zetik-portal` immediately and remove the compromised `ZETIK_PORTAL_LICENSE_SIGNER_ENCRYPTED_SEED_B64`.
2. Issue a replacement operational key pair and delegation certificate on the air-gapped workstation.
3. Publish a signed `.zfix` configuration patch (signed by the Cold Root under `Domain::ColdRelease`) revoking the compromised `issuer_key_id` for air-gapped Edge nodes, and re-issue affected `.zlic` licenses.

### Cold Root Rotation (Multi-Year or Compromise)

Because deployed binaries pin the Cold Root public key, rotating the Cold Root requires:
1. Generating a new `Ed25519 + SLH-DSA-SHA2-256s` seed offline (`zetik-cold-root-<year>-v2`).
2. Shipping a transitional release signed by the outgoing Cold Root that embeds both the outgoing and incoming trust-root public keys.
3. Re-issuing operational License Delegation Certificates under the new Cold Root, then retiring the outgoing key on the following release.

## 5. Offline Backup Verification (Semi-Annual Drill)

Every 6 months, verify both encrypted offline media on an air-gapped workstation without exposing the seed:

1. Decrypt the backup container into `/dev/shm/zetik-drill/cold-root.seed` using `gpg --decrypt --pinentry-mode loopback`.
2. Run `zetik-image seal-release` on a disposable test directory containing a dummy artifact and confirm the exported `<key_id>.pub` `SHA-512` fingerprint matches the published `zetik-cold-root-2026-v2.pub` bit-for-bit.
3. Run `zetik-image verify-release` against the test directory and confirm exit code `0`.
4. Shred `/dev/shm/zetik-drill/cold-root.seed`, log the verification date and witnesses, and return media to sealed storage.
