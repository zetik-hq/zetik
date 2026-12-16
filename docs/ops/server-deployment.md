# Central Server Production Deployment

This runbook covers deploying and operating `zetik-hub`, `zetik-portal`, and `zetik-relay` under `ZETIK_ENV=production` using the reference Compose stacks in `docker/compose/`.

## Production Fail-Closed Guards (`ZETIK_ENV=production`)

All central services enforce fail-closed startup validation via `crates/zetik-http-guard`. Setting `ZETIK_ENV=production` refuses startup if any security prerequisite is missing:

- **`zetik-hub`**: Rejects `ZETIK_HUB_PG_TLS_MODE=disable`, missing or weak `ZETIK_HUB_CA_MASTER_KEY` (must be 64 hex chars with >= 8 distinct byte values), missing `ZETIK_LICENSE_COLD_ROOT`, or non-loopback `ZETIK_HUB_BIND_ADDR` without `ZETIK_TRUSTED_PROXY=true`.
- **`zetik-portal`**: Rejects `ZETIK_PORTAL_PG_TLS_MODE=disable` (or `prefer` without `ZETIK_PORTAL_PG_CA_PEM`), `ZETIK_PORTAL_COOKIE_SECURE=false`, weak `ZETIK_PORTAL_SECRET_KEY_HEX`, missing `ZETIK_PORTAL_ZFIX_COLD_ROOT_HEX`, `ZETIK_PORTAL_PSP_MODE=memory`, `ZETIK_PORTAL_EMAIL_MODE=memory`, or non-loopback `ZETIK_PORTAL_BIND_ADDR` without `ZETIK_TRUSTED_PROXY=true`.
- **`zetik-relay`**: Rejects `--self-signed-dev` and any `--node-token` / `ZETIK_RELAY_NODE_TOKENS` entry shorter than 16 bytes or with < 4 distinct byte values.

All production containers run non-root (`65532:65532`), `read_only: true`, `cap_drop: [ALL]`, and `no-new-privileges:true` behind a TLS-terminating reverse proxy (`ZETIK_TRUSTED_PROXY=true`).

## 1. Provision PostgreSQL 19 TLS Certificates

Both `zetik-hub` and `zetik-portal` require PostgreSQL 19 with `TLSv1.3` enabled. Provision a CA and server certificate under `./tls/postgres/` for each stack:

```bash
mkdir -p ./tls/postgres
chmod 700 ./tls/postgres
# Place ca.crt, server.crt, and server.key (mode 0600, owned by uid 70 for postgres:19-alpine)
chmod 600 ./tls/postgres/server.key
```

The Compose stacks launch PostgreSQL with `-c ssl=on -c ssl_min_protocol_version=TLSv1.3`. Configure:
- `zetik-hub`: `ZETIK_HUB_PG_TLS_MODE=require`
- `zetik-portal`: `ZETIK_PORTAL_PG_TLS_MODE=verify-ca` and `ZETIK_PORTAL_PG_CA_PEM` set to the PEM CA bundle.

## 2. Deploy `zetik-hub` (Multi-Site Control Plane)

Reference files: `docker/compose/zetik-hub/docker-compose.yml`, `docker/compose/zetik-hub/env.example`, and `docker/compose/zetik-hub/Caddyfile`.

1. Create `.env` from `docker/compose/zetik-hub/env.example` and populate strong secrets:
   - `ZETIK_HUB_CA_MASTER_KEY`: generate with `openssl rand -hex 32`
   - `ZETIK_LICENSE_COLD_ROOT`: hex-encoded Cold Root verifying key from the offline ceremony
   - `ZETIK_HUB_PG_PASSWORD` and `ZETIK_HUB_DATABASE_URL`
   - `ZETIK_HUB_DOMAIN`
