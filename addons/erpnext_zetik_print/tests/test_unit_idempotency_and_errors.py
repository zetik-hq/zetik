# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import sys
import unittest
from datetime import datetime
from pathlib import Path

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))


class TestIdempotencyAndErrors(unittest.TestCase):
    def test_idempotency_key_is_deterministic_and_normalizes_doctype_spaces(self):
        from erpnext_zetik_print.core.idempotency import (
            build_idempotency_key,
            build_reprint_idempotency_key,
        )

        key1 = build_idempotency_key(
            "erp.plant1.local", "Delivery Note", "MAT-DN-2026-0001", "on_submit", seq=1
        )
        key2 = build_idempotency_key(
            "erp.plant1.local", "Delivery Note", "MAT-DN-2026-0001", "on_submit", seq=1
        )
        self.assertEqual(key1, key2)
        self.assertEqual(key1, "erpnext:erp.plant1.local:Delivery_Note:MAT-DN-2026-0001:on_submit:v1")

        reprint = build_reprint_idempotency_key("erp.plant1.local", "Work Order", "MFG-WO-2026-0010", seq=2)
        self.assertEqual(reprint, "erpnext:erp.plant1.local:Work_Order:MFG-WO-2026-0010:reprint:2")

    def test_idempotency_key_rejects_invalid_segments_and_sequences(self):
        from erpnext_zetik_print.core.idempotency import build_idempotency_key

        with self.assertRaises(ValueError):
            build_idempotency_key("", "Item", "ITEM-01", "manual")
        with self.assertRaises(ValueError):
            build_idempotency_key("site:bad", "Item", "ITEM-01", "manual")
        with self.assertRaises(ValueError):
            build_idempotency_key("site1", "Item", "ITEM-01", "manual", seq=0)
        with self.assertRaises(ValueError):
            build_idempotency_key("site1", "Item", "ITEM-01", "manual", seq=True)  # type: ignore[arg-type]

    def _keys_of(self, docname: str) -> tuple[str, str]:
        from erpnext_zetik_print.core.idempotency import (
            build_idempotency_key,
            build_reprint_idempotency_key,
        )

        return (
            build_idempotency_key("site1", "Item", docname, "manual"),
            build_reprint_idempotency_key("site1", "Item", docname, seq=2),
        )

    def test_a_name_that_already_printed_keeps_its_key(self):
        # A new key would print a second label for a request sent again after an upgrade.
        for name in ("SKU-1", "100%", "A%20B", "A/B#1", "encoded", "!~", "X" * 140):
            with self.subTest(name=name):
                self.assertEqual(
                    self._keys_of(name),
                    (f"erpnext:site1:Item:{name}:manual:v1", f"erpnext:site1:Item:{name}:reprint:2"),
                )

    def test_a_name_with_other_characters_is_encoded_behind_a_marker(self):
        encoded_names = {
            "SKU 5": "SKU%205",
            "A:B": "A%3AB",
            "SKU\u00a05": "SKU%C2%A05",
            "CRÈME-1": "CR%C3%88ME-1",
            "商品-1": "%E5%95%86%E5%93%81-1",
            "A\x7fB": "A%7FB",
            "50% A/B": "50%25%20A%2FB",
        }
        for name, encoded in encoded_names.items():
            with self.subTest(name=name):
                self.assertEqual(
                    self._keys_of(name),
                    (
                        f"erpnext:site1:Item:encoded:{encoded}:manual:v1",
                        f"erpnext:site1:Item:encoded:{encoded}:reprint:2",
                    ),
                )

    def test_different_names_never_share_a_key(self):
        names = ("A B", "A_B", "A%20B", "A:B", "A%3AB", "A\u00a0B", "encoded:A%20B", "encoded", "A  B")
        keys = [key for name in names for key in self._keys_of(name)]
        self.assertEqual(len(set(keys)), 2 * len(names))
        for key in keys:
            self.assertRegex(key, r"\A[!-~]+\Z")

    def test_an_empty_name_is_refused(self):
        for name in ("", "  ", "\u00a0", None):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "docname"):
                self._keys_of(name)  # type: ignore[arg-type]

    def test_the_text_and_the_datetime_of_one_save_give_the_same_sequence_number(self):
        from erpnext_zetik_print.core.idempotency import seq_from_save_date

        self.assertEqual(seq_from_save_date("2026-12-28 09:05:07.000042"), 20261228090507000042)
        self.assertEqual(seq_from_save_date(datetime(2026, 12, 28, 9, 5, 7, 42)), 20261228090507000042)
        # `str(datetime)` leaves the microseconds out when they are zero.
        self.assertEqual(seq_from_save_date("2026-12-28 09:05:07"), 20261228090507000000)

    def test_a_document_without_a_usable_modified_date_has_no_sequence_number(self):
        from erpnext_zetik_print.core.idempotency import seq_from_save_date

        for modified in (None, "", "yesterday"):
            with self.subTest(modified=modified), self.assertRaisesRegex(ValueError, "modified"):
                seq_from_save_date(modified)

    def test_error_classification_surfaces_variable_contract_and_approved_prod_failures(self):
        from erpnext_zetik_print.core.errors import (
            ZetikAuthError,
            ZetikTemplateLifecycleError,
            ZetikVariableContractError,
            classify_api_error,
            format_error_surface,
        )

        var_err = classify_api_error(
            400,
            {
                "error": "bad_request",
                "message": "required template variable `lot_number` was not provided",
            },
        )
        self.assertIsInstance(var_err, ZetikVariableContractError)
        surface = format_error_surface(var_err)
        self.assertEqual(surface["category"], "variable_contract")
        self.assertIn("lot_number", surface["message"])
        self.assertIn("mapping", surface["hint"].lower())

        lifecycle_err = classify_api_error(
            409,
            {
                "error": "conflict",
                "message": "template commit `cmt-draft-1` has lifecycle_state DRAFT; only APPROVED_PROD commits may print",
            },
        )
        self.assertIsInstance(lifecycle_err, ZetikTemplateLifecycleError)
        lc_surface = format_error_surface(lifecycle_err)
        self.assertEqual(lc_surface["category"], "template_lifecycle")
        self.assertIn("APPROVED_PROD", lc_surface["message"])
        self.assertIn("APPROVED_PROD", lc_surface["hint"])

        auth_err = classify_api_error(401, {"error": "unauthorized", "message": "invalid api key"})
        self.assertIsInstance(auth_err, ZetikAuthError)
        auth_surface = format_error_surface(auth_err)
        self.assertEqual(auth_surface["category"], "authentication")


if __name__ == "__main__":
    unittest.main()
