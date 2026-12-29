# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.chatter import render_reprint_badge
from addons.odoo_zetik_print.core.reprint import (
    REPRINT_REASON_LABELS,
    ReprintPermissionError,
    ReprintValidationError,
    build_reprint_dispatch_plan,
    reprint_reason_with_note,
    validate_reprint_request,
)


class TestControlledReprint(unittest.TestCase):
    def test_operator_without_supervisor_group_is_denied(self):
        with self.assertRaises(ReprintPermissionError):
            validate_reprint_request(
                is_supervisor=False,
                reason="damaged_label",
                note="Label torn during pallet wrapping",
            )

    def test_missing_or_unknown_reason_is_rejected(self):
        for bad_reason in ("", "   ", "unknown_reason"):
            with self.subTest(bad_reason=bad_reason):
                with self.assertRaises(ReprintValidationError):
                    validate_reprint_request(is_supervisor=True, reason=bad_reason)

    def test_build_reprint_plan_mints_sequential_idempotency_keys_and_preserves_variables(self):
        original_items = [{"variables": {"sscc": "306141411234567891", "lot": "LOT-42"}}]
        plan_1 = build_reprint_dispatch_plan(
            db_name="prod_db",
            res_model="stock.quant.package",
            res_id=88,
            existing_reprint_count=0,
            is_supervisor=True,
            reason="damaged_label",
            note="Corner torn on pallet dock 3",
            operator_name="Alice Supervisor",
            original_items=original_items,
        )
        self.assertEqual(plan_1.seq, 1)
        self.assertEqual(plan_1.idempotency_key, "odoo:prod_db:stock.quant.package:88:reprint:1")
        self.assertEqual(plan_1.reason, "damaged_label")
        self.assertEqual(plan_1.reason_label, REPRINT_REASON_LABELS["damaged_label"])
        self.assertEqual(plan_1.items[0]["variables"]["sscc"], "306141411234567891")
        self.assertEqual(plan_1.items[0]["variables"]["lot"], "LOT-42")
        # Original items must not be mutated
        self.assertNotIn("reprint_reason", original_items[0]["variables"])

        plan_2 = build_reprint_dispatch_plan(
            db_name="prod_db",
            res_model="stock.quant.package",
            res_id=88,
            existing_reprint_count=1,
            is_supervisor=True,
            reason="unreadable_barcode",
            note="Scanner failed grade C",
            operator_name="Alice Supervisor",
            original_items=original_items,
        )
        self.assertEqual(plan_2.seq, 2)
        self.assertEqual(plan_2.idempotency_key, "odoo:prod_db:stock.quant.package:88:reprint:2")

    def test_the_reason_sent_to_zetik_edge_carries_the_note(self):
        self.assertEqual(reprint_reason_with_note("Damaged Label", "Torn at Dock 3"), "Damaged Label: Torn at Dock 3")
        for no_note in ("", False, None):
            with self.subTest(no_note=no_note):
                self.assertEqual(reprint_reason_with_note("Damaged Label", no_note), "Damaged Label")

    def test_reprint_chatter_badge_includes_supervisor_reason_key_and_escapes_html(self):
        html = render_reprint_badge(
            job_id="job-reprint-1",
            pool_name="Dock A",
            idempotency_key="odoo:prod_db:stock.quant.package:88:reprint:1",
            operator_name="Alice <Sup>",
            reason_label="Damaged Label",
            note="Torn & smeared",
            total_labels=1,
            ledger_ref="sha512:abc123",
        )
        self.assertIn("Zetik: Controlled Reprint", html)
        self.assertIn("Alice &lt;Sup&gt;", html)
        self.assertIn("Damaged Label", html)
        self.assertIn("Torn &amp; smeared", html)
        self.assertIn("odoo:prod_db:stock.quant.package:88:reprint:1", html)
        self.assertIn("sha512:abc123", html)


if __name__ == "__main__":
    unittest.main()
