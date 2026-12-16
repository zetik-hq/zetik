# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
import hashlib
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

from lxml import etree

REPO_ROOT = Path(__file__).resolve().parents[3]
PACKAGER_SCRIPT = REPO_ROOT / "scripts" / "package-odoo-addons.py"

TARGET_VERSIONS = (16, 17, 18, 19)
ADDON_NAMES = (
    "odoo_zetik_print",
    "odoo_zetik_print_delivery",
    "odoo_zetik_print_mrp",
    "odoo_zetik_print_barcode",
)


def _build_odoo_view_relaxng(major: int) -> etree.RelaxNG:
    """Build a strict RelaxNG schema for Odoo data/view XML files for a given major version."""
    uses_tree = major < 18
    list_or_tree = "tree" if uses_tree else "list"
    forbidden_list_or_tree = "list" if uses_tree else "tree"
    chatter_rule = (
        ""
        if uses_tree
        else """
      <element name="chatter">
        <zeroOrMore>
          <attribute><anyName/></attribute>
        </zeroOrMore>
        <empty/>
      </element>"""
    )

    rng_xml = f"""<?xml version="1.0" encoding="utf-8"?>
<grammar xmlns="http://relaxng.org/ns/structure/1.0">
  <start>
    <element name="odoo">
      <zeroOrMore>
        <choice>
          <ref name="dataElement"/>
          <ref name="recordElement"/>
          <ref name="menuitemElement"/>
        </choice>
      </zeroOrMore>
    </element>
  </start>

  <define name="dataElement">
    <element name="data">
      <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
      <zeroOrMore>
        <choice>
          <ref name="recordElement"/>
          <ref name="menuitemElement"/>
        </choice>
      </zeroOrMore>
    </element>
  </define>

  <define name="recordElement">
    <element name="record">
      <attribute name="id"/>
      <attribute name="model"/>
      <zeroOrMore>
        <attribute>
          <anyName>
            <except>
              <name>id</name>
              <name>model</name>
            </except>
          </anyName>
        </attribute>
      </zeroOrMore>
      <oneOrMore>
        <ref name="recordFieldElement"/>
      </oneOrMore>
    </element>
  </define>

  <define name="recordFieldElement">
    <element name="field">
      <attribute name="name"/>
      <zeroOrMore>
        <attribute>
          <anyName>
            <except>
              <name>name</name>
            </except>
          </anyName>
        </attribute>
      </zeroOrMore>
      <zeroOrMore>
        <choice>
          <text/>
          <ref name="viewNode"/>
        </choice>
      </zeroOrMore>
    </element>
  </define>

  <define name="menuitemElement">
    <element name="menuitem">
      <attribute name="id"/>
      <zeroOrMore>
        <attribute>
          <anyName>
            <except>
              <name>id</name>
            </except>
          </anyName>
        </attribute>
      </zeroOrMore>
      <empty/>
    </element>
  </define>

  <define name="viewNode">
    <choice>
      <element name="{list_or_tree}">
        <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
        <zeroOrMore><ref name="viewNode"/></zeroOrMore>
      </element>
      {chatter_rule}
      <element>
        <anyName>
          <except>
            <name>{forbidden_list_or_tree}</name>
            {"<name>chatter</name>" if uses_tree else ""}
          </except>
        </anyName>
        <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
        <zeroOrMore>
          <choice>
            <text/>
            <ref name="viewNode"/>
          </choice>
        </zeroOrMore>
      </element>
    </choice>
  </define>
</grammar>
"""
    return etree.RelaxNG(etree.fromstring(rng_xml.encode("utf-8")))


def _build_qweb_relaxng() -> etree.RelaxNG:
    """Build a RelaxNG schema for OWL QWeb static XML templates."""
    rng_xml = """<?xml version="1.0" encoding="utf-8"?>
<grammar xmlns="http://relaxng.org/ns/structure/1.0">
  <start>
    <element name="templates">
      <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
      <oneOrMore>
        <element name="t">
          <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
          <zeroOrMore><ref name="anyContent"/></zeroOrMore>
        </element>
      </oneOrMore>
    </element>
  </start>
  <define name="anyContent">
    <choice>
      <text/>
      <element>
        <anyName/>
        <zeroOrMore><attribute><anyName/></attribute></zeroOrMore>
        <zeroOrMore><ref name="anyContent"/></zeroOrMore>
      </element>
    </choice>
  </define>
</grammar>
"""
    return etree.RelaxNG(etree.fromstring(rng_xml.encode("utf-8")))


