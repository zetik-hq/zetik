# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
import csv
import hashlib
import importlib.util
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

from lxml import etree

REPO_ROOT = Path(__file__).resolve().parents[3]
PACKAGER_SCRIPT = REPO_ROOT / "scripts" / "package-odoo-addons.py"

sys.path.insert(0, str(PACKAGER_SCRIPT.parent))
from erp_store_assets import ODOO_MODULES_BY_MAJOR  # noqa: E402

TARGET_VERSIONS = tuple(ODOO_MODULES_BY_MAJOR)


def _addon_names(major: int) -> tuple[str, ...]:
    """The addons that exist for one Odoo version."""
    return ODOO_MODULES_BY_MAJOR[major]


def _load_packager():
    """The packager as a module. Its file name has hyphens, so `import` cannot reach it."""
    spec = importlib.util.spec_from_file_location("package_odoo_addons", PACKAGER_SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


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


def _field_texts(source: str, field_name: str) -> dict[str, str]:
    """The literal arguments of the Odoo field `field_name` in the Python `source`."""
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name) and node.targets[0].id == field_name:
            return {word.arg: ast.literal_eval(word.value) for word in node.value.keywords}
    raise AssertionError(f"Field {field_name} not found")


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
                ",".join(map(str, TARGET_VERSIONS)),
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

    def test_each_version_gets_the_modules_that_exist_for_it(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            with self.subTest(version=major):
                built = {path.name for path in (self.out_dir / f"odoo-{major}").iterdir() if path.is_dir()}
                self.assertEqual(built, set(_addon_names(major)))

    def test_manifests_and_apps_store_assets_across_all_versions(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            for addon in _addon_names(major):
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

    def test_relaxng_xml_validation_for_every_odoo_version(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            view_rng = self.view_rng_by_version[major]
            for addon in _addon_names(major):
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
            for addon in _addon_names(major):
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

    def _packaged_sources(self, major: int) -> dict[str, str]:
        """Python and XML of the packaged addons, without their unit tests, by relative path."""
        root = self.out_dir / f"odoo-{major}"
        return {
            path.relative_to(root).as_posix(): path.read_text(encoding="utf-8")
            for path in sorted(root.rglob("*"))
            if path.suffix in (".py", ".xml") and "tests" not in path.parts
        }

    def test_package_model_and_form_follow_the_odoo_version(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            renamed = major >= 19
            sources = self._packaged_sources(major)
            with self.subTest(version=major):
                old_names = [
                    rel
                    for rel, text in sources.items()
                    if "/migrations/" not in rel
                    and ("stock.quant.package" in text or "view_quant_package_form\"" in text)
                ]
                self.assertEqual(bool(old_names), not renamed, old_names)
                view = etree.fromstring(
                    sources["odoo_zetik_print/views/stock_quant_package_views.xml"].encode("utf-8")
                )
                self.assertEqual(
                    view.findtext(".//field[@name='model']"),
                    "stock.package" if renamed else "stock.quant.package",
                )
                self.assertEqual(
                    view.find(".//field[@name='inherit_id']").get("ref"),
                    "stock.stock_package_view_form" if renamed else "stock.view_quant_package_form",
                )

    def test_migration_to_odoo_19_keeps_the_old_package_model_name(self):
        """The packager renames the package model in the other files: here the script would then move nothing."""
        self.assertEqual(self.build_proc.returncode, 0)
        folder = "odoo_zetik_print/migrations/"
        for major in TARGET_VERSIONS:
            sources = self._packaged_sources(major)
            scripts = {rel: text for rel, text in sources.items() if rel.startswith(folder)}
            with self.subTest(version=major):
                # Odoo runs a script on the way to the version that names its directory.
                self.assertEqual(list(scripts), [f"{folder}19.0.1.0.1/pre-move-to-stock-package.py"])
                (script,) = scripts.values()
                self.assertIn('"stock.quant.package"', script)
                self.assertIn('"stock.package"', script)
        manifest = ast.literal_eval(self._packaged_sources(19)["odoo_zetik_print/__manifest__.py"])
        self.assertEqual(manifest["version"], "19.0.1.1.1")

    def test_groups_use_a_privilege_from_odoo_19(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            security = etree.fromstring(
                self._packaged_sources(major)["odoo_zetik_print/security/security.xml"].encode("utf-8")
            )
            privileges = security.findall("record[@model='res.groups.privilege']")
            groups = security.findall("record[@model='res.groups']")
            admin = security.find("record[@id='group_zetik_admin']")
            with self.subTest(version=major):
                self.assertEqual(len(groups), 3)
                if major < 19:
                    self.assertEqual(privileges, [])
                    link, target = "category_id", "module_category_zetik_print"
                    users_field = "users"
                else:
                    self.assertEqual(len(privileges), 1)
                    self.assertEqual(
                        privileges[0].find("field[@name='category_id']").get("ref"),
                        "module_category_zetik_print",
                    )
                    self.assertLess(security.index(privileges[0]), security.index(groups[0]))
                    link, target = "privilege_id", privileges[0].get("id")
                    users_field = "user_ids"
                for group in groups:
                    self.assertEqual(group.find(f"field[@name='{link}']").get("ref"), target)
                self.assertIsNotNone(admin.find(f"field[@name='{users_field}']"))

    def test_access_rules_use_the_single_model_of_odoo_20(self):
        """Odoo 20 dropped `ir.model.access`: one `ir.access` line holds the operations of a group."""
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            core = self.out_dir / f"odoo-{major}" / "odoo_zetik_print"
            manifest = ast.literal_eval((core / "__manifest__.py").read_text(encoding="utf-8"))
            old, new = "security/ir.model.access.csv", "security/ir.access.csv"
            used, absent = (old, new) if major < 20 else (new, old)
            with self.subTest(version=major):
                self.assertIn(used, manifest["data"])
                self.assertNotIn(absent, manifest["data"])
                self.assertFalse((core / absent).exists())

    def test_odoo20_access_rules_keep_the_rights_of_each_group(self):
        if 20 not in TARGET_VERSIONS:
            self.skipTest("Odoo 20.0 is not in the list of versions to release")
        self.assertEqual(self.build_proc.returncode, 0)
        rights = self.out_dir / "odoo-20" / "odoo_zetik_print" / "security" / "ir.access.csv"
        with rights.open(encoding="utf-8", newline="") as lines:
            rows = list(csv.DictReader(lines))
        operations = {(row["model_id/id"], row["group_id/id"]): row["operation"] for row in rows}
        self.assertEqual(
            operations,
            {
                ("model_zetik_edge_node", "group_zetik_operator"): "r",
                ("model_zetik_edge_node", "group_zetik_admin"): "crud",
                ("model_zetik_printer_pool", "group_zetik_operator"): "r",
                ("model_zetik_printer_pool", "group_zetik_admin"): "crud",
                ("model_zetik_template", "group_zetik_operator"): "r",
                ("model_zetik_template", "group_zetik_admin"): "crud",
                ("model_zetik_print_rule", "group_zetik_operator"): "r",
                ("model_zetik_print_rule", "group_zetik_admin"): "crud",
                ("model_zetik_field_mapping", "group_zetik_operator"): "r",
                ("model_zetik_field_mapping", "group_zetik_admin"): "crud",
                ("model_zetik_print_job", "group_zetik_operator"): "cr",
                ("model_zetik_print_job", "group_zetik_supervisor"): "cru",
                ("model_zetik_print_job", "group_zetik_admin"): "cru",
                ("model_zetik_reprint_wizard", "group_zetik_supervisor"): "crud",
                ("model_zetik_reprint_wizard", "group_zetik_admin"): "crud",
            },
        )

    def test_views_follow_odoo_20(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            sources = self._packaged_sources(major)

            def view(rel_path: str) -> etree._Element:
                return etree.fromstring(sources[rel_path].encode("utf-8"))

            with self.subTest(version=major):
                # The work order form of Odoo 20 has no header: the module brings its own, above the sheet.
                order_form = view("odoo_zetik_print_mrp/views/mrp_workorder_views.xml")
                (button,) = order_form.xpath("//button[@name='action_zetik_weigh_and_label_button']")
                target = button.xpath("ancestor::xpath")[0]
                place = (target.get("expr"), target.get("position"), button.getparent().tag)
                self.assertEqual(
                    place,
                    ("//header", "inside", "xpath") if major < 20 else ("//sheet", "before", "header"),
                )

                # The first group of the warehouse form holds only its name on Odoo 20.
                routing = view("odoo_zetik_print/views/stock_routing_views.xml")
                places = {
                    record.findtext("field[@name='model']"): record.find(".//xpath").get("expr")
                    for record in routing.findall("record")
                }
                self.assertEqual(
                    places["stock.warehouse"], "//sheet/group" if major < 20 else "//sheet/group[group]"
                )
                self.assertEqual(places["stock.location"], "//sheet/group")

                # Odoo 20 replaced the names of Font Awesome with its own.
                icons = {
                    icon
                    for rel, text in sources.items()
                    if rel.endswith("_views.xml")
                    for icon in etree.fromstring(text.encode("utf-8")).xpath("//button/@icon")
                }
                self.assertEqual(icons, {"fa-print"} if major < 20 else {"print"})

    def test_python_uses_the_names_of_odoo_20(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            sources = self._packaged_sources(major)
            with self.subTest(version=major):
                old_unit = "product_uom_id" in sources["odoo_zetik_print_mrp/models/mrp_workorder.py"]
                self.assertEqual(old_unit, major < 20)
                reads_text = 'get_str("web.base.url")' in sources["odoo_zetik_print/models/zetik_edge_node.py"]
                self.assertEqual(reads_text, major >= 20)

    def test_delivery_depends_on_the_module_that_ships_with_a_carrier(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            sources = self._packaged_sources(major)
            manifest = ast.literal_eval(sources["odoo_zetik_print_delivery/__manifest__.py"])
            with self.subTest(version=major):
                carrier_module = "delivery" if major == 16 else "stock_delivery"
                self.assertEqual(manifest["depends"], ["odoo_zetik_print", carrier_module])
                self.assertIs(manifest["auto_install"], True)
                self.assertEqual(manifest["version"], f"{major}.0.1.1.0")

    def test_delivery_texts_say_when_the_a4_slip_comes_out(self):
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            sources = self._packaged_sources(major)
            manifest = ast.literal_eval(sources["odoo_zetik_print_delivery/__manifest__.py"])
            option = _field_texts(
                sources["odoo_zetik_print_delivery/models/zetik_print_rule.py"], "auto_print_a4_delivery_slip"
            )
            page = self.out_dir / f"odoo-{major}/odoo_zetik_print_delivery/static/description/index.html"
            self.assertIn("Manual Button", option["string"])
            for name, text in {
                "module summary": manifest["summary"],
                "option help": option["help"],
                "store page": page.read_text(encoding="utf-8"),
            }.items():
                with self.subTest(version=major, text=name):
                    self.assertIn("delivery slip when you click Print Zetik Labels", text)
                    odoo_option = "on validation, tick Delivery Slip in the Hardware tab"
                    not_by_itself = "the slip does not come out by itself"
                    if major == 16:
                        self.assertIn(not_by_itself, text)
                        self.assertNotIn(odoo_option, text)
                    else:
                        self.assertIn(odoo_option, text)
                        self.assertNotIn(not_by_itself, text)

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
        # Odoo 16 copies the methods of a patch, so `super` does not reach the patched class there.
        self.assertIn("this._super(...arguments);", v16_js)
        self.assertNotIn("super.setup(", v16_js)

        for major in TARGET_VERSIONS:
            if major == 16 or "odoo_zetik_print_barcode" not in _addon_names(major):
                continue
            js_text = (
                self.out_dir / f"odoo-{major}" / "odoo_zetik_print_barcode" / rel_js
            ).read_text(encoding="utf-8")
            self.assertIn("patch(MainComponent.prototype, {", js_text)
            self.assertNotIn('"odoo_zetik_print_barcode.main_component"', js_text)
            self.assertIn("super.setup(...arguments);", js_text)

    def test_odoo16_browser_templates_carry_the_owl_marker(self):
        """Odoo 16 hands a template to OWL only when it carries the `owl` attribute."""
        self.assertEqual(self.build_proc.returncode, 0)
        for major in TARGET_VERSIONS:
            templates = {}
            for path in sorted((self.out_dir / f"odoo-{major}").glob("*/static/src/**/*.xml")):
                for node in etree.parse(str(path)).getroot().findall("*[@t-name]"):
                    templates[node.get("t-name")] = node.get("owl")
            names = ["odoo_zetik_print.ZetikVisualMapper", "odoo_zetik_print_mrp.WeighAndLabelWidget"]
            if "odoo_zetik_print_barcode" in _addon_names(major):
                names.append("odoo_zetik_print_barcode.MainComponent")
            with self.subTest(version=major):
                self.assertEqual(templates, dict.fromkeys(names, "1" if major == 16 else None))

    def test_browser_screens_use_the_owl_of_their_odoo_version(self):
        """Odoo 20 ships OWL 3, which renamed the state and the props, and binds an input in another way."""
        self.assertEqual(self.build_proc.returncode, 0)
        mapper = "odoo_zetik_print/static/src/components/visual_mapper/visual_mapper"
        panel = "odoo_zetik_print_mrp/static/src/components/weigh_and_label/weigh_and_label"
        for major in TARGET_VERSIONS:

            def packaged(rel_path: str) -> str:
                return (self.out_dir / f"odoo-{major}" / rel_path).read_text(encoding="utf-8")

            with self.subTest(version=major):
                if major >= 20:
                    self.assertIn(
                        "import { Component, onWillStart, onWillUnmount, onWillUpdateProps, proxy, t, useProps }"
                        ' from "@odoo/owl";',
                        packaged(f"{mapper}.js"),
                    )
                    self.assertIn(
                        "    props = useProps({\n"
                        "        record: t.object(),\n"
                        "        readonly: t.boolean().optional(),\n"
                        "    });\n",
                        packaged(f"{mapper}.js"),
                    )
                    self.assertIn("record: t.object().optional(),", packaged(f"{panel}.js"))
                    for screen in (mapper, panel):
                        self.assertIn("this.state = proxy({", packaged(f"{screen}.js"))
                        self.assertNotRegex(packaged(f"{screen}.js"), r"useState|static props")
                else:
                    for screen in (mapper, panel):
                        self.assertIn("this.state = useState({", packaged(f"{screen}.js"))
                        self.assertIn("static props = {", packaged(f"{screen}.js"))

                directive = "t-model.proxy" if major >= 20 else "t-model"
                self.assertIn(f'{directive}="this.state.pickerSearch"', packaged(f"{mapper}.xml"))
                self.assertIn(f'{directive}="this.state.manualWeight"', packaged(f"{panel}.xml"))
                self.assertIn(f'{directive}="this.state.lotName"', packaged(f"{panel}.xml"))

    def test_an_owl_syntax_the_packager_cannot_convert_for_odoo_20_is_refused(self):
        """A prop left as OWL 2 writes it would only fail in the browser of the customer."""
        packager = _load_packager()
        for props in (
            '["*"]',
            "{\n        record: Object,\n    }",
            "{\n        record: { type: Array },\n    }",
            "{\n        record: { type: Object },\n        onSave: Function,\n    }",
        ):
            source = (
                'import { Component } from "@odoo/owl";\n'
                f"class A extends Component {{\n    static props = {props};\n}}\n"
            )
            with self.subTest(props=props):
                with self.assertRaisesRegex(ValueError, "static props"):
                    packager.transform_js_for_version(source, "static/src/a.js", "odoo_zetik_print", 20)
                self.assertEqual(
                    packager.transform_js_for_version(source, "static/src/a.js", "odoo_zetik_print", 19), source
                )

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
                    ",".join(map(str, TARGET_VERSIONS)),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            for major in TARGET_VERSIONS:
                for addon in _addon_names(major):
                    with self.subTest(version=major, addon=addon):
                        [zip1] = (self.out_dir / f"odoo-{major}").glob(f"{addon}-{major}.0.*.zip")
                        zip2 = second_out / f"odoo-{major}" / zip1.name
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
