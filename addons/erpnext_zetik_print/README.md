# Zetik Print Connector for ERPNext (Frappe v14/v15/v16)

Open-source (`GPL-3.0-or-later`) External ERP Addon connecting ERPNext directly to Community or Pro `zetik-edge` nodes over the standard pairing (`POST /api/v1/auth/pair`), REST print dispatch (`POST /api/v1/print`, `POST /api/v1/print/batch`), and webhook contracts.

## Features

- **1-Click Pairing (`Zetik Print Settings` Single DocType):** Paste a single-use `ztk_pair_...` key and store the returned `connector`-scoped API key and HMAC-SHA256 webhook secret in encrypted Frappe `Password` fields.
- **Automatic Printing (`hooks.py` `doc_events`):** Supports `Delivery Note`, `Stock Entry`, `Purchase Receipt`, `Work Order`, `Batch`, `Serial No`, and `Item`.
- **Native Form Buttons (`doctype_js`):** Adds a **Print Label** button on all 7 core logistics and manufacturing ERPNext forms.
- **Zero-Eval Field Mapping & Deterministic Idempotency:** Pure-Python `erpnext_zetik_print.core` package with zero external runtime dependencies and offline unit tests runnable without Frappe Bench, MariaDB, or Redis.

## When an Item Prints

- Creating an `Item` prints its label.
- Saving an `Item` prints a new label only if the save changed its label data: the values that the field mappings of the `Item` rule produce. Any other save prints nothing.
- Saving a template with variants also saves each variant. Each variant whose own label data changed prints one label, so one save can print many labels.
- If an automatic print fails, ERPNext shows the error, writes it to the Error Log, and keeps the save. The next save does not try again if the label data did not change. Click **Print Label** instead.

To turn automatic `Item` labels off, add this rule to `doctype_rules_json` in **Zetik Print Settings**. If you already have an `Item` rule, add only `"enabled": false` to it. The **Print Label** button still works.

```json
{ "Item": { "enabled": false } }
```

The key of an automatic `Item` print is `erpnext:{site}:Item:{name}:on_update:v{seq}`. `{seq}` is the date and time of the save, in digits down to the microsecond: `v20261228090507000042`.

If the name of a document contains a space, a colon, or a character outside ASCII, `{name}` becomes `encoded:` and the percent-encoded name: `encoded:SKU%205` for `SKU 5`. This applies to every key, for all seven document types. Other names appear as they are.

## Printing Again

Each click on **Print Label** prints a new label, even if the document changed since the last print. ERPNext sends the logged-in user to Zetik Edge as the operator, without a reason. For the six other document types, automatic prints keep one key per document and event. For an `Item`, they keep one key per save. The same event does not print twice.

After an error:

- **Print Not Confirmed**: a label may have come out. Check the printer first, then click **Print Label** if the label is missing.
- "Not printed yet": the job is paused or still running. Do not click again. Check the job in Zetik Edge.
- An error about an RFID label voided several times in a row: the job is paused and some labels may be out. Do not click again. Handle the paused job in Zetik Edge.
- Any other error: correct the problem in the message, then click **Print Label**.

## Offline Tests

Run these from the directory that holds `pyproject.toml`:

```bash
python3 -m unittest discover -s tests -p "test_unit_*.py" -v
node --test tests_js/*.mjs
```
