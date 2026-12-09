# RFID lock key

Templates that set `rfid.lock_epc: true` (IR 1.1) lock the EPC bank of every
tag they encode. Each tag gets its own Gen2 access password. The edge derives
it from a local secret, the RFID lock key. This page covers where that key
lives, how to back it up, and how to rotate it.

## What the edge writes to a locked tag

After the EPC write, the ZPL stream carries:

```
^RFW,H,P^FD<access>,00000000^FS
^RLM,L,L,L,U^FS
```

- `<access>` is the per-tag access password, 8 hex digits.
- The kill password is always `00000000`. Gen2 tags refuse to be killed with a
  zero kill password, so no locked tag can be killed in the field.
- `^RLM,L,L,L,U` locks the kill password, the access password and the EPC bank.
  The user bank stays open.

The access password is computed as follows:

```
HMAC-SHA256(lock key, "zetik/rfid-access/v1" || 0x00 || EPC bytes)
```

The edge keeps the first 32-bit big-endian word that is not zero. The same EPC
and key always give the same password. Two different EPCs give different
passwords, so one leaked password unlocks one tag only.

## Where the key lives

- The default path is `<db>.rfid-lock.key`, next to the edge database and the
  ledger signing key (`<db>.key`).
- Override it with `zetik-edge serve --rfid-lock-key <PATH>`.
- On first start the edge creates the file. It holds 32 random bytes and has
  mode `0600`. Later starts reuse it. The edge refuses to start if the file is
  not exactly 32 bytes long.

The key never leaves the edge:

- It is not stored in the database.
- It is not sent to Zetik Cloud or through the tunnel.
- It never appears in API responses or logs. Its `Debug` output is
  `RfidLockSecret([REDACTED])`.
- Derived access passwords are not logged either. They appear only in the
  ZPL stream sent to the printer.

An edge started without a lock key, for example an embedded `EdgeServer` with
no `rfid_lock_secret`, returns `409 Conflict` for any `lock_epc` template.
It prints nothing: a locked tag whose password cannot be derived again could
never be rewritten.

## Backup

Back up the lock key with the database, as one unit:

- `zetik-edge.db`
- `zetik-edge.db.key`
- `zetik-edge.db.rfid-lock.key`

If you lose the lock key, nobody can rewrite or unlock the tags it locked,
not even Zetik. You can still read them, because the EPC bank stays readable.
Store the backup encrypted, with the same access rules as the ledger signing
key.

To restore an edge, put the three files back before the first start. If the
lock key file is missing at startup, the edge creates a new random key. Tags
locked under the old key are then out of reach until you restore it.

## Rotation

Rotate the key when you suspect it has leaked, or under a fixed schedule set by
your security policy.

1. Stop the edge.
2. Move the current key file to an archive, for example
   `zetik-edge.db.rfid-lock.key.2026-12-09`. Record the dates it was in service.
3. Start the edge. It creates a new key.

Rotation applies only to tags encoded after it. Tags already in the field keep
the password derived from the old key. A tag does not record which key locked
it. To rewrite an older tag, look up its print date in the ledger, find the key
that was in service on that date, and derive the password with that key.
Keep every archived key for as long as the tags it locked can come back.

## Rewriting a locked tag

Deriving the password for a single tag is an edge-side operation. It takes the
tag's EPC as read from the tag, and the lock key in service when the tag was
encoded. Run it on the edge host only, and never paste the key or a derived
password into tickets, chat, or logs.
