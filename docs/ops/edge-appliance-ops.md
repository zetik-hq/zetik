# Shop-Floor Edge HA and Zetik OS Appliance Operations

This runbook covers operating 3-node Raft HA `zetik-edge-enterprise` clusters and immutable `Zetik OS Appliance` nodes (`--edition community` and `--edition enterprise`).

## Architectural Invariants (ADR-0008, ADR-0010, ADR-0012)

- **Zero SSH and zero-shell console (ADR-0012)**: Zetik OS Appliances ship with no SSH daemon and no interactive shell escape. Local administration runs exclusively through `zetik-tui` on `tty1`, and remote administration runs over authenticated HTTPS APIs or `zetik-hub` mTLS.
- **Immutable A/B Root Slots and 5-second Boot Assessment Window (ADR-0010)**: OS updates apply only via cold-signed `.zos` bundles into the passive `dm-verity` root slot with a single-shot boot entry (`+1-0`). If `zetik-os boot-assess` fails or times out within 5 seconds of userspace start, the appliance reboots automatically into the previously blessed slot and appends `SYSTEM_UPDATE_ROLLBACK` to `print_ledger`.
- **Zero Factory Stoppage (ADR-0008)**: License expiration (`> J+30` after the 30-day `Grace` period), clock rollback warnings, or Hub WAN outages never halt existing `EdgePrint` production label printing.

## 1. Operating a 3-Node Raft HA Cluster (`zetik-edge-enterprise`)

A production HA cluster uses 2 active Edge nodes (`--ha-role edge`) and 1 lightweight quorum witness (`--ha-role witness`) so Raft maintains quorum across any single-node failure.

1. Generate a shared 32-byte cluster authentication secret (`ZETIK_HA_CLUSTER_SECRET`, 64 hex chars via `openssl rand -hex 32`) and distribute it to all 3 nodes.
2. Start the initial leader node (node 1) with `--ha-bootstrap` under `ZETIK_ENV=production`:

```bash
export ZETIK_ENV=production
export ZETIK_TRUSTED_PROXY=true
export ZETIK_EDGE_COOKIE_SECURE=true
export ZETIK_HA_CLUSTER_SECRET="<64-hex-chars>"

zetik-edge-enterprise serve \
  --ha-role edge \
  --ha-node-id 1 \
  --ha-cluster plant-lyon-line4 \
  --ha-raft-bind 10.20.4.11:4190 \
  --ha-peer 1=10.20.4.11:4190=http://10.20.4.11:4175 \
  --ha-peer 2=10.20.4.12:4190=http://10.20.4.12:4175 \
  --ha-peer 3=10.20.4.13:4190=witness \
  --ha-bootstrap \
  --bind 10.20.4.11:4175 \
  --ha-proxy-bind 10.20.4.11:4176 \
  --db /var/lib/zetik/zetik-edge.db \
  --license-dir /var/lib/zetik/licenses \
  --license-cold-root-file /usr/lib/zetik/trust-root.pub \
  --zfix-cold-root-file /usr/lib/zetik/trust-root.pub
```

3. Start node 2 (`--ha-role edge --ha-node-id 2`) and node 3 (`--ha-role witness --ha-node-id 3`) with the same `--ha-cluster`, `--ha-peer` list, and `ZETIK_HA_CLUSTER_SECRET`, omitting `--ha-bootstrap`.
4. Verify cluster health on each Edge node via `GET /healthz` and `GET /api/v1/system/self-test`.
5. For live VM migrations on XCP-ng, Proxmox, or VMware that change host DMI signals, re-bind the persisted hardware fingerprint without interrupting printing via `POST /api/v1/license/rebind` (ADR-0008).

## 2. Immutable A/B Root Slot Upgrades (`.zos`) and 5-Second Rollback

### Pre-Upgrade Verification

Before staging a `.zos` bundle onto a shop-floor appliance, verify its Cold Root signature, payload hashes, and edition (`community` or `enterprise`) on a staging workstation:

```bash
zetik-image verify-zos \
  --trust-root zetik-cold-root-2026-v1.pub \
  --arch x86_64 \
  --edition enterprise \
  --zos zetik-os-enterprise-1.0.0-x86_64.zos
```

Cross-edition `.zos` bundles fail closed with `EditionMismatch`.

### Staging and Boot Assessment

1. Place the verified `.zos` bundle in the appliance update inbox (via USB media or the local console workflow in `zetik-tui`).
2. Stage the update into the passive root slot using `zetik-tui` (Update screen) or `zetik-os`:

```bash
zetik-os --machine /var/lib/zetik-appliance update \
  --trust-root /usr/lib/zetik/trust-root.pub \
  --inbox /var/lib/zetik/inbox \
  --edition enterprise \
  zetik-os-enterprise-1.0.0-x86_64.zos
```

`zetik-os update` verifies the Cold Root signature and all `SHA-512` digests, writes the passive rootfs/`dm-verity`/UKI slot, snapshots SQLite before forward migrations, and arms a single-shot boot entry (`+1-0`).

