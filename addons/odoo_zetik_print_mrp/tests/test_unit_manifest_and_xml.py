# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
from pathlib import Path
import unittest
import xml.etree.ElementTree as ET

ADDON_ROOT = Path(__file__).resolve().parent.parent


class TestMrpBridgeManifestAndXml(unittest.TestCase):
    def test_manifest_is_lgpl3_and_auto_install_bridge(self):
        manifest_path = ADDON_ROOT / "__manifest__.py"
        self.assertTrue(manifest_path.is_file(), "__manifest__.py must exist")
        manifest = ast.literal_eval(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(manifest["license"], "LGPL-3")
        self.assertEqual(set(manifest["depends"]), {"odoo_zetik_print", "mrp"})
        self.assertEqual(manifest["auto_install"], ["odoo_zetik_print", "mrp"])
        self.assertTrue(manifest.get("installable", False))
        self.assertFalse(manifest.get("application", True))
        for rel_path in manifest.get("data", []):
            self.assertTrue((ADDON_ROOT / rel_path).is_file(), f"Missing data file: {rel_path}")
        for bundle_entries in manifest.get("assets", {}).values():
            for entry in bundle_entries:
                rel_asset = entry.removeprefix("odoo_zetik_print_mrp/")
                self.assertTrue((ADDON_ROOT / rel_asset).is_file(), f"Missing asset: {entry}")

    def test_all_xml_files_are_well_formed(self):
        xml_files = sorted(ADDON_ROOT.rglob("*.xml"))
        self.assertGreaterEqual(len(xml_files), 3)
        for xml_file in xml_files:
            rel_posix = xml_file.relative_to(ADDON_ROOT).as_posix()
            with self.subTest(file=rel_posix):
                tree = ET.parse(xml_file)
                root = tree.getroot()
                if rel_posix.startswith("static/"):
                    self.assertEqual(root.tag, "templates")
                else:
                    self.assertEqual(root.tag, "odoo")

    def test_python_files_compile_and_contain_no_eval_calls(self):
        py_files = sorted(ADDON_ROOT.rglob("*.py"))
        self.assertGreaterEqual(len(py_files), 5)
        for py_file in py_files:
            if py_file.name == "test_unit_manifest_and_xml.py":
                continue
            source = py_file.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(py_file))
            for node in ast.walk(tree):
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
                    self.assertNotIn(node.func.id, ("eval", "exec"))


if __name__ == "__main__":
    unittest.main()
