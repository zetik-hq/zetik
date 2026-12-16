# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
import csv
from pathlib import Path
import unittest
import xml.etree.ElementTree as ET

ADDON_ROOT = Path(__file__).resolve().parent.parent


class TestManifestSecurityAndXml(unittest.TestCase):
    def test_manifest_is_lgpl3_and_community_clean(self):
        manifest_path = ADDON_ROOT / "__manifest__.py"
        self.assertTrue(manifest_path.is_file(), "__manifest__.py must exist")
        manifest = ast.literal_eval(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(manifest["license"], "LGPL-3")
        self.assertEqual(set(manifest["depends"]), {"base", "mail", "stock"})
        self.assertTrue(manifest.get("installable", False))
        for rel_path in manifest.get("data", []):
            target = ADDON_ROOT / rel_path
            self.assertTrue(target.is_file(), f"Missing manifest data file: {rel_path}")
        for bundle_entries in manifest.get("assets", {}).values():
            for entry in bundle_entries:
                rel_asset = entry.removeprefix("odoo_zetik_print/")
                target = ADDON_ROOT / rel_asset
                self.assertTrue(target.is_file(), f"Missing manifest asset file: {entry}")

    def test_all_xml_files_are_well_formed(self):
        xml_files = sorted(ADDON_ROOT.rglob("*.xml"))
        self.assertGreaterEqual(len(xml_files), 6, "Expected security and view XML files")
        for xml_file in xml_files:
            rel_posix = xml_file.relative_to(ADDON_ROOT).as_posix()
            with self.subTest(file=rel_posix):
                tree = ET.parse(xml_file)
                root = tree.getroot()
                if rel_posix.startswith("static/"):
                    self.assertEqual(root.tag, "templates")
                else:
                    self.assertEqual(root.tag, "odoo")

    def test_ir_model_access_csv_covers_core_models(self):
        csv_path = ADDON_ROOT / "security" / "ir.model.access.csv"
        self.assertTrue(csv_path.is_file(), "security/ir.model.access.csv must exist")
        with csv_path.open(encoding="utf-8", newline="") as handle:
            reader = csv.DictReader(handle)
            rows = list(reader)
        expected_headers = {
            "id",
            "name",
            "model_id:id",
            "group_id:id",
            "perm_read",
            "perm_write",
            "perm_create",
            "perm_unlink",
        }
        self.assertEqual(set(reader.fieldnames or []), expected_headers)
        models_covered = {row["model_id:id"] for row in rows}
        for model_ref in (
            "model_zetik_edge_node",
            "model_zetik_printer_pool",
            "model_zetik_template",
            "model_zetik_print_rule",
            "model_zetik_field_mapping",
            "model_zetik_print_job",
            "model_zetik_reprint_wizard",
        ):
            self.assertIn(model_ref, models_covered)

        reprint_groups = {
            row["group_id:id"]
            for row in rows
            if row["model_id:id"] == "model_zetik_reprint_wizard"
        }
        self.assertNotIn("group_zetik_operator", reprint_groups)
        self.assertIn("group_zetik_supervisor", reprint_groups)

    def test_python_files_compile_and_contain_no_eval_calls(self):
        py_files = sorted(ADDON_ROOT.rglob("*.py"))
        self.assertGreater(len(py_files), 10)
        for py_file in py_files:
            if py_file.name == "test_unit_xml_and_manifest.py":
                continue
            source = py_file.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(py_file))
            for node in ast.walk(tree):
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
                    self.assertNotIn(
                        node.func.id,
                        ("eval", "exec"),
                        f"Forbidden {node.func.id}() call in {py_file}",
                    )


if __name__ == "__main__":
    unittest.main()
