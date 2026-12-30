# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from datetime import date, datetime
from types import MappingProxyType
import unittest

from addons.odoo_zetik_print.core.mapping_engine import (
    DictRecord,
    FieldDescriptor,
    FieldMappingSpec,
    MappingPathError,
    check_rule_paths,
    evaluate_mapping_rule,
    format_value,
    resolve_field_path,
)


def _sample_picking() -> DictRecord:
    partner = DictRecord(
        model="res.partner",
        fields={
            "name": FieldDescriptor("char"),
            "ref": FieldDescriptor("char"),
        },
        values={"name": "Acme Logistics", "ref": "CUST-009"},
    )
    loc_dest = DictRecord(
        model="stock.location",
        fields={"complete_name": FieldDescriptor("char")},
        values={"complete_name": "WH/Stock/Aisle-01"},
    )
    prod_a = DictRecord(
        model="product.product",
        fields={
            "default_code": FieldDescriptor("char"),
            "name": FieldDescriptor("char"),
            "barcode": FieldDescriptor("char"),
        },
        values={
            "default_code": "SKU-ALPHA",
            "name": "Organic Flour 25kg",
            "barcode": "03760012345678",
        },
    )
    prod_b = DictRecord(
        model="product.product",
        fields={
            "default_code": FieldDescriptor("char"),
            "name": FieldDescriptor("char"),
            "barcode": FieldDescriptor("char"),
        },
        values={
            "default_code": "SKU-BETA",
            "name": "Sea Salt 10kg",
            "barcode": "",
        },
    )
    lot_a = DictRecord(
        model="stock.lot",
        fields={
            "name": FieldDescriptor("char"),
            "expiration_date": FieldDescriptor("datetime"),
        },
        values={
            "name": "LOT-2026-001",
            "expiration_date": datetime(2027, 6, 15, 10, 30, 0),
        },
    )
    line_1 = DictRecord(
        model="stock.move.line",
        fields={
            "product_id": FieldDescriptor("many2one", comodel_name="product.product"),
            "lot_id": FieldDescriptor("many2one", comodel_name="stock.lot"),
            "location_dest_id": FieldDescriptor("many2one", comodel_name="stock.location"),
            "quantity": FieldDescriptor("float"),
        },
        values={
            "product_id": prod_a,
            "lot_id": lot_a,
            "location_dest_id": loc_dest,
            "quantity": 2.0,
        },
    )
    line_2 = DictRecord(
        model="stock.move.line",
        fields={
            "product_id": FieldDescriptor("many2one", comodel_name="product.product"),
            "lot_id": FieldDescriptor("many2one", comodel_name="stock.lot"),
            "location_dest_id": FieldDescriptor("many2one", comodel_name="stock.location"),
            "quantity": FieldDescriptor("float"),
        },
        values={
            "product_id": prod_b,
            "lot_id": None,
            "location_dest_id": loc_dest,
            "quantity": 1.0,
        },
    )
    return DictRecord(
        model="stock.picking",
        fields={
            "name": FieldDescriptor("char"),
            "date_done": FieldDescriptor("date"),
            "partner_id": FieldDescriptor("many2one", comodel_name="res.partner"),
            "move_line_ids": FieldDescriptor("one2many", comodel_name="stock.move.line"),
            "weight": FieldDescriptor("float"),
        },
        values={
            "name": "WH/IN/00042",
            "date_done": date(2026, 12, 8),
            "partner_id": partner,
            "move_line_ids": [line_1, line_2],
            "weight": 12.5,
        },
    )


class _Recordset:
    """Records of one model, as Odoo gives them: only a set of one record has field values."""

    def __init__(self, model, fields, rows):
        self._name = model
        self._fields = fields
        self._rows = rows

    def __len__(self):
        return len(self._rows)

    def __iter__(self):
        return (_Recordset(self._name, self._fields, [row]) for row in self._rows)

    def __getitem__(self, field_name):
        if len(self._rows) != 1:
            raise ValueError(f"Expected singleton: {self._name}")
        return self._rows[0][field_name]


def _picking_with_recordset_lines():
    moves = _Recordset(
        "stock.move",
        {
            "display_name": FieldDescriptor("char"),
            "product": FieldDescriptor("char"),
            "quantity": FieldDescriptor("float"),
        },
        [
            {"display_name": "Move 1", "product": "Flour", "quantity": 2.0},
            {"display_name": "Move 2", "product": "Salt", "quantity": 1.0},
        ],
    )
    return _Recordset(
        "stock.picking",
        {"name": FieldDescriptor("char"), "move_ids": FieldDescriptor("one2many", comodel_name="stock.move")},
        [{"name": "WH/OUT/1", "move_ids": moves}],
    )


