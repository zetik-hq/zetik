# Official Odoo Connector (`odoo_zetik_print`)

Official LGPL-3 Python/OWL Odoo connector targeting Odoo 17 and 18 (with adapters for v16 and v19), compatible with both Odoo Community and Odoo Enterprise.

## Core Capabilities

- **Zero Enterprise dependencies**: Depends strictly on `base`, `mail`, and `stock`, plus Python's standard library and `requests`.
- **1-click Pairing Key onboarding**: Paste a single-use `ztk_pair_...` key from `zetik-edge` to obtain a least-privilege `connector` API key and HMAC webhook secret.
- **Zero-`eval` typed field mapping**: Resolves dotted ORM field paths (`a.b.c`) exclusively through `_fields` descriptors with `record`, `per_line`, and `per_unit` granularities and declarative formatters.
- **4-level contextual Printer Pool routing**: Resolves target Printer Pools deterministically (`operator -> operation/location -> warehouse -> rule default`).
- **Non-blocking `stock.picking` printing & Chatter audit trail**: Automatically prints on validation or manual trigger / GS1 DataMatrix relabeling, posts green (printed), orange (auto-failover), or red (failed + Zetik Station link, with Retry or what to do when Zetik Edge already has the job) badges into Chatter.

## Running Pure-Python Unit Tests

```bash
python3 -m unittest discover -s addons/odoo_zetik_print/tests -p "test_unit_*.py" -v
```