2. Configure S3 Object Lock WORM storage for 21 CFR Part 11 audit ledger archival by adding these environment variables to the `zetik-hub` service:
   - `ZETIK_HUB_S3_ENDPOINT` (HTTPS endpoint of your S3-compatible WORM bucket)
   - `ZETIK_HUB_S3_BUCKET` (bucket created with Object Lock enabled)
   - `ZETIK_HUB_S3_REGION` (default `us-east-1`)
   - `ZETIK_HUB_S3_ACCESS_KEY_ID` and `ZETIK_HUB_S3_SECRET_ACCESS_KEY`
   - `ZETIK_HUB_S3_LOCK_MODE=compliance` (recommended for 21 CFR Part 11; `governance` allowed for staging)
   - `ZETIK_HUB_S3_CA_PEM_PATH` (optional custom CA bundle path for private S3/MinIO)
3. Validate the Compose file and start PostgreSQL:

```bash
cd docker/compose/zetik-hub
docker compose --env-file .env config -q
docker compose up -d postgres
```

4. Bootstrap the initial break-glass `HubAdmin` with mandatory RFC 6238 TOTP (never pass plaintext passwords on argv; `--password` is rejected):

```bash
docker compose run --rm -i zetik-hub bootstrap \
  --username hub-admin \
  --name "Primary Hub Admin" \
  --password-stdin < /run/secrets/hub_admin_pw
```

Scan the one-time `otpauth://totp/...` URI printed on stdout into your hardware authenticator, then shred `/run/secrets/hub_admin_pw`. Re-running `bootstrap` without `--force` fails closed if the user already exists.

5. Start the full stack:

```bash
docker compose up -d
```

## 3. Deploy `zetik-portal` (Commercial & Partner Portal)

Reference files: `docker/compose/zetik-portal/docker-compose.yml`, `docker/compose/zetik-portal/env.example`, and `docker/compose/zetik-portal/Caddyfile`.

1. Create `.env` from `docker/compose/zetik-portal/env.example` and populate:
   - `ZETIK_PORTAL_SECRET_KEY_HEX` (`openssl rand -hex 32`)
   - `ZETIK_PORTAL_ZFIX_COLD_ROOT_HEX` (Cold Root verifying key hex)
   - `ZETIK_PORTAL_PG_CA_PEM` (PostgreSQL TLS CA PEM)
   - Operational license signer variables from `docs/ops/cold-root-ceremony.md`: `ZETIK_PORTAL_LICENSE_ISSUER_KEY_ID`, `ZETIK_PORTAL_LICENSE_DELEGATION_CERT_B64`, and `ZETIK_PORTAL_LICENSE_SIGNER_ENCRYPTED_SEED_B64`.
   - Optional S3 blob storage: `ZETIK_PORTAL_S3_ENDPOINT`, `ZETIK_PORTAL_S3_BUCKET`, `ZETIK_PORTAL_S3_REGION`, `ZETIK_PORTAL_S3_ACCESS_KEY_ID`, `ZETIK_PORTAL_S3_SECRET_ACCESS_KEY`, and `ZETIK_PORTAL_S3_CA_PEM` (otherwise local volume `ZETIK_PORTAL_BLOB_DIR` is used).
2. Configure PSP and EU VIES adapters:
   - PSP: `ZETIK_PORTAL_PSP_MODE=http`, `ZETIK_PORTAL_PSP_BASE_URL`, `ZETIK_PORTAL_PSP_API_KEY`, `ZETIK_PORTAL_PSP_WEBHOOK_SECRET` (optional `ZETIK_PORTAL_PSP_CA_PEM`, `ZETIK_PORTAL_PSP_TIMEOUT_SECS`). Register `https://<ZETIK_PORTAL_DOMAIN>/api/v1/webhooks/psp` in your PSP dashboard using the same HMAC webhook secret.
   - Email: `ZETIK_PORTAL_EMAIL_MODE=http`, `ZETIK_PORTAL_EMAIL_ENDPOINT`, `ZETIK_PORTAL_EMAIL_FROM`, `ZETIK_PORTAL_EMAIL_API_KEY`.
   - VIES VAT validation: `ZETIK_PORTAL_VIES_MODE=live` (default; optional `ZETIK_PORTAL_VIES_ENDPOINT`, `ZETIK_PORTAL_VIES_CA_PEM`, `ZETIK_PORTAL_VIES_TIMEOUT_SECS`).
3. Validate, start PostgreSQL, and bootstrap the initial `ZetikOperator` with mandatory RFC 6238 TOTP:

