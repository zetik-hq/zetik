# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.routing import (
    RoutingError,
    resolve_printer_pool,
)


class TestRoutingCascade(unittest.TestCase):
    def test_level_1_operator_wins_over_all_lower_levels(self):
        decision = resolve_printer_pool(
            operator_pool="pool-belt-01",
            operation_pool="pool-receipt-01",
            location_pool="pool-dock-a",
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-default",
        )
        self.assertEqual(decision.pool, "pool-belt-01")
        self.assertEqual(decision.level, "operator")

    def test_level_2_operation_wins_over_location_warehouse_and_rule(self):
        decision = resolve_printer_pool(
            operator_pool=None,
            operation_pool="pool-receipt-01",
            location_pool="pool-dock-a",
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-default",
        )
        self.assertEqual(decision.pool, "pool-receipt-01")
        self.assertEqual(decision.level, "operation")

    def test_level_2_location_wins_when_no_operator_or_operation(self):
        decision = resolve_printer_pool(
            operator_pool=None,
            operation_pool=None,
            location_pool="pool-dock-a",
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-default",
        )
        self.assertEqual(decision.pool, "pool-dock-a")
        self.assertEqual(decision.level, "location")

    def test_level_3_warehouse_wins_over_rule_default(self):
        decision = resolve_printer_pool(
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-default",
        )
        self.assertEqual(decision.pool, "pool-wh-main")
        self.assertEqual(decision.level, "warehouse")

    def test_level_4_rule_default_used_as_fallback(self):
        decision = resolve_printer_pool(rule_default_pool="pool-default")
        self.assertEqual(decision.pool, "pool-default")
        self.assertEqual(decision.level, "rule_default")

    def test_raises_routing_error_when_no_pool_matches(self):
        with self.assertRaises(RoutingError):
            resolve_printer_pool()


if __name__ == "__main__":
    unittest.main()
