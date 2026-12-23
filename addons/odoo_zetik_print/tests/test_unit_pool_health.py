# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import os
import unittest

from addons.odoo_zetik_print.core.pool_health import derive_pool_health, has_wear_alert

FIXTURE_PATH = os.path.join(os.path.dirname(__file__), "fixtures", "edge_pools_response.json")


class TestPoolHealth(unittest.TestCase):
    """`edge_pools_response.json` is also checked against the Rust `PoolOverview` type."""

    @classmethod
    def setUpClass(cls):
        with open(FIXTURE_PATH, "r", encoding="utf-8") as fh:
            cls.live_printers = {
                overview["pool"]["id"]: overview["live_printers"] for overview in json.load(fh)
            }

    def test_pool_health_for_each_edge_response(self):
        actual = {
            pool_id: derive_pool_health(printers)
            for pool_id, printers in self.live_printers.items()
        }
        self.assertEqual(
            actual,
            {
                "pool-dock-a": "ready",
                "pool-dock-b": "degraded",
                "pool-dock-c": "offline",
                "pool-dock-d": "unknown",
            },
        )

    def test_unreadable_state_is_unknown_rather_than_offline(self):
        online = {"health": {"state": "online"}}
        for printer in ({}, {"health": None}, {"health": "online"}, {"health": {"state": "new"}}):
            with self.subTest(printer=printer):
                self.assertEqual(derive_pool_health([online, printer]), "unknown")

    def test_wear_alert_is_raised_from_amber(self):
        actual = {
            pool_id: has_wear_alert(printers) for pool_id, printers in self.live_printers.items()
        }
        self.assertEqual(
            actual,
            {
                "pool-dock-a": False,
                "pool-dock-b": True,
                "pool-dock-c": True,
                "pool-dock-d": False,
            },
        )


if __name__ == "__main__":
    unittest.main()
