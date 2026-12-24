# Zetik Print Connector for ERPNext (Frappe v14/v15/v16)

Open-source (`GPL-3.0-or-later`) External ERP Addon connecting ERPNext directly to Community or Pro `zetik-edge` nodes over the standard pairing (`POST /api/v1/auth/pair`), REST print dispatch (`POST /api/v1/print`, `POST /api/v1/print/batch`), and webhook contracts.

## Features

- **1-Click Pairing (`Zetik Print Settings` Single DocType):** Paste a single-use `ztk_pair_...` key and store the returned `connector`-scoped API key and HMAC-SHA256 webhook secret in encrypted Frappe `Password` fields.
- **Automatic Printing (`hooks.py` `doc_events`):** Supports `Delivery Note`, `Stock Entry`, `Purchase Receipt`, `Work Order`, `Batch`, `Serial No`, and `Item`.
- **Native Form Buttons (`doctype_js`):** Adds a **Print Label** button on all 7 core logistics and manufacturing ERPNext forms.
- **Zero-Eval Field Mapping & Deterministic Idempotency:** Pure-Python `erpnext_zetik_print.core` package with zero external runtime dependencies and offline unit tests runnable without Frappe Bench, MariaDB, or Redis.

## Offline Tests

Run these from the directory that holds `pyproject.toml`:

```bash
python3 -m unittest discover -s tests -p "test_unit_*.py" -v
node --test tests_js/*.mjs
```