```bash
cd docker/compose/zetik-portal
docker compose --env-file .env config -q
docker compose up -d postgres
docker compose run --rm -i zetik-portal bootstrap \
  --email ops@example.com \
  --name "Primary Portal Operator" \
  --password-stdin < /run/secrets/portal_admin_pw
```

4. Start the full stack:

```bash
docker compose up -d
```

## 4. Deploy `zetik-relay` (Stateless Blind HTTPS 443 Relay)

Reference files: `docker/compose/zetik-relay/docker-compose.yml`, `docker/compose/zetik-relay/env.example`, and `docker/compose/zetik-relay/Caddyfile`.

1. Provision DER-encoded TLS 1.3 credentials (`./tls/relay/cert.der`, `./tls/relay/key.der`) and CA PEM (`./tls/relay/ca.pem`).
2. Populate `.env` from `docker/compose/zetik-relay/env.example` with `ZETIK_RELAY_DOMAIN` and comma-separated `ZETIK_RELAY_NODE_TOKENS` (`<node_id>=<token>`, each token >= 16 bytes, e.g. `openssl rand -hex 24`).
3. Validate and launch:

```bash
cd docker/compose/zetik-relay
docker compose --env-file .env config -q
docker compose up -d
```

## 5. Health Probes and Operational Monitoring

- **Liveness probes**:
  - `zetik-hub`: `GET https://<ZETIK_HUB_DOMAIN>/healthz` (internal `http://zetik-hub:8080/healthz`), HTTP `200`.
  - `zetik-portal`: `GET https://<ZETIK_PORTAL_DOMAIN>/healthz` (internal `http://zetik-portal:8095/healthz`), HTTP `200`.
  - `zetik-relay`: TCP probe on port `8443` internally (`nc -z zetik-relay 8443`) and TLS 1.3 handshake on `443` externally.
- **Operational telemetry & queue health**:
  - `zetik-hub` S3 WORM outbox backlog: `GET /api/v1/audit/outbox` (authenticated `HubAdmin` session; alert if pending rows grow monotonically or exceed retention SLA).
  - `zetik-hub` license state: `GET /api/v1/license` (alert if `state` transitions from `Valid` to `Grace`).
  - Reverse proxy metrics: enable Caddy's internal admin metrics endpoint on a loopback/private network to track HTTP `429` rate-limit responses, `5xx` error rates, and TLS certificate expiry.
  - PostgreSQL 19 metrics: monitor connection pool saturation, replication lag, and disk usage on `hub_pg_data` and `portal_pg_data`.

## 6. PostgreSQL Backup and Restore

### Encrypted Logical Backup

Run scheduled `pg_dump` snapshots and encrypt them before offsite storage. Back up `ZETIK_HUB_CA_MASTER_KEY` and `ZETIK_PORTAL_SECRET_KEY_HEX` separately in your secrets manager—without them, encrypted TOTP secrets and Hub CA material in the database cannot be decrypted.

```bash
docker compose -f docker/compose/zetik-hub/docker-compose.yml exec -T postgres \
  pg_dump -U "$ZETIK_HUB_PG_USER" -d "$ZETIK_HUB_PG_DB" --format=custom --no-owner \
  > /var/backups/zetik-hub-$(date -u +%Y%m%dT%H%M%SZ).dump
```

Repeat the same `pg_dump --format=custom --no-owner` command for `zetik-portal` using `ZETIK_PORTAL_PG_USER` and `ZETIK_PORTAL_PG_DB`.

### Point-in-Time Restore Drill

1. Stop the application container (`docker compose stop zetik-hub` or `zetik-portal`) while keeping `postgres` running.
2. Restore into a clean database with `pg_restore`:

```bash
docker compose -f docker/compose/zetik-hub/docker-compose.yml exec -T postgres \
  pg_restore -U "$ZETIK_HUB_PG_USER" -d "$ZETIK_HUB_PG_DB" --clean --if-exists --no-owner \
  < /var/backups/zetik-hub-<timestamp>.dump
```

3. Restart the application container, confirm `GET /healthz` returns `200`, and verify break-glass TOTP login plus `GET /api/v1/audit/ledger`.
