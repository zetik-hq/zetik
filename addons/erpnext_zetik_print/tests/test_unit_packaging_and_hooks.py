# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python 3.10
    tomllib = None

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))

EXPECTED_DOCTYPES = (
    "Delivery Note",
    "Stock Entry",
    "Purchase Receipt",
    "Work Order",
    "Batch",
    "Serial No",
    "Item",
)


class TestPackagingAndHooks(unittest.TestCase):
    def test_license_is_gpl_3_or_later(self):
        license_path = ADDON_ROOT / "LICENSE"
        self.assertTrue(license_path.is_file(), "LICENSE file must exist")
        text = license_path.read_text(encoding="utf-8")
        self.assertIn("GNU GENERAL PUBLIC LICENSE", text)
        self.assertIn("Version 3, 29 June 2007", text)

    @unittest.skipIf(tomllib is None, "tomllib needs Python 3.11 or later")
    def test_pyproject_toml_is_valid_frappe_app(self):
        pyproject_path = ADDON_ROOT / "pyproject.toml"
        self.assertTrue(pyproject_path.is_file(), "pyproject.toml must exist")
        data = tomllib.loads(pyproject_path.read_text(encoding="utf-8"))

        self.assertIn("build-system", data)
        project = data["project"]
        self.assertEqual(project["name"], "erpnext_zetik_print")
        license_field = project.get("license")
        if isinstance(license_field, dict):
            self.assertEqual(license_field.get("text"), "GPL-3.0-or-later")
        else:
            self.assertEqual(license_field, "GPL-3.0-or-later")
        self.assertIn("requires-python", project)

    @unittest.skipIf(tomllib is None, "tomllib needs Python 3.11 or later")
    def test_frappe_dependency_ranges_have_both_bounds(self):
        # Frappe Cloud rejects an app whose version range has no upper bound.
        data = tomllib.loads((ADDON_ROOT / "pyproject.toml").read_text(encoding="utf-8"))
        ranges = data["tool"]["bench"]["frappe-dependencies"]

        self.assertEqual(set(ranges), {"frappe", "erpnext"})
        for app, version_range in ranges.items():
            with self.subTest(app=app):
                self.assertRegex(version_range, r"^>=\d+\.\d+\.\d+,<\d+\.\d+\.\d+$")

    def test_patches_txt_sits_next_to_hooks(self):
        # Frappe Cloud only accepts a repository that has both files in the app package.
        package_dir = ADDON_ROOT / "erpnext_zetik_print"
        self.assertTrue((package_dir / "hooks.py").is_file(), "hooks.py must exist")
        self.assertTrue((package_dir / "patches.txt").is_file(), "patches.txt must exist")

    def test_hooks_registers_all_required_doc_events_and_doctype_js(self):
        import erpnext_zetik_print.hooks as hooks

        self.assertEqual(hooks.app_name, "erpnext_zetik_print")
        self.assertEqual(hooks.app_license, "GPL-3.0-or-later")

        doc_events = hooks.doc_events
        doctype_js = hooks.doctype_js
        for doctype in EXPECTED_DOCTYPES:
            with self.subTest(doctype=doctype):
                self.assertIn(doctype, doc_events, f"Missing doc_events for {doctype}")
                self.assertTrue(doc_events[doctype], f"Empty doc_events for {doctype}")
                self.assertIn(doctype, doctype_js, f"Missing doctype_js for {doctype}")
                js_rel = doctype_js[doctype]
                js_file = ADDON_ROOT / "erpnext_zetik_print" / js_rel
                self.assertTrue(js_file.is_file(), f"Missing JS hook file: {js_file}")

    def test_zetik_print_settings_single_doctype_has_password_fields(self):
        schema_path = (
            ADDON_ROOT
            / "erpnext_zetik_print"
            / "zetik_print"
            / "doctype"
            / "zetik_print_settings"
            / "zetik_print_settings.json"
        )
        self.assertTrue(schema_path.is_file(), "Zetik Print Settings JSON must exist")
        schema = json.loads(schema_path.read_text(encoding="utf-8"))

        self.assertEqual(schema["doctype"], "DocType")
        self.assertEqual(schema["name"], "Zetik Print Settings")
        self.assertEqual(schema["issingle"], 1)

        fields_by_name = {field["fieldname"]: field for field in schema["fields"]}
        self.assertIn("api_key", fields_by_name)
        self.assertEqual(fields_by_name["api_key"]["fieldtype"], "Password")
        self.assertIn("webhook_secret", fields_by_name)
        self.assertEqual(fields_by_name["webhook_secret"]["fieldtype"], "Password")
        self.assertIn("edge_url", fields_by_name)
        self.assertIn("node_id", fields_by_name)
        self.assertIn("default_pool_id", fields_by_name)


if __name__ == "__main__":
    unittest.main()
