# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.sscc import (
    SsccValidationError,
    build_package_sync_values,
    compute_sscc_check_digit,
    resolve_package_sscc,
    validate_sscc18,
)


class _StubEdgeClient:
    def __init__(self, *, allocate_response=None, validate_response=None):
        self.allocate_calls = []
        self.validate_calls = []
        self._allocate_response = allocate_response or {
            "mode": "allocated",
            "sscc": "306141411234567891",
            "ssccs": ["306141411234567891"],
            "pool_id": "sscc-default",
            "lease_id": "lease-001",
            "extension_digit": 3,
            "company_prefix": "0614141",
            "serial_reference": "123456789",
            "check_digit": 1,
            "valid": True,
        }
        self._validate_response = validate_response or {
            "mode": "validated",
            "sscc": "306141411234567891",
            "ssccs": ["306141411234567891"],
            "extension_digit": 3,
            "check_digit": 1,
            "valid": True,
        }

    def allocate_sscc(self, **kwargs):
        self.allocate_calls.append(kwargs)
        return dict(self._allocate_response)

    def validate_sscc(self, sscc):
        self.validate_calls.append(sscc)
        return dict(self._validate_response)


class TestSscc18AndDesadvSync(unittest.TestCase):
    def test_compute_and_validate_known_gs1_sscc18(self):
        # Independent GS1 specification worked example:
        # 17-digit body "30614141123456789" -> weighted sum = 149 -> Mod-10 check digit "1"
        self.assertEqual(compute_sscc_check_digit("30614141123456789"), "1")
        self.assertEqual(validate_sscc18("306141411234567891"), "306141411234567891")

        # Second independent example: "00000000000000001" -> 1*3 = 3 -> (10 - 3) % 10 = 7
        self.assertEqual(compute_sscc_check_digit("00000000000000001"), "7")
        self.assertEqual(validate_sscc18("000000000000000017"), "000000000000000017")

    def test_validate_rejects_bad_length_non_digits_and_wrong_check_digit(self):
        for bad in ("", "12345", "306141411234567892", "30614141123456789A", "3061414112345678910"):
            with self.subTest(bad=bad):
                with self.assertRaises(SsccValidationError):
                    validate_sscc18(bad)

    def test_resolve_allocates_new_sscc_when_package_has_none(self):
        client = _StubEdgeClient()
        res = resolve_package_sscc(
            client,
            existing_sscc=None,
            pool_id="sscc-dock-a",
            extension_digit=3,
            company_prefix="0614141",
        )
        self.assertEqual(res.mode, "allocated")
        self.assertEqual(res.sscc, "306141411234567891")
        self.assertEqual(res.lease_id, "lease-001")
        self.assertEqual(len(client.allocate_calls), 1)
        self.assertEqual(client.allocate_calls[0]["pool_id"], "sscc-dock-a")
        self.assertEqual(client.allocate_calls[0]["extension_digit"], 3)
        self.assertEqual(client.allocate_calls[0]["company_prefix"], "0614141")
        self.assertEqual(client.validate_calls, [])

    def test_resolve_validates_existing_sscc_via_edge_without_re_allocating(self):
        client = _StubEdgeClient()
        res = resolve_package_sscc(client, existing_sscc="306141411234567891")
        self.assertEqual(res.mode, "validated")
        self.assertEqual(res.sscc, "306141411234567891")
        self.assertEqual(client.validate_calls, ["306141411234567891"])
        self.assertEqual(client.allocate_calls, [])

    def test_resolve_rejects_invalid_existing_sscc_before_network_call(self):
        client = _StubEdgeClient()
        with self.assertRaises(SsccValidationError):
            resolve_package_sscc(client, existing_sscc="306141411234567899")
        self.assertEqual(client.validate_calls, [])
        self.assertEqual(client.allocate_calls, [])

    def test_build_package_sync_values_respects_edi_desadv_flag(self):
        without_name = build_package_sync_values("306141411234567891", sync_package_name=False)
        self.assertEqual(without_name, {"zetik_sscc": "306141411234567891"})

        with_name = build_package_sync_values("306141411234567891", sync_package_name=True)
        self.assertEqual(
            with_name,
            {"zetik_sscc": "306141411234567891", "name": "306141411234567891"},
        )


if __name__ == "__main__":
    unittest.main()