class TestMappingEngine(unittest.TestCase):
    def test_resolves_typed_dotted_path_and_formatters(self):
        picking = _sample_picking()
        self.assertEqual(resolve_field_path(picking, "partner_id.name"), "Acme Logistics")
        self.assertEqual(resolve_field_path(picking, "date_done"), date(2026, 12, 8))

        mappings = [
            FieldMappingSpec("picking_ref", "name", formatter="upper"),
            FieldMappingSpec("partner_code", "partner_id.ref", prefix="P-", suffix="-EU"),
            FieldMappingSpec("receipt_date", "date_done", formatter="date_yymmdd"),
            FieldMappingSpec("gross_weight", "weight", formatter="decimal_2"),
            FieldMappingSpec("missing_field", "partner_id.name", static_fallback="N/A"),
        ]
        payloads = evaluate_mapping_rule(picking, mappings, granularity="record")
        self.assertEqual(len(payloads), 1)
        self.assertEqual(
            payloads[0],
            {
                "picking_ref": "WH/IN/00042",
                "partner_code": "P-CUST-009-EU",
                "receipt_date": "261208",
                "gross_weight": "12.50",
                "missing_field": "Acme Logistics",
            },
        )

    def test_per_line_granularity_emits_one_payload_per_move_line_with_fallback(self):
        picking = _sample_picking()
        mappings = [
            FieldMappingSpec("picking", "name"),
            FieldMappingSpec("sku", "product_id.default_code"),
            FieldMappingSpec("gtin", "product_id.barcode", static_fallback="00000000000000"),
            FieldMappingSpec("lot", "lot_id.name", static_fallback="NO-LOT"),
            FieldMappingSpec("exp", "lot_id.expiration_date", formatter="date_yymmdd", static_fallback=""),
            FieldMappingSpec("dest", "location_dest_id.complete_name"),
        ]
        payloads = evaluate_mapping_rule(
            picking,
            mappings,
            granularity="per_line",
            line_field="move_line_ids",
        )
        self.assertEqual(len(payloads), 2)
        self.assertEqual(payloads[0]["picking"], "WH/IN/00042")
        self.assertEqual(payloads[0]["sku"], "SKU-ALPHA")
        self.assertEqual(payloads[0]["lot"], "LOT-2026-001")
        self.assertEqual(payloads[0]["exp"], "270615")
        self.assertEqual(payloads[1]["sku"], "SKU-BETA")
        self.assertEqual(payloads[1]["gtin"], "00000000000000")
        self.assertEqual(payloads[1]["lot"], "NO-LOT")

    def test_per_unit_granularity_expands_by_line_quantity(self):
        picking = _sample_picking()
        mappings = [
            FieldMappingSpec("sku", "product_id.default_code"),
        ]
        payloads = evaluate_mapping_rule(
            picking,
            mappings,
            granularity="per_unit",
            line_field="move_line_ids",
            qty_field="quantity",
        )
        # line_1 has qty 2, line_2 has qty 1 => 3 labels total
        self.assertEqual(len(payloads), 3)
        self.assertEqual([p["sku"] for p in payloads], ["SKU-ALPHA", "SKU-ALPHA", "SKU-BETA"])

    def test_reads_the_lines_that_odoo_gives_as_one_recordset(self):
        mappings = [FieldMappingSpec("item", "product"), FieldMappingSpec("picking", "name")]
        for granularity, items in (("per_line", ["Flour", "Salt"]), ("per_unit", ["Flour", "Flour", "Salt"])):
            with self.subTest(granularity=granularity):
                payloads = evaluate_mapping_rule(
                    _picking_with_recordset_lines(), mappings, granularity=granularity, line_field="move_ids"
                )
                self.assertEqual(payloads, [{"item": item, "picking": "WH/OUT/1"} for item in items])

    def test_a_path_that_ends_on_several_records_is_a_mapping_error(self):
        with self.assertRaisesRegex(MappingPathError, r"`move_ids` gives 2 `stock.move` records"):
            resolve_field_path(_picking_with_recordset_lines(), "move_ids")

    def test_a_value_that_is_not_a_number_is_a_mapping_error(self):
        for value in ("LOT-A", "nan", "inf"):
            with self.subTest(value=value), self.assertRaisesRegex(MappingPathError, value):
                format_value(value, "int")
        number = FieldMappingSpec("case_count", "partner_id.name", formatter="int")
        with self.assertRaisesRegex(MappingPathError, r"'Acme Logistics' as a number \(path `partner_id.name`\)"):
            evaluate_mapping_rule(_sample_picking(), [number])
        with self.assertRaisesRegex(MappingPathError, "Organic Flour 25kg"):
            evaluate_mapping_rule(
                _sample_picking(),
                [],
                granularity="per_unit",
                line_field="move_line_ids",
                qty_field="product_id.name",
            )

    def test_rejects_dunder_private_and_unknown_paths_without_eval(self):
        picking = _sample_picking()
        with self.assertRaises(MappingPathError):
            resolve_field_path(picking, "__class__.__name__")
        with self.assertRaises(MappingPathError):
            resolve_field_path(picking, "_private_attr")
        with self.assertRaises(MappingPathError):
            resolve_field_path(picking, "nonexistent_field")
        with self.assertRaises(MappingPathError):
            resolve_field_path(picking, "name.subattr")

    def test_reads_a_record_whose_fields_map_is_read_only(self):
        """Odoo 19 exposes `_fields` as a mapping proxy instead of a dict."""
        picking = _sample_picking()
        picking._fields = MappingProxyType(picking._fields)
        payloads = evaluate_mapping_rule(
            picking, [FieldMappingSpec("customer", "partner_id.name")], granularity="record"
        )
        self.assertEqual(payloads, [{"customer": "Acme Logistics"}])

    def test_static_only_mapping_with_empty_path(self):
        picking = _sample_picking()
        mappings = [
            FieldMappingSpec("site", "", static_fallback="SITE-01"),
        ]
        payloads = evaluate_mapping_rule(picking, mappings, granularity="record")
        self.assertEqual(payloads, [{"site": "SITE-01"}])


