# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
from pathlib import Path
import unittest
import xml.etree.ElementTree as ET

from addons.odoo_zetik_print_delivery.core.dual_output import (
    orchestrate_dual_output,
    rule_matches_carrier,
)

BRIDGE_ROOT = Path(__file__).resolve().parent.parent


class TestDeliveryDualOutput(unittest.TestCase):
    def test_carrier_filter_matches_all_when_empty_or_specific_carrier_id(self):
        self.assertTrue(rule_matches_carrier(rule_carrier_ids=[], picking_carrier_id=None))
        self.assertTrue(rule_matches_carrier(rule_carrier_ids=[], picking_carrier_id=7))
        self.assertTrue(rule_matches_carrier(rule_carrier_ids=[5, 7], picking_carrier_id=7))
        self.assertFalse(rule_matches_carrier(rule_carrier_ids=[5, 7], picking_carrier_id=9))
        self.assertFalse(rule_matches_carrier(rule_carrier_ids=[5, 7], picking_carrier_id=None))

    def test_orchestrate_dual_output_runs_thermal_and_a4_in_parallel(self):
        calls = []

        def dispatch_thermal():
            calls.append("thermal")
            return {"job_id": "job-thermal-1", "status": "completed"}

        def trigger_a4():
            calls.append("a4")
            return {
                "type": "ir.actions.report",
                "report_name": "stock.report_deliveryslip",
                "report_type": "qweb-pdf",
            }

        result = orchestrate_dual_output(
            dispatch_thermal_fn=dispatch_thermal,
            trigger_a4_report_fn=trigger_a4,
        )
        self.assertEqual(calls, ["thermal", "a4"])
        self.assertTrue(result.thermal_triggered)
        self.assertTrue(result.a4_triggered)
        self.assertEqual(result.thermal_result["job_id"], "job-thermal-1")
        self.assertEqual(result.a4_action["report_name"], "stock.report_deliveryslip")
        self.assertEqual(result.errors, [])

    def test_orchestrate_dual_output_isolates_thermal_failure_from_a4_slip(self):
        def failing_thermal():
            raise RuntimeError("Edge printer pool offline")

        def trigger_a4():
            return {"type": "ir.actions.report", "report_name": "stock.report_deliveryslip"}

        result = orchestrate_dual_output(
            dispatch_thermal_fn=failing_thermal,
            trigger_a4_report_fn=trigger_a4,
        )
        self.assertFalse(result.thermal_triggered)
        self.assertTrue(result.a4_triggered)
        self.assertIsNotNone(result.a4_action)
        self.assertEqual(len(result.errors), 1)
        self.assertIn("Edge printer pool offline", result.errors[0])

    def test_orchestrate_dual_output_skips_a4_when_not_configured(self):
        result = orchestrate_dual_output(
            dispatch_thermal_fn=lambda: {"job_id": "job-2"},
            trigger_a4_report_fn=None,
        )
        self.assertTrue(result.thermal_triggered)
        self.assertFalse(result.a4_triggered)
        self.assertIsNone(result.a4_action)
        self.assertEqual(result.errors, [])


class TestDeliveryBridgeManifestAndXml(unittest.TestCase):
    def test_manifest_is_lgpl3_and_auto_installs_with_carrier_shipping(self):
        manifest_path = BRIDGE_ROOT / "__manifest__.py"
        self.assertTrue(manifest_path.is_file(), "__manifest__.py must exist")
        manifest = ast.literal_eval(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(manifest["license"], "LGPL-3")
        self.assertEqual(set(manifest["depends"]), {"odoo_zetik_print", "stock_delivery"})
        self.assertTrue(manifest.get("auto_install") is True)
        self.assertTrue(manifest.get("installable") is True)
        for rel_path in manifest.get("data", []):
            self.assertTrue((BRIDGE_ROOT / rel_path).is_file(), f"Missing data file: {rel_path}")

    def test_all_xml_files_are_well_formed(self):
        xml_files = sorted(BRIDGE_ROOT.rglob("*.xml"))
        self.assertGreaterEqual(len(xml_files), 1)
        for xml_file in xml_files:
            tree = ET.parse(xml_file)
            self.assertEqual(tree.getroot().tag, "odoo")


if __name__ == "__main__":
    unittest.main()
