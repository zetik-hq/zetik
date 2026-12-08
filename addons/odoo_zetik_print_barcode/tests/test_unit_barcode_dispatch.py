# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print_barcode.core.barcode_dispatch import (
    build_barcode_dispatch_result,
    resolve_barcode_scan_context,
)


class TestBarcodeDispatchCore(unittest.TestCase):
    def test_resolve_barcode_scan_context_extracts_clean_extra_variables(self):
        ctx = resolve_barcode_scan_context(
            picking_name="WH/OUT/00123",
            line_id=55,
            package_name="337000000000000018",
            lot_name="LOT-2026-9",
            product_code="SKU-100",
            scanned_barcode="  010376012345678910LOT-2026-9  ",
        )
        self.assertEqual(ctx["dispatch_channel"], "stock_barcode")
        self.assertEqual(ctx["picking_name"], "WH/OUT/00123")
        self.assertEqual(ctx["active_line_id"], "55")
        self.assertEqual(ctx["package_name"], "337000000000000018")
        self.assertEqual(ctx["lot_name"], "LOT-2026-9")
        self.assertEqual(ctx["product_code"], "SKU-100")
        self.assertEqual(ctx["scanned_barcode"], "010376012345678910LOT-2026-9")

        minimal = resolve_barcode_scan_context(picking_name="WH/IN/00001")
        self.assertEqual(minimal["dispatch_channel"], "stock_barcode")
        self.assertEqual(minimal["picking_name"], "WH/IN/00001")
        self.assertNotIn("active_line_id", minimal)

    def test_build_barcode_dispatch_result_belt_printer_vs_zone_pool(self):
        belt = build_barcode_dispatch_result(
            ok=True,
            job_id=101,
            status="completed",
            pool_name="Belt Zebra ZQ630",
            routing_level="operator",
            total_labels=2,
            has_failover=False,
        )
        self.assertTrue(belt["ok"])
        self.assertEqual(belt["severity"], "success")
        self.assertTrue(belt["is_belt_printer"])
        self.assertIn("Belt Zebra ZQ630", belt["message"])
        self.assertIn("belt printer", belt["message"].lower())
        self.assertFalse(belt["can_retry"])

        zone = build_barcode_dispatch_result(
            ok=True,
            job_id=102,
            status="completed",
            pool_name="Dock B Pool",
            routing_level="location",
            total_labels=1,
            has_failover=False,
        )
        self.assertTrue(zone["ok"])
        self.assertEqual(zone["severity"], "success")
        self.assertFalse(zone["is_belt_printer"])
        self.assertIn("Dock B Pool", zone["message"])

    def test_build_barcode_dispatch_result_failover_and_non_blocking_error(self):
        failover = build_barcode_dispatch_result(
            ok=True,
            job_id=103,
            status="completed",
            pool_name="Dock A Pool",
            routing_level="operation",
            total_labels=3,
            has_failover=True,
            failovers=[{"from_printer_id": "z1", "to_printer_id": "z2", "reason": "ribbon out"}],
        )
        self.assertTrue(failover["ok"])
        self.assertEqual(failover["severity"], "warning")
        self.assertIn("z1", failover["message"])
        self.assertIn("z2", failover["message"])
        self.assertIn("ribbon out", failover["message"])

        failed = build_barcode_dispatch_result(
            ok=False,
            job_id=104,
            status="failed",
            pool_name="Dock A Pool",
            routing_level="operation",
            total_labels=0,
            error_message="Cloud relay 502",
            lan_fallback_eligible=True,
        )
        self.assertFalse(failed["ok"])
        self.assertEqual(failed["severity"], "danger")
        self.assertTrue(failed["can_retry"])
        self.assertEqual(failed["retry_job_id"], 104)
        self.assertTrue(failed["lan_fallback_eligible"])
        self.assertIn("Cloud relay 502", failed["message"])


if __name__ == "__main__":
    unittest.main()