class TestOdooMultiVersionPackagingAndRelaxNG(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmpdir_obj = tempfile.TemporaryDirectory(prefix="zetik-odoo-pkg-test-")
        cls.out_dir = Path(cls._tmpdir_obj.name)
        cls.qweb_rng = _build_qweb_relaxng()
        cls.view_rng_by_version = {v: _build_odoo_view_relaxng(v) for v in TARGET_VERSIONS}

        proc = subprocess.run(
            [
                sys.executable,
                str(PACKAGER_SCRIPT),
                "--output",
                str(cls.out_dir),
                "--versions",
                "16,17,18,19",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        cls.build_proc = proc

    @classmethod
    def tearDownClass(cls):
        cls._tmpdir_obj.cleanup()

    def test_packager_script_succeeds(self):
        self.assertTrue(PACKAGER_SCRIPT.is_file(), f"Missing packager script: {PACKAGER_SCRIPT}")
        self.assertEqual(
            self.build_proc.returncode,
            0,
            f"Packager failed:\nSTDOUT:\n{self.build_proc.stdout}\nSTDERR:\n{self.build_proc.stderr}",
        )

    def test_manifests_and_apps_store_assets_across_all_versions(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            for addon in ADDON_NAMES:
                bundle_dir = self.out_dir / f"odoo-{major}" / addon
                with self.subTest(version=major, addon=addon):
                    self.assertTrue(bundle_dir.is_dir(), f"Missing bundle dir: {bundle_dir}")
                    manifest_path = bundle_dir / "__manifest__.py"
                    manifest = ast.literal_eval(manifest_path.read_text(encoding="utf-8"))
                    self.assertEqual(manifest["license"], "LGPL-3")
                    self.assertTrue(
                        manifest["version"].startswith(f"{major}.0."),
                        f"Expected {major}.0.x version, got {manifest['version']}",
                    )
                    self.assertTrue(manifest.get("installable", False))

                    # Verify every data file and asset file exists inside the packaged bundle.
                    for rel_path in manifest.get("data", []):
                        self.assertTrue(
                            (bundle_dir / rel_path).is_file(),
                            f"Missing packaged data file {rel_path} in {bundle_dir}",
                        )
                    for bundle_entries in manifest.get("assets", {}).values():
                        for entry in bundle_entries:
                            rel_asset = entry.removeprefix(f"{addon}/")
                            self.assertTrue(
                                (bundle_dir / rel_asset).is_file(),
                                f"Missing packaged asset {entry} in {bundle_dir}",
                            )

                    # Verify Apps Store metadata assets & LGPL-3 license file.
                    icon_path = bundle_dir / "static" / "description" / "icon.png"
                    index_html_path = bundle_dir / "static" / "description" / "index.html"
                    license_path = bundle_dir / "LICENSE"
                    self.assertTrue(icon_path.is_file(), f"Missing icon.png in {bundle_dir}")
                    self.assertEqual(
                        icon_path.read_bytes()[:8],
                        b"\x89PNG\r\n\x1a\n",
                        "icon.png must be a valid PNG file",
                    )
                    self.assertTrue(index_html_path.is_file(), f"Missing index.html in {bundle_dir}")
                    html_text = index_html_path.read_text(encoding="utf-8")
                    self.assertIn("Zetik", html_text)
                    self.assertNotIn("https://cdn.", html_text)
                    self.assertTrue(license_path.is_file(), f"Missing LICENSE in {bundle_dir}")
                    self.assertIn("GNU LESSER GENERAL PUBLIC LICENSE", license_path.read_text(encoding="utf-8"))

                    # Verify OWL version adapter shim is stamped for core addon.
                    if addon == "odoo_zetik_print":
                        adapter_js = bundle_dir / "static" / "src" / "core" / "odoo_version_adapter.js"
                        self.assertTrue(adapter_js.is_file(), "Missing odoo_version_adapter.js")
                        adapter_src = adapter_js.read_text(encoding="utf-8")
                        self.assertIn(f"ODOO_TARGET_MAJOR = {major}", adapter_src)
                        expected_view = "tree" if major < 18 else "list"
                        self.assertIn(f'LIST_VIEW_TYPE = "{expected_view}"', adapter_src)

    def test_relaxng_xml_validation_for_all_four_odoo_versions(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            view_rng = self.view_rng_by_version[major]
            for addon in ADDON_NAMES:
                bundle_dir = self.out_dir / f"odoo-{major}" / addon
                for xml_file in sorted(bundle_dir.rglob("*.xml")):
                    rel = xml_file.relative_to(bundle_dir).as_posix()
                    with self.subTest(version=major, addon=addon, file=rel):
                        doc = etree.parse(str(xml_file))
                        if rel.startswith("static/"):
                            self.assertTrue(
                                self.qweb_rng.validate(doc),
                                f"QWeb RelaxNG failed for {rel}: {self.qweb_rng.error_log}",
                            )
                        else:
                            self.assertTrue(
                                view_rng.validate(doc),
                                f"Odoo {major} RelaxNG failed for {rel}: {view_rng.error_log}",
                            )
                            xml_text = xml_file.read_text(encoding="utf-8")
                            if major < 18:
                                self.assertNotIn("<list", xml_text)
                                self.assertNotIn("<chatter", xml_text)
                                self.assertNotIn(">list,form<", xml_text)
                                if major == 16:
                                    # Odoo 16 must convert expression-based invisible="..." to attrs="{...}"
                                    for elem in doc.xpath("//*[@invisible]"):
                                        inv_val = elem.get("invisible", "").strip()
                                        self.assertIn(
                                            inv_val,
                                            ("0", "1", "True", "False"),
                                            f"Odoo 16 view {rel} has non-literal invisible={inv_val!r}",
                                        )
                            else:
                                self.assertNotIn("<tree", xml_text)
                                self.assertNotIn("oe_chatter", xml_text)
                                self.assertNotIn(">tree,form<", xml_text)

    def test_python_view_modes_and_compilation_across_versions(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            for addon in ADDON_NAMES:
                bundle_dir = self.out_dir / f"odoo-{major}" / addon
                for py_file in sorted(bundle_dir.rglob("*.py")):
                    source = py_file.read_text(encoding="utf-8")
                    ast.parse(source, filename=str(py_file))
                    rel = py_file.relative_to(bundle_dir).as_posix()
                    if not rel.startswith("models/"):
                        continue
                    if major < 18:
                        self.assertNotIn(
                            '"view_mode": "list,form"',
                            source,
                            f"Odoo {major} Python model {rel} still contains list,form",
                        )
                    else:
                        self.assertNotIn(
                            '"view_mode": "tree,form"',
                            source,
                            f"Odoo {major} Python model {rel} still contains tree,form",
                        )

    def test_odoo16_owl_patch_three_arg_shim(self):
        self.assertEqual(self.build_proc.returncode, 0)
        rel_js = Path("static/src/components/barcode_print_button.js")
        v16_js = (self.out_dir / "odoo-16" / "odoo_zetik_print_barcode" / rel_js).read_text(
            encoding="utf-8"
        )
        self.assertIn(
            'patch(MainComponent.prototype, "odoo_zetik_print_barcode.main_component", {',
            v16_js,
        )
        self.assertNotIn("patch(MainComponent.prototype, {", v16_js)

        for major in (17, 18, 19):
            js_text = (
                self.out_dir / f"odoo-{major}" / "odoo_zetik_print_barcode" / rel_js
            ).read_text(encoding="utf-8")
            self.assertIn("patch(MainComponent.prototype, {", js_text)
            self.assertNotIn('"odoo_zetik_print_barcode.main_component"', js_text)

    def test_archives_are_byte_for_byte_deterministic(self):
        self.assertEqual(self.build_proc.returncode, 0)
        with tempfile.TemporaryDirectory(prefix="zetik-odoo-pkg-det-") as second_dir:
            second_out = Path(second_dir)
            proc = subprocess.run(
                [
                    sys.executable,
                    str(PACKAGER_SCRIPT),
                    "--output",
                    str(second_out),
                    "--versions",
                    "16,17,18,19",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            for major in TARGET_VERSIONS:
                for addon in ADDON_NAMES:
                    zip1 = self.out_dir / f"odoo-{major}" / f"{addon}-{major}.0.1.0.0.zip"
                    zip2 = second_out / f"odoo-{major}" / f"{addon}-{major}.0.1.0.0.zip"
                    with self.subTest(version=major, addon=addon):
                        self.assertTrue(zip1.is_file(), f"Missing archive {zip1}")
                        self.assertTrue(zip2.is_file(), f"Missing archive {zip2}")
                        h1 = hashlib.sha256(zip1.read_bytes()).hexdigest()
                        h2 = hashlib.sha256(zip2.read_bytes()).hexdigest()
                        self.assertEqual(h1, h2, f"Archive {zip1.name} is not deterministic")
                        with zipfile.ZipFile(zip1, "r") as zf:
                            names = zf.namelist()
                            self.assertIn(f"{addon}/__manifest__.py", names)
                            self.assertFalse(
                                any("__pycache__" in n or n.endswith(".pyc") for n in names),
                                "Archive must not include __pycache__ or .pyc files",
                            )


if __name__ == "__main__":
    unittest.main()
