# Incident Response and 21 CFR Part 11 / NIS2 Compliance

This runbook defines containment, credential rotation, and regulatory audit export procedures for Zetik `v1.0.0` production deployments under 21 CFR Part 11 and NIS2.

## Guiding Invariants (ADR-0005, ADR-0008, ADR-0012)

- **Zero Factory Stoppage (ADR-0008)**: Containment steps isolate compromised control-plane or integration credentials without halting active shop-floor `EdgePrint` queues unless an integrity breach directly affects printed product labels.
- **Strictly air-gapped Cold Root (ADR-0005)**: Never bring the Cold Root seed online during an incident. Rotate operational keys, Edge mTLS certificates, or API tokens online; reserve offline Cold Root ceremonies (`docs/ops/cold-root-ceremony.md`) for delegation revocation or `.zfix` issuance.
- **Zero SSH on appliances (ADR-0012)**: Perform all appliance incident actions through `zetik-tui`, authenticated Edge APIs, or `zetik-hub` PKI controls.

## 1. Operational Key Compromise Containment

### Compromised `zetik-portal` License Signer or Session Key

1. Stop `zetik-portal` to halt further `.zlic` issuance:

```bash
docker compose -f docker/compose/zetik-portal/docker-compose.yml stop zetik-portal
```

2. If `ZETIK_PORTAL_LICENSE_SIGNER_ENCRYPTED_SEED_B64` is suspected compromised, execute the emergency revocation flow in `docs/ops/cold-root-ceremony.md` (issue a new operational `Ed25519 + ML-DSA-87` key pair + delegation certificate offline, and distribute a revocation `.zfix` if needed).
3. If `ZETIK_PORTAL_SECRET_KEY_HEX` is suspected compromised, generate a new 32-byte hex key (`openssl rand -hex 32`), re-wrap the operational license signer seed, and force-rotate all `ZetikOperator` credentials and TOTP secrets:

```bash
docker compose -f docker/compose/zetik-portal/docker-compose.yml run --rm -i zetik-portal bootstrap \
  --email ops@example.com \
  --force \
  --password-stdin < /run/secrets/new_portal_admin_pw
```

`--force` atomically rotates the password and RFC 6238 TOTP secret and revokes all active sessions for that operator.

### Compromised `zetik-hub` Break-Glass Admin or Edge API Key

1. Force-rotate the break-glass `HubAdmin` password and TOTP secret (revokes all active Hub sessions immediately):

```bash
docker compose -f docker/compose/zetik-hub/docker-compose.yml run --rm -i zetik-hub bootstrap \
  --username hub-admin \
  --force \
  --password-stdin < /run/secrets/new_hub_admin_pw
```

2. Revoke or rotate compromised Edge API keys immediately on the affected Edge node:

```bash
# Revoke a compromised key permanently
curl -sS -X DELETE -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/auth/keys/$KEY_ID"

# Or rotate a legitimate key in place
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/auth/keys/$KEY_ID/rotate"
```

3. If a remote support tunnel is active during an incident, fire the Kill Switch immediately:

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/assist/kill"
```

4. If an RFID lock key is suspected leaked, follow the archive-and-rotate procedure in `docs/ops/rfid-lock-key.md` (retain archived keys so previously locked Gen2 tags remain rewritable).

## 2. ERP and PSP Secret Rotation

### ERP Connector Credentials (`zetik-edge` / `zetik-edge-enterprise`)

1. List active ERP connector profiles to identify affected profile IDs:

```bash
curl -sS -H "Authorization: $ZETIK_AUTH" "$EDGE/api/v1/erp/profiles"
```

2. Rotate the credential in the upstream ERP (Odoo, ERPNext, Dolibarr, SAP S/4HANA, or Dynamics 365) and update the Edge profile via `PUT $EDGE/api/v1/erp/profiles/$PROFILE_ID`.
3. Validate end-to-end connectivity before resuming automated print triggers:

```bash
curl -sS -X POST -H "Authorization: $ZETIK_AUTH" \
  "$EDGE/api/v1/erp/profiles/$PROFILE_ID/test-connection"
