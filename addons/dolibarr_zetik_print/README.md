# Zetik Print Connector for Dolibarr (`dolibarr_zetik_print`)

Open-source external Dolibarr module (`GPL-3.0-or-later`) that connects Dolibarr directly to Community or Pro Zetik Edge nodes using 1-click pairing (`POST /api/v1/auth/pair`) and deterministic REST print dispatch (`POST /api/v1/print`) with zero Enterprise licensing dependency.

## Features

- **1-click pairing:** Paste a self-describing `ztk_pair_<base64url>` pairing key from Zetik Edge (LAN or Cloud Relay) in **Setup -> Modules -> Zetik Print Connector**.
- **Verified core triggers:** Dispatches thermal label print jobs with deterministic `Idempotency-Key` headers (`dolibarr:{entity}:{event}:{object_type}:{id}:v{seq}`) on:
  - `SHIPPING_VALIDATE`
  - `ORDER_VALIDATE`
  - `PRODUCT_MODIFY`
  - `STOCK_MOVEMENT`
  - `MO_MODIFY`
- **Native UI hooks:** Adds a **Print Zetik Label** button via `addMoreActionsButtons` on shipment (`expeditioncard`), customer order (`ordercard`), product (`productcard`), and manufacturing order (`mocard`) cards.
- **Zero external PHP dependencies:** Runs on standard PHP 8.1+ / 8.3 and Dolibarr 18+ without Composer packages.

## Installation

1. Copy `addons/dolibarr_zetik_print` into your Dolibarr `htdocs/custom/dolibarr_zetik_print` directory.
2. Enable **Zetik Print Connector** (`modZetikPrint`) in **Home -> Setup -> Modules/Applications**.
3. Open the module setup page (`admin/setup.php`), paste a `ztk_pair_...` pairing key, and configure event-to-pool/template mappings.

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
