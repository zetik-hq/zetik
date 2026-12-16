# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

from datetime import date
from pathlib import Path
import sys
import unittest

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))


class TestMappingEngine(unittest.TestCase):
    def test_all_seven_core_doctypes_have_default_mappings(self):
        from erpnext_zetik_print.core.mapping import (
            SUPPORTED_DOCTYPES,
            extract_document_payloads,
        )

        self.assertEqual(
            set(SUPPORTED_DOCTYPES),
            {
                "Delivery Note",
                "Stock Entry",
                "Purchase Receipt",
                "Work Order",
                "Batch",
                "Serial No",
                "Item",
            },
        )

        dn_payloads = extract_document_payloads(
            "Delivery Note",
            {
                "name": "MAT-DN-2026-0001",
                "customer": "Acme Industrial",
                "posting_date": date(2026, 12, 14),
                "items": [
                    {
                        "item_code": "SKU-100",
                        "item_name": "Valve Assembly",
                        "qty": 3,
                        "batch_no": "B-2026-01",
                        "serial_no": "SN-001",
                        "warehouse": "Finished Goods - AC",
                    },
                    {
                        "item_code": "SKU-200",
                        "item_name": "Gasket Kit",
                        "qty": 5,
                        "batch_no": "B-2026-02",
                        "serial_no": "",
                        "warehouse": "Finished Goods - AC",
                    },
                ],
            },
        )
        self.assertEqual(len(dn_payloads), 2)
        self.assertEqual(dn_payloads[0]["document_name"], "MAT-DN-2026-0001")
        self.assertEqual(dn_payloads[0]["customer"], "Acme Industrial")
        self.assertEqual(dn_payloads[0]["posting_date"], "261214")
        self.assertEqual(dn_payloads[0]["item_code"], "SKU-100")
        self.assertEqual(dn_payloads[0]["qty"], "3")
        self.assertEqual(dn_payloads[1]["item_code"], "SKU-200")

        batch_payloads = extract_document_payloads(
            "Batch",
            {
                "name": "LOT-2026-099",
                "item": "SKU-100",
                "item_name": "Valve Assembly",
                "manufacturing_date": "2026-12-01",
                "expiry_date": "2027-12-01",
                "batch_qty": 12.5,
            },
        )
        self.assertEqual(len(batch_payloads), 1)
        self.assertEqual(batch_payloads[0]["batch_id"], "LOT-2026-099")
        self.assertEqual(batch_payloads[0]["expiry_date"], "271201")
        self.assertEqual(batch_payloads[0]["batch_qty"], "12.50")

        item_payloads = extract_document_payloads(
            "Item",
            {
                "name": "SKU-100",
                "item_code": "SKU-100",
                "item_name": "Valve Assembly",
                "item_group": "Sub Assemblies",
                "stock_uom": "Nos",
                "barcodes": [{"barcode": "0123456789012"}],
            },
        )
        self.assertEqual(item_payloads[0]["barcode"], "0123456789012")

    def test_per_unit_expansion_and_safety_cap(self):
        from erpnext_zetik_print.core.mapping import (
            FieldMappingSpec,
            MappingPathError,
            evaluate_mapping_rule,
        )

        doc = {
            "name": "MAT-STE-2026-0002",
            "items": [{"item_code": "sku-a", "qty": 3}],
        }
        mappings = [
            FieldMappingSpec(variable_name="sku", field_path="item_code", formatter="upper", prefix="P-"),
            FieldMappingSpec(variable_name="doc", field_path="name"),
        ]
        expanded = evaluate_mapping_rule(
            doc,
            mappings,
            granularity="per_unit",
            line_field="items",
            qty_field="qty",
            max_labels=10,
        )
        self.assertEqual(len(expanded), 3)
        self.assertEqual(expanded[0], {"sku": "P-SKU-A", "doc": "MAT-STE-2026-0002"})

        with self.assertRaises(MappingPathError):
            evaluate_mapping_rule(
                {"items": [{"item_code": "x", "qty": 11}]},
                mappings,
                granularity="per_unit",
                line_field="items",
                qty_field="qty",
                max_labels=10,
            )

    def test_rejects_unsafe_field_paths(self):
        from erpnext_zetik_print.core.mapping import MappingPathError, resolve_field_path

        for bad_path in ("__class__.__mro__", "items.eval()", "BadName", "a..b", ""):
            with self.subTest(bad_path=bad_path):
                with self.assertRaises(MappingPathError):
                    resolve_field_path({"name": "X"}, bad_path)


if __name__ == "__main__":
    unittest.main()