_MODELS = {
    "stock.picking": {
        "name": FieldDescriptor("char"),
        "partner_id": FieldDescriptor("many2one", comodel_name="res.partner"),
        "move_line_ids": FieldDescriptor("one2many", comodel_name="stock.move.line"),
    },
    "stock.move.line": {
        "product_id": FieldDescriptor("many2one", comodel_name="product.product"),
        "quantity": FieldDescriptor("float"),
    },
    "res.partner": {"name": FieldDescriptor("char")},
    "product.product": {"default_code": FieldDescriptor("char")},
}


def _check(*field_paths, **rule):
    check_rule_paths("stock.picking", field_paths, _MODELS.__getitem__, **rule)


class TestRulePathCheck(unittest.TestCase):
    def test_refuses_a_path_that_no_record_can_satisfy(self):
        refused = {
            "no_such_field": "Field `no_such_field` does not exist on model `stock.picking`",
            "partner_id.zipp": r"Field `zipp` does not exist on model `res.partner` \(path `partner_id.zipp`\)",
            "name.upper": "Cannot traverse through non-relational field `stock.picking.name`",
            "partner_id.__class__": "Illegal field path segment `__class__`",
        }
        for path, reason in refused.items():
            with self.subTest(path=path), self.assertRaisesRegex(MappingPathError, reason):
                _check("name", path)

    def test_accepts_an_empty_path_and_the_paths_that_a_print_can_read(self):
        _check("", "  ", "name", "partner_id", "partner_id.name", "move_line_ids.product_id.default_code")

    def test_a_path_starts_from_the_line_then_falls_back_to_the_record(self):
        for granularity in ("per_line", "per_unit"):
            with self.subTest(granularity=granularity):
                rule = {"granularity": granularity, "line_field": "move_line_ids"}
                _check("product_id.default_code", "partner_id.name", **rule)
                with self.assertRaisesRegex(MappingPathError, "`no_such_field` .* `stock.move.line`"):
                    _check("no_such_field", **rule)
        with self.assertRaisesRegex(MappingPathError, "`product_id` .* `stock.picking`"):
            _check("product_id.default_code", granularity="record", line_field="move_line_ids")

    def test_refuses_a_line_field_that_gives_no_lines(self):
        refused = {
            None: "`line_field` is required",
            "no_such_lines": "`no_such_lines` does not exist on model `stock.picking`",
            "partner_id": "`partner_id` .* not a list of lines",
            "name": "`name` .* not a list of lines",
        }
        for line_field, reason in refused.items():
            with self.subTest(line_field=line_field), self.assertRaisesRegex(MappingPathError, reason):
                _check(granularity="per_line", line_field=line_field)

    def test_checks_the_quantity_field_only_when_it_counts_the_labels(self):
        rule = {"line_field": "move_line_ids", "qty_field": "qty_done"}
        _check(granularity="per_line", **rule)
        with self.assertRaisesRegex(MappingPathError, "`qty_done` does not exist on model `stock.move.line`"):
            _check(granularity="per_unit", **rule)


if __name__ == "__main__":
    unittest.main()