3. On reboot, `zetik-os boot-assess` runs within the 5-second Boot Assessment Window to verify `zetik-edge` loopback `/healthz`, the spooler self-test, and SQLite integrity:
   - **Pass (exit `0`)**: blesses the new slot and appends `SYSTEM_UPDATE_BLESSED` to `print_ledger`.
   - **Fail or timeout (exit `2`)**: triggers immediate reboot; `systemd-boot` skips the unblessed entry, boots the previous slot, restores pre-update state, and appends `SYSTEM_UPDATE_ROLLBACK` to `print_ledger`.
4. Confirm active slot state via `zetik-tui` or `zetik-os --machine /var/lib/zetik-appliance slot-status`.
5. For HA clusters, upgrade one Edge node at a time and verify `SYSTEM_UPDATE_BLESSED` before draining the peer.

## 3. DR Snapshot Archive (`.zdr`) Export and Hardware Replacement Restore

### Initial DR Recovery Key Generation

Generate the hybrid-KEM DR Recovery Keypair once per appliance and move the exported private key strictly offline (the appliance retains only the public key):

```bash
zetik-dr --state-root /var/lib/zetik keygen --export /mnt/offline-usb/plant-line4.zdrkey
zetik-dr --state-root /var/lib/zetik verify-key --key /mnt/offline-usb/plant-line4.zdrkey
```

Unmount `/mnt/offline-usb` and store the `.zdrkey` in your offline vault.

### Exporting `.zdr` Backups

Export to a mounted local/NAS directory:

```bash
zetik-dr --state-root /var/lib/zetik backup --to /mnt/dr-backups --source-version 1.0.0
```

Or export to an S3 Object Lock bucket (secret passed via `ZETIK_DR_S3_SECRET_ACCESS_KEY`, never on argv):

```bash
export ZETIK_DR_S3_SECRET_ACCESS_KEY="<secret>"
zetik-dr --state-root /var/lib/zetik backup \
  --s3-endpoint http://s3.plant.internal:9000 \
  --s3-bucket zetik-dr-worm \
  --s3-region eu-west-1 \
  --s3-access-key-id "<access-key-id>" \
  --s3-insecure-http \
  --s3-prefix line4 \
  --s3-retain-days 365
```

Check export freshness with `zetik-dr --state-root /var/lib/zetik status`.

### Hardware Replacement Restore

1. Boot a replacement appliance image (`zetik-os-<edition>-1.0.0-<arch>.img.zst`, `.ova`, or `.qcow2`) matching the failed node's edition.
2. Attach the offline `.zdrkey` and latest `.zdr` archive and restore into `/var/lib/zetik`:

```bash
zetik-dr --state-root /var/lib/zetik restore \
  --archive /mnt/dr-backups/<latest>.zdr \
  --key /mnt/offline-usb/plant-line4.zdrkey
```

3. Remove the offline `.zdrkey` medium, reboot, and confirm `GET /healthz`, `GET /api/v1/ledger/verify`, and `zetik-edge-enterprise appliance-iq`.

## 4. `zetik-assist` Kill Switch

Remote support tunnels (`zetik-assist`) are disabled by default and opt-in per timed session.

- Check active session state:

```bash
curl -sS -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/assist/status"
```

- Immediately terminate any active remote support tunnel (Kill Switch):

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/assist/kill"
```

Operators on the factory floor can also invoke the Kill Switch directly from `zetik-tui` on `tty1` without network credentials. Killing the session tears down the outbound TLS tunnel immediately and records an audit entry in `print_ledger`.

## 5. Air-Gap Diagnostic Bundle (`.zdiag`) and Signed Configuration Patch (`.zfix`)

### Exporting a `.zdiag` Bundle

With `--zdiag-operator-recipient <id>=<hex>` (or `ZETIK_ZDIAG_OPERATOR_RECIPIENT`) configured on the Edge node, export a PII-scrubbed, hybrid-KEM encrypted diagnostic bundle:

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" \
  "$EDGE/api/v1/assist/zdiag/export" \
  -o plant-line4.zdiag
```

### Reviewing and Applying a `.zfix` Patch

Every `.zfix` patch must be signed by the Zetik Cold Root under `Domain::ColdRelease` (`--zfix-cold-root-file` or `ZETIK_ZFIX_COLD_ROOT`).

1. Preview the allowlisted declarative diff without applying changes:

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" \
  -H "Content-Type: application/octet-stream" \
  --data-binary @patch-2026-12.zfix \
  "$EDGE/api/v1/airgap/zfix/preview"
```

2. After visual sign-off on the diff, apply the patch:

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" \
  -H "Content-Type: application/octet-stream" \
  --data-binary @patch-2026-12.zfix \
  "$EDGE/api/v1/airgap/zfix/apply"
```

## 6. `print_ledger` Hash-Chain Verification

Verify local `print_ledger` cryptographic hash-chain integrity on any Edge node:

```bash
curl -sS -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/ledger/verify"
```

For Hub-connected Enterprise sites, also verify the replicated Edge ledger chain centrally from `zetik-hub`:

```bash
curl -sS -H "Authorization: $HUB_AUTH" \
  "$HUB/api/v1/ledger/edge-nodes/$EDGE_NODE_ID/verify"
```

Any hash mismatch, missing sequence number, or signature failure returns a non-valid verification report and must be escalated via `docs/ops/incident-response-compliance.md`.
