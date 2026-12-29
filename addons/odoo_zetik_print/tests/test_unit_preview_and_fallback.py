# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.preview import (
    PreviewPayloadError,
    build_lan_fallback_descriptor,
    build_preview_request_payload,
    filter_introspected_fields,
    infer_gs1_ai_hint,
    is_relay_fallback_eligible,
)


class TestPreviewAndFallbackHelpers(unittest.TestCase):
    def test_infer_gs1_ai_hint_by_type_and_name(self):
        gtin_hint = infer_gs1_ai_hint({"name": "item_code", "type": "gs1_gtin14"})
        self.assertEqual(gtin_hint["ai"], "01")
        self.assertIn("GTIN", gtin_hint["label"])

        sscc_hint = infer_gs1_ai_hint({"name": "sscc18", "type": "string"})
        self.assertEqual(sscc_hint["ai"], "00")

        lot_hint = infer_gs1_ai_hint({"name": "batch_lot", "type": "string"})
        self.assertEqual(lot_hint["ai"], "10")

        exp_hint = infer_gs1_ai_hint({"name": "expiry_date", "type": "date"})
        self.assertEqual(exp_hint["ai"], "17")

        self.assertIsNone(infer_gs1_ai_hint({"name": "customer_note", "type": "string"}))

    def test_filter_introspected_fields_keeps_safe_scalars_and_many2one(self):
        raw_meta = {
            "name": {"string": "Reference", "type": "char"},
            "partner_id": {
                "string": "Customer",
                "type": "many2one",
                "relation": "res.partner",
            },
            "move_line_ids": {
                "string": "Operations",
                "type": "one2many",
                "relation": "stock.move.line",
            },
            "image_1920": {"string": "Image", "type": "binary"},
            "description_html": {"string": "HTML", "type": "html"},
            "__last_update": {"string": "Last Modified", "type": "datetime"},
            "scheduled_date": {"string": "Scheduled Date", "type": "datetime"},
        }
        filtered = filter_introspected_fields(raw_meta, allow_one2many=False)
        names = [f["name"] for f in filtered]
        self.assertEqual(names, ["partner_id", "name", "scheduled_date"])
        partner_entry = filtered[0]
        self.assertTrue(partner_entry["traversable"])
        self.assertEqual(partner_entry["relation"], "res.partner")

        with_o2m = filter_introspected_fields(raw_meta, allow_one2many=True)
        o2m_names = [f["name"] for f in with_o2m]
        self.assertIn("move_line_ids", o2m_names)
        o2m_entry = next(f for f in with_o2m if f["name"] == "move_line_ids")
        self.assertTrue(o2m_entry["is_one2many"])

    def test_build_preview_request_payload_clamps_line_and_validates_dpi(self):
        payloads = [
            {"sku": "A-01", "lot": "L1"},
            {"sku": "B-02", "lot": "L2"},
            {"sku": "C-03", "lot": "L3"},
        ]
        result = build_preview_request_payload(
            template_commit_id="commit_abc",
            label_payloads=payloads,
            line_index=99,
            dpi=300,
            validation_profile="gs1_logistics",
        )
        self.assertEqual(result["line_index"], 2)
        self.assertEqual(result["total_labels"], 3)
        self.assertEqual(result["variables"], {"sku": "C-03", "lot": "L3"})
        self.assertEqual(
            result["request"],
            {
                "template_commit_id": "commit_abc",
                "variables": {"sku": "C-03", "lot": "L3"},
                "dpi": 300,
                "validation_profile": "gs1_logistics",
            },
        )

        with self.assertRaises(PreviewPayloadError):
            build_preview_request_payload(
                template_commit_id="commit_abc",
                label_payloads=payloads,
                dpi=150,
            )

        with self.assertRaises(PreviewPayloadError):
            build_preview_request_payload(
                template_commit_id="",
                label_payloads=payloads,
                dpi=203,
            )

    def test_is_relay_fallback_eligible_checks_mode_url_and_failure_class(self):
        self.assertTrue(
            is_relay_fallback_eligible(
                "cloud_relay", "http://192.168.10.25:4175", status_code=502
            )
        )
        self.assertTrue(
            is_relay_fallback_eligible(
                "cloud_relay", "https://edge.lan:4175", is_timeout=True
            )
        )
        self.assertTrue(
            is_relay_fallback_eligible(
                "cloud_relay", "http://192.168.10.25:4175", is_transport_error=True
            )
        )
        self.assertFalse(
            is_relay_fallback_eligible(
                "lan", "http://192.168.10.25:4175", status_code=502
            )
        )
        self.assertFalse(
            is_relay_fallback_eligible(
                "cloud_relay", "http://192.168.10.25:4175", status_code=401
            )
        )
        self.assertFalse(
            is_relay_fallback_eligible("cloud_relay", "", status_code=502)
        )

    def test_build_lan_fallback_descriptor_single_and_batch(self):
        single = build_lan_fallback_descriptor(
            job_id=42,
            edge_url="http://192.168.10.25:4175/",
            pool_id="pool-pack-1",
            idempotency_key="odoo:prod:stock.picking:9:1:1",
            items=[{"variables": {"sscc": "337000000000000018"}}],
            api_key="ztk_secret_token",
            template_commit_id="commit_1",
            payload_format="ZPL2",
            height_um=148000,
            gap_um=3000,
        )
        self.assertEqual(single["url"], "http://192.168.10.25:4175/api/v1/print")
        self.assertEqual(single["headers"]["Idempotency-Key"], "odoo:prod:stock.picking:9:1:1")
        self.assertEqual(single["headers"]["Authorization"], "Bearer ztk_secret_token")
        self.assertEqual(single["body"]["pool_id"], "pool-pack-1")
        self.assertEqual(single["body"]["variables"], {"sscc": "337000000000000018"})
        self.assertEqual(single["body"]["quantity"], 1)

        batch = build_lan_fallback_descriptor(
            job_id=43,
            edge_url="http://192.168.10.25:4175",
            pool_id="pool-pack-1",
            idempotency_key="odoo:prod:stock.picking:9:1:2",
            items=[{"variables": {"sku": "A"}}, {"variables": {"sku": "B"}}],
            api_key="ztk_secret_token",
            template_commit_id="commit_1",
            payload_format="TSPL2",
        )
        self.assertEqual(batch["url"], "http://192.168.10.25:4175/api/v1/print/batch")
        self.assertEqual(len(batch["body"]["items"]), 2)
        self.assertEqual(batch["body"]["format"], "TSPL2")
        self.assertNotIn("reprint_reason", batch["body"])
        self.assertNotIn("reprint_operator", batch["body"])

    def test_lan_fallback_descriptor_of_a_reprint_keeps_its_reason_and_operator(self):
        for items in ([{"variables": {"sku": "A"}}], [{"variables": {"sku": "A"}}, {"variables": {"sku": "B"}}]):
            with self.subTest(labels=len(items)):
                descriptor = build_lan_fallback_descriptor(
                    job_id=44,
                    edge_url="http://192.168.10.25:4175",
                    pool_id="pool-pack-1",
                    idempotency_key="odoo:prod:stock.quant.package:9:reprint:1",
                    items=items,
                    api_key="ztk_secret_token",
                    reprint_reason="Damaged Label: Torn at Dock 3",
                    reprint_operator="Alice Supervisor",
                )
                self.assertEqual(descriptor["body"]["reprint_reason"], "Damaged Label: Torn at Dock 3")
                self.assertEqual(descriptor["body"]["reprint_operator"], "Alice Supervisor")


if __name__ == "__main__":
    unittest.main()
