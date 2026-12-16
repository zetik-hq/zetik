# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.idempotency import (
    build_initial_idempotency_key,
    build_reprint_idempotency_key,
)


class TestIdempotencyKeys(unittest.TestCase):
    def test_initial_key_matches_spec_format(self):
        key = build_initial_idempotency_key(
            db_name="prod_db",
            model="stock.picking",
            record_id=42,
            rule_id=7,
            seq=1,
        )
        self.assertEqual(key, "odoo:prod_db:stock.picking:42:rule:7:v1")

    def test_reprint_key_matches_spec_format(self):
        key = build_reprint_idempotency_key(
            db_name="prod_db",
            model="stock.picking",
            record_id=42,
            seq=2,
        )
        self.assertEqual(key, "odoo:prod_db:stock.picking:42:reprint:2")

    def test_rejects_empty_segments_or_non_positive_ids(self):
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("", "stock.picking", 1, 1, 1)
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("db", "  ", 1, 1, 1)
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("db", "stock.picking", 0, 1, 1)
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("db", "stock.picking", 1, 0, 1)
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("db", "stock.picking", 1, 1, 0)
        with self.assertRaises(ValueError):
            build_reprint_idempotency_key("db", "stock.picking", 1, 0)

    def test_rejects_colon_in_db_or_model_to_prevent_key_ambiguity(self):
        with self.assertRaises(ValueError):
            build_initial_idempotency_key("db:evil", "stock.picking", 1, 1, 1)
        with self.assertRaises(ValueError):
            build_reprint_idempotency_key("db", "stock:picking", 1, 1)


if __name__ == "__main__":
    unittest.main()