```

4. If `zetik-relay` cloud tunnel tokens are exposed, replace the affected `<node_id>=<token>` entry in `ZETIK_RELAY_NODE_TOKENS`, restart `zetik-relay`, and update `ZETIK_CLOUD_TUNNEL_TOKEN` on the corresponding Edge node.

### PSP API Key and Webhook Secret (`zetik-portal`)

1. Generate a new API key and webhook signing secret in your Payment Service Provider dashboard.
2. Update `ZETIK_PORTAL_PSP_API_KEY` and `ZETIK_PORTAL_PSP_WEBHOOK_SECRET` in your runtime `.env` file (created from `docker/compose/zetik-portal/env.example`).
3. Restart `zetik-portal` (`docker compose -f docker/compose/zetik-portal/docker-compose.yml up -d zetik-portal`) and verify `GET /healthz` returns `200` and test webhook delivery to `POST /api/v1/webhooks/psp` succeeds.
4. Revoke the superseded key in the PSP dashboard.

## 3. Edge mTLS Certificate Rotation (Hub PKI)

Rotate an Edge node's mTLS identity without interrupting local printing:

1. Revoke the compromised or expiring Edge certificate serial on `zetik-hub`:

```bash
curl -sS -X POST -H "Authorization: $HUB_AUTH" \
  -H "Content-Type: application/json" \
  -d '{"serial_hex": "<cert-serial-hex>", "reason": "key_compromise"}' \
  "$HUB/api/v1/pki/revocations"
```

2. Mint a fresh single-use enrollment token on `zetik-hub`:

```bash
curl -sS -X POST -H "Authorization: $HUB_AUTH" \
  -H "Content-Type: application/json" \
  -d '{"site_id": "<site-id>", "ttl_secs": 900}' \
  "$HUB/api/v1/pki/enrollment-tokens"
```

3. Re-enroll the Edge node into a fresh credentials bundle and restart the Hub sync daemon (`zetik-edge-enterprise enroll` connects directly over `http://` to an internal management listener or local TLS-terminating proxy):

```bash
zetik-edge-enterprise enroll \
  --hub-url "http://127.0.0.1:8080" \
  --token "<one-time-enrollment-token>" \
  --credentials /var/lib/zetik/hub-credentials.json \
  --hostname "<edge-hostname>"
```

4. Confirm `zetik-edge-enterprise` reconnects over mTLS and `GET $HUB/api/v1/ledger/edge-nodes/$EDGE_NODE_ID/verify` reports a valid chain.

## 4. Sanitary Inspection and Regulatory Audit Dossier Export (21 CFR Part 11 / NIS2)

During an FDA, ANSM, EMA, or NIS2 inspection, produce a complete, cryptographically verifiable evidence package directly from `zetik-hub` and the affected Edge appliances:

1. **Search print ledger records** by lot, GTIN, SSCC, or time window on `zetik-hub`:

```bash
curl -sS -H "Authorization: $HUB_AUTH" \
  "$HUB/api/v1/compliance/inspection/search?query=<lot-or-sscc>"
```

2. **Export the PQC-sealed PDF inspection dossier** for each audited `entry_id` (capture the `x-zetik-compliance-signature` and `x-zetik-compliance-key-id` response headers for offline verification):

```bash
curl -sS -D dossier-headers.txt \
  -H "Authorization: $HUB_AUTH" \
  "$HUB/api/v1/compliance/inspection/{entry_id}/dossier.pdf" \
  -o inspection-dossier.pdf
```

3. **Verify Edge and Hub ledger hash chains**:

```bash
curl -sS -H "Authorization: $HUB_AUTH" "$HUB/api/v1/ledger/edge-nodes/$EDGE_NODE_ID/verify"
curl -sS -H "Authorization: $HUB_AUTH" "$HUB/api/v1/audit/ledger"
curl -sS -H "Authorization: $HUB_AUTH" "$HUB/api/v1/audit/outbox"
```

4. **Run Installation Qualification (IQ) and export the CycloneDX 1.6 SBOM**:

```bash
# Central Hub IQ + SBOM
curl -sS -X POST -H "Authorization: $HUB_AUTH" "$HUB/api/v1/compliance/qualification/iq" -o hub-iq.json
curl -sS -H "Authorization: $HUB_AUTH" "$HUB/api/v1/compliance/sbom" -o zetik.cdx.json

# Shop-floor Appliance IQ (IQ-01, IQ-10, IQ-11, IQ-12)
zetik-edge-enterprise appliance-iq --dr-state-root /var/lib/zetik --json > appliance-iq.json
```

5. **Attach NIS2 / SLSA provenance evidence**: include the sealed `SHA512SUMS`, `SHA512SUMS.sig`, `zetik-cold-root-2026-v2.pub`, and `gh attestation verify` output for the deployed release version.
6. **Incident notification timeline (NIS2)**: Preserve raw logs, `print_ledger` segments, and `.zdiag` bundles before remediation; issue the 24-hour early warning and 72-hour incident notification to your national CSIRT per your organization's NIS2 procedure.
