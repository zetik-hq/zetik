# Zetik Print Connector for Dolibarr (`dolibarr_zetik_print`)

Open-source external Dolibarr module (`GPL-3.0-or-later`) that pairs Dolibarr with Community or Pro Zetik Edge nodes (`POST /api/v1/auth/pair`). It prints labels from Dolibarr documents and needs no Enterprise license.

## Features

- **Print Zetik Label button:** Prints one label from a shipment, customer order, product, or manufacturing order card. Shipments, customer orders, and manufacturing orders need to be validated first. The button shows only to users who may create or edit the document, and only when a printer pool is set. Each click is a new print, recorded under the user's Dolibarr login.
- **Automatic printing:** An event mapping with `"enabled": true` prints when the event happens. If the print fails, Dolibarr still saves the document and shows a warning. Print the label again with the button.
- **1-click pairing:** Paste a self-describing `ztk_pair_<base64url>` pairing key from Zetik Edge (LAN or Cloud Relay) in **Setup -> Modules -> Zetik Print Connector**.
- **Settings and connection test:** The setup page saves the default pool, format, and event mappings. **Test Zetik Edge Connection** checks that the paired node answers.
- **No external PHP dependencies:** Runs on standard PHP 8.1+ / 8.3 and Dolibarr 18+ without Composer packages.

## Events

| Event | Prints when |
| --- | --- |
| `SHIPPING_VALIDATE` | A shipment is validated |
| `ORDER_VALIDATE` | A customer order is validated |
| `PRODUCT_MODIFY` | A product is modified |
| `STOCK_MOVEMENT` | Stock moves |
| `MO_MODIFY` | A manufacturing order is modified, not when it is validated |

An event mapping can set `pool_id`, `template_commit_id`, `quantity`, and `field_map`. The button uses the same mapping even when `enabled` is `false`, and falls back to the default pool.

## Installation

1. Build `module_zetikprint-<version>.zip` with `python3 scripts/package-dolibarr-addon.py --output dist/dolibarr`, or download it from a release.
2. In **Home -> Setup -> Modules/Applications**, open **Deploy/install external app/module** and send the ZIP. Dolibarr needs write access to `htdocs/custom`. Without it, extract the ZIP there yourself. The module must end up in `htdocs/custom/zetikprint`: Dolibarr loads its button and triggers from that name only, so a copy of the source directory must be renamed.
3. Enable **Zetik Print Connector** (`modZetikPrint`).
4. Open the module setup page (`admin/setup.php`), paste a `ztk_pair_...` pairing key, save the default pool and format, and click **Test Zetik Edge Connection**.
5. Add an event mapping with the `template_commit_id` of your label template. Without a template, the Edge prints the raw field values.

## Upgrade from version 1.0.0

Version 1.0.0 was installed in `htdocs/custom/dolibarr_zetik_print`. The setup page shows a warning while that directory exists.

1. Disable **Zetik Print Connector**. The pairing, the default pool, and the event rules stay in the Dolibarr database. Dolibarr deletes the connection mode, the default format, and the TLS verification setting.
2. Delete `htdocs/custom/dolibarr_zetik_print`.
3. Install the new version as described above and enable the module.
4. Open the setup page and check these three settings. They are back to `lan`, `ZPL2`, and verification on.

## Test on a real Dolibarr

This test starts Dolibarr 18 and 20 with Docker, installs the ZIP, and checks the printed labels for the button and for each event. It needs Docker and a Rust toolchain, or a built Edge binary in `ZETIK_EDGE_BIN`:

```bash
bash scripts/test-dolibarr-e2e.sh
```

## Offline Verification

Syntax-check every PHP file and run the zero-dependency offline unit test suite (requires no Dolibarr database or Apache server):

```bash
bash scripts/test-dolibarr-addon.sh
```

Or directly with PHP 8.3:

```bash
find addons/dolibarr_zetik_print -name '*.php' -exec php -l {} +
php addons/dolibarr_zetik_print/tests/run_tests.php
```

## License

Licensed under `GPL-3.0-or-later`. See [LICENSE](LICENSE).
