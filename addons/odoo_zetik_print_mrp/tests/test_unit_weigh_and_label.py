# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from datetime import date
from decimal import Decimal
import unittest

from addons.odoo_zetik_print.core.routing import resolve_printer_pool
from addons.odoo_zetik_print_mrp.core.weigh_and_label import (
    WeightAcquisitionError,
    build_finished_goods_variables,
    compute_best_before_date,
    convert_mg_to_uom,
    format_inco_allergens,
    format_weight_g,
    format_weight_kg,
    kg_per_unit,
    parse_weight_to_mg,
    resolve_workorder_weight,
)


class TestWeighAndLabelCore(unittest.TestCase):
    def test_convert_mg_to_uom_is_exact_decimal_without_float_drift(self):
        self.assertEqual(convert_mg_to_uom(1_250_000, "kg"), Decimal("1.25"))
        self.assertEqual(convert_mg_to_uom(1_250_500, "kg"), Decimal("1.2505"))
        self.assertEqual(convert_mg_to_uom(300_000, "kg"), Decimal("0.3"))
        self.assertEqual(convert_mg_to_uom(1_250_500, "g"), Decimal("1250.5"))
        self.assertEqual(convert_mg_to_uom(1_250_500, "mg"), Decimal("1250500"))
        # Odoo Weight UoM with factor_inv relative to kg (e.g. 500 g pack -> 0.5 kg)
        self.assertEqual(
            convert_mg_to_uom(1_500_000, "pack_500g", kg_factor_inv=Decimal("0.5")),
            Decimal("3"),
        )
        # Reject non-integer mg
        with self.assertRaises(WeightAcquisitionError):
            convert_mg_to_uom(1250.5, "kg")  # type: ignore[arg-type]
        with self.assertRaises(WeightAcquisitionError):
            convert_mg_to_uom(-10, "kg")

    def test_kg_per_unit_compares_two_factors_of_the_same_unit_tree(self):
        # Odoo 19 counts from the gram: (factor of the unit, factor of the kilogram)
        self.assertEqual(kg_per_unit(1.0, 1000.0), Decimal("0.001"))
        self.assertEqual(kg_per_unit(1000.0, 1000.0), Decimal("1"))
        self.assertEqual(kg_per_unit(1_000_000.0, 1000.0), Decimal("1000"))
        self.assertEqual(kg_per_unit(500.0, 1000.0), Decimal("0.5"))
        self.assertEqual(kg_per_unit(453.592, 1000.0), Decimal("0.453592"))
        # A tree that an administrator rooted at the kilogram gives the same sizes
        self.assertEqual(kg_per_unit(0.001, 1.0), Decimal("0.001"))
        self.assertEqual(kg_per_unit(0.5, 1.0), Decimal("0.5"))

    def test_odoo_grams_are_exact_and_its_pounds_stay_within_2_ppm(self):
        self.assertEqual(
            convert_mg_to_uom(2_410_000, "g", kg_factor_inv=kg_per_unit(1.0, 1000.0)), Decimal("2410")
        )
        self.assertEqual(parse_weight_to_mg("250", "g", kg_factor_inv=kg_per_unit(1.0, 1000.0)), 250_000)
        # 10 lb are 4,535,923.7 mg. Odoo rounds the pound to 453.592 g on 19.0 and to 1/2.20462 kg before.
        for odoo_pound in (kg_per_unit(453.592, 1000.0), Decimal(str(1 / 2.20462))):
            with self.subTest(odoo_pound=odoo_pound):
                self.assertAlmostEqual(parse_weight_to_mg("10", "lb", kg_factor_inv=odoo_pound), 4_535_924, delta=9)

    def test_format_weight_kg_and_g_and_parse_weight_to_mg(self):
        self.assertEqual(format_weight_kg(1_250_000), "1.250")
        self.assertEqual(format_weight_kg(1_250_500), "1.251")
        self.assertEqual(format_weight_kg(300_000), "0.300")
        self.assertEqual(format_weight_g(1_250_000), "1250")
        self.assertEqual(format_weight_g(1_250_500), "1250.5")

        # Classic binary float traps: 1.15 kg and 0.1 + 0.2 kg
        self.assertEqual(parse_weight_to_mg("1.15", "kg"), 1_150_000)
        self.assertEqual(parse_weight_to_mg(Decimal("0.3"), "kg"), 300_000)
        self.assertEqual(parse_weight_to_mg("250.5", "g"), 250_500)
        self.assertEqual(parse_weight_to_mg(500, "mg"), 500)
        with self.assertRaises(WeightAcquisitionError):
            parse_weight_to_mg("-1.0", "kg")
        with self.assertRaises(WeightAcquisitionError):
            parse_weight_to_mg("not-a-number", "kg")

    def test_resolve_workorder_weight_cascade_scale_manual_theoretical(self):
        # 1. Stabilized edge scale reading wins
        from_scale = resolve_workorder_weight(
            scale_reading={
                "scale_id": "scale-line-1",
                "weight_mg": 2_450_000,
                "tare_mg": 250_000,
                "unit": "mg",
                "stable": True,
                "timestamp_utc": "2026-12-08T12:00:00Z",
            },
            manual_weight="1.0",
            manual_uom="kg",
            theoretical_weight_mg=500_000,
        )
        self.assertEqual(from_scale.source, "scale")
        self.assertEqual(from_scale.net_weight_mg, 2_450_000)
        self.assertEqual(from_scale.tare_weight_mg, 250_000)
        self.assertEqual(from_scale.gross_weight_mg, 2_700_000)
        self.assertTrue(from_scale.stable)
        self.assertEqual(from_scale.scale_id, "scale-line-1")

        # 2. Unstable scale falls back to manual entry when provided
        from_manual = resolve_workorder_weight(
            scale_reading={
                "scale_id": "scale-line-1",
                "weight_mg": 2_450_000,
                "tare_mg": 0,
                "unit": "mg",
                "stable": False,
            },
            manual_weight="1.750",
            manual_uom="kg",
            theoretical_weight_mg=500_000,
        )
        self.assertEqual(from_manual.source, "manual")
        self.assertEqual(from_manual.net_weight_mg, 1_750_000)
        self.assertEqual(from_manual.tare_weight_mg, 0)

        # 3. No scale and no manual falls back to Odoo theoretical weight
        from_theoretical = resolve_workorder_weight(
            scale_reading=None,
            manual_weight=None,
            theoretical_weight_mg=900_000,
        )
        self.assertEqual(from_theoretical.source, "theoretical")
        self.assertEqual(from_theoretical.net_weight_mg, 900_000)

        # 4. Unstable scale with no fallback raises WeightAcquisitionError
        with self.assertRaises(WeightAcquisitionError):
            resolve_workorder_weight(
                scale_reading={"scale_id": "s1", "weight_mg": 1000, "tare_mg": 0, "stable": False},
                manual_weight=None,
                theoretical_weight_mg=None,
            )

        # 5. Nothing configured raises WeightAcquisitionError
        with self.assertRaises(WeightAcquisitionError):
            resolve_workorder_weight(
                scale_reading=None,
                manual_weight=None,
                theoretical_weight_mg=None,
            )

    def test_best_before_date_and_inco_allergens_and_label_variables(self):
        iso_bbd, gs1_bbd = compute_best_before_date(date(2026, 12, 8), 14)
        self.assertEqual(iso_bbd, "2026-12-22")
        self.assertEqual(gs1_bbd, "261222")
        self.assertEqual(compute_best_before_date(date(2026, 12, 8), 0), ("", ""))

        allergens = format_inco_allergens("  gluten, Milk , soy, gluten , ")
        self.assertEqual(allergens, "GLUTEN, MILK, SOY")
        self.assertEqual(format_inco_allergens(["Peanuts", "milk", "PEANUTS"]), "PEANUTS, MILK")
        self.assertEqual(format_inco_allergens(""), "")

        weight = resolve_workorder_weight(
            scale_reading={
                "scale_id": "scale-line-2",
                "weight_mg": 1_250_000,
                "tare_mg": 150_000,
                "unit": "mg",
                "stable": True,
                "timestamp_utc": "2026-12-08T12:15:00Z",
            }
        )
        variables = build_finished_goods_variables(
            weight=weight,
            produced_qty=Decimal("1.250"),
            produced_uom="kg",
            lot_name="LOT-2026-0042",
            best_before_iso=iso_bbd,
            best_before_yymmdd=gs1_bbd,
            allergens=allergens,
            workcenter_code="WC-LINE-02",
            workorder_name="Weigh & Pack",
            production_name="WH/MO/00042",
        )
        self.assertEqual(variables["net_weight_mg"], "1250000")
        self.assertEqual(variables["net_weight_kg"], "1.250")
        self.assertEqual(variables["net_weight_g"], "1250")
        self.assertEqual(variables["tare_weight_mg"], "150000")
        self.assertEqual(variables["gross_weight_mg"], "1400000")
        self.assertEqual(variables["weight_source"], "scale")
        self.assertEqual(variables["scale_id"], "scale-line-2")
        self.assertEqual(variables["lot_name"], "LOT-2026-0042")
        self.assertEqual(variables["best_before_date"], "2026-12-22")
        self.assertEqual(variables["best_before_yymmdd"], "261222")
        self.assertEqual(variables["allergens"], "GLUTEN, MILK, SOY")
        self.assertEqual(variables["workcenter_code"], "WC-LINE-02")

    def test_workcenter_routing_precedence_in_four_level_cascade(self):
        # Level 1 operator beats Level 2 workcenter
        d1 = resolve_printer_pool(
            operator_pool="pool-belt-op",
            operation_pool="pool-wc-02",
            location_pool="pool-loc-prod",
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-rule",
        )
        self.assertEqual(d1.pool, "pool-belt-op")
        self.assertEqual(d1.level, "operator")

        # Level 2 workcenter beats location, warehouse, and rule default
        d2 = resolve_printer_pool(
            operator_pool=None,
            operation_pool="pool-wc-02",
            location_pool="pool-loc-prod",
            warehouse_pool="pool-wh-main",
            rule_default_pool="pool-rule",
        )
        self.assertEqual(d2.pool, "pool-wc-02")
        self.assertEqual(d2.level, "operation")

    def test_mrp_scale_fallback_searches_online_edge_node_status(self):
        from pathlib import Path

        mrp_wo_path = Path(__file__).resolve().parents[1] / "models" / "mrp_workorder.py"
        source = mrp_wo_path.read_text(encoding="utf-8")
        self.assertIn('search([("status", "=", "online")], limit=1)', source)
        self.assertNotIn('("status", "=", "connected")', source)


if __name__ == "__main__":
    unittest.main()
