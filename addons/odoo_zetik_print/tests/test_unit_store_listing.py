# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).
"""Odoo Apps listing carried by every packaged bundle: brand images, real captures, description page."""

import ast
import re
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
from html.parser import HTMLParser
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
PACKAGER_SCRIPT = REPO_ROOT / "scripts" / "package-odoo-addons.py"

sys.path.insert(0, str(PACKAGER_SCRIPT.parent))
from erp_store_assets import ODOO_MODULES_BY_MAJOR  # noqa: E402

# Capture that the Odoo Apps page shows as the big screenshot, per module.
MAIN_SCREENSHOTS = {
    "odoo_zetik_print": "label_mapper_screenshot.png",
    "odoo_zetik_print_delivery": "delivery_rule_screenshot.png",
    "odoo_zetik_print_mrp": "weigh_and_label_screenshot.png",
    "odoo_zetik_print_barcode": "edge_cockpit_screenshot.png",
}
STORE_NAMES = {
    "odoo_zetik_print": "Thermal Label Printing",
    "odoo_zetik_print_delivery": "Thermal Labels: Delivery",
    "odoo_zetik_print_mrp": "Thermal Labels: MRP",
    "odoo_zetik_print_barcode": "Thermal Labels: Barcode",
}
DOCS_ADDRESS = "https://docs.zetik.io/connect-your-erp-or-machines/odoo/"


def _png_size(raw: bytes) -> tuple[int, int]:
    if raw[:8] != b"\x89PNG\r\n\x1a\n" or raw[12:16] != b"IHDR":
        raise AssertionError("not a PNG file")
    return struct.unpack(">II", raw[16:24])


def _visible_text(html: str) -> str:
    return re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", html))


class _DescriptionPage(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.tags: set[str] = set()
        self.images: list[dict[str, str | None]] = []
        self.links: list[str] = []
        self.styles: list[str] = []

    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        self.tags.add(tag)
        if tag == "img":
            self.images.append(values)
        if values.get("href"):
            self.links.append(values["href"])
        if values.get("style"):
            self.styles.append(values["style"])


class TestOdooStoreListing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.archives: dict[tuple[int, str], dict[str, bytes]] = {}
        with tempfile.TemporaryDirectory(prefix="zetik-odoo-store-test-") as tmp:
            subprocess.run(
                [sys.executable, str(PACKAGER_SCRIPT), "--output", tmp],
                capture_output=True,
                text=True,
                check=True,
            )
            for major, addons in ODOO_MODULES_BY_MAJOR.items():
                for addon in addons:
                    [path] = (Path(tmp) / f"odoo-{major}").glob(f"{addon}-{major}.0.*.zip")
                    with zipfile.ZipFile(path) as zf:
                        cls.archives[major, addon] = {
                            name.removeprefix(f"{addon}/"): zf.read(name) for name in zf.namelist()
                        }

    def test_every_archive_ships_brand_images_and_captures(self):
        for (major, addon), files in self.archives.items():
            with self.subTest(version=major, addon=addon):
                images = ast.literal_eval(files["__manifest__.py"].decode("utf-8"))["images"]
                self.assertEqual(images[0], "static/description/banner.png")
                self.assertEqual(images[1], f"static/description/{MAIN_SCREENSHOTS[addon]}")
                self.assertEqual(_png_size(files["static/description/icon.png"]), (512, 512))
                self.assertEqual(_png_size(files[images[0]]), (1120, 560))
                for capture in images[1:]:
                    self.assertEqual(_png_size(files[capture])[0], 1280, capture)

    def test_description_page_follows_the_odoo_apps_rules(self):
        for (major, addon), files in self.archives.items():
            with self.subTest(version=major, addon=addon):
                html = files["static/description/index.html"].decode("utf-8")
                page = _DescriptionPage()
                page.feed(html)
                self.assertFalse(page.tags & {"script", "iframe", "link", "form"})
                self.assertNotRegex(html, r"\son[a-z]+=")
                for href in page.links:
                    self.assertTrue(href.startswith("mailto:"), href)
                for style in page.styles:
                    for declaration in filter(None, (d.strip() for d in style.split(";"))):
                        self.assertRegex(declaration, r"^(color|font|margin|padding|border)[a-z-]*\s*:")
                self.assertGreaterEqual(len(page.images), 2)
                for image in page.images:
                    self.assertIn(f"static/description/{image['src']}", files)
                    self.assertTrue(image.get("alt"), image["src"])
                text = _visible_text(html)
                self.assertIn("requires a running Zetik Edge", text)
                self.assertIn("Data sent to Zetik Edge", text)

    def _manifest(self, major: int, addon: str) -> dict:
        return ast.literal_eval(self.archives[major, addon]["__manifest__.py"].decode("utf-8"))

    def _page(self, major: int, addon: str) -> str:
        return self.archives[major, addon]["static/description/index.html"].decode("utf-8")

    def _sections(self, major: int, addon: str) -> list[tuple[str, str]]:
        """The title and the text of each `h2` of the page, in order."""
        parts = re.split(r"<h2>(.*?)</h2>", self._page(major, addon))[1:]
        return [(title, _visible_text(body)) for title, body in zip(parts[::2], parts[1::2], strict=True)]

    def test_listing_carries_the_store_name_and_links_to_the_documentation(self):
        for major, addon in self.archives:
            with self.subTest(version=major, addon=addon):
                manifest = self._manifest(major, addon)
                self.assertEqual(manifest["name"], STORE_NAMES[addon])
                self.assertEqual(manifest["website"], DOCS_ADDRESS)
                self.assertIn(f"<h1>{STORE_NAMES[addon]}</h1>", self._page(major, addon))

    def test_page_opens_with_the_problems_then_the_requirements_then_the_documentation(self):
        for major, addon in self.archives:
            with self.subTest(version=major, addon=addon):
                sections = self._sections(major, addon)
                titles = [title for title, _ in sections]
                requirements = titles.index("Requirements")
                self.assertEqual(titles[requirements + 1], "Documentation")
                problems = " ".join(f"{title} {text}" for title, text in sections[:requirements])
                self.assertIn("blurry", problems)
                self.assertIn("does not know whether", problems)
                self.assertIn(DOCS_ADDRESS, sections[requirements + 1][1])

    def test_requirements_name_the_machine_the_printer_and_the_hosting(self):
        for major, addon in self.archives:
            with self.subTest(version=major, addon=addon):
                requirements = dict(self._sections(major, addon))["Requirements"]
                for fact in (
                    "Zetik Edge on a Linux machine",
                    "thermal printer on your network that reads ZPL II",
                    "USB printers are not supported",
                    "Odoo.sh or on your own server",
                    "Odoo Online cannot run Zetik",
                    "a zetik-relay server that you host",
                ):
                    self.assertIn(fact, requirements)

    def test_listing_promises_no_printer_language_without_a_tested_status_reply(self):
        # Zetik Edge checks each print with the Zebra `~HS` query. No TSPL2, SBPL or DPL printer was tested with it.
        for major, addon in self.archives:
            with self.subTest(version=major, addon=addon):
                text = self._page(major, addon) + self._manifest(major, addon)["summary"]
                self.assertNotRegex(text, r"TSPL|SBPL|\bDPL\b")

    def test_listing_texts_follow_the_store_rules(self):
        # The 2020 mail from Odoo to vendors bans comparative advertising, and external links are removed.
        other_products = r"(?i)iot box|qz tray|printnode|zplflow|bartender|nicelabel|unlike|better than|competitor"
        install_time = r"(?i)\b\d+[ -]?(s|sec|seconds?|min|minutes?|hours?)\b|in (seconds|minutes)|within (seconds|minutes)"
        for major, addon in self.archives:
            page = self._page(major, addon)
            for name, text in {"page": page, "summary": self._manifest(major, addon)["summary"]}.items():
                with self.subTest(version=major, addon=addon, text=name):
                    self.assertTrue(text.isascii())
                    self.assertNotRegex(text, other_products)
                    self.assertNotRegex(_visible_text(text), install_time)
            with self.subTest(version=major, addon=addon):
                self.assertEqual(re.findall(r"(?:https?:)?//[^\s<\"]+|www\.[^\s<\"]+", page), [DOCS_ADDRESS])

    def test_barcode_page_says_its_capture_is_not_the_odoo_barcode_app(self):
        for major, addon in self.archives:
            if addon == "odoo_zetik_print_barcode":
                self.assertIn(
                    "not a screenshot of the Odoo Barcode app", _visible_text(self._page(major, addon))
                )

    def test_requirements_name_the_odoo_version_of_the_archive(self):
        for major, addon in self.archives:
            with self.subTest(version=major, addon=addon):
                requirements = dict(self._sections(major, addon))["Requirements"]
                self.assertRegex(requirements, rf"\b{major}\b")
                self.assertEqual("version 16, 17, 18 or 19" in requirements, major < 20)

    def test_odoo20_page_presents_what_the_core_module_does(self):
        if 20 not in ODOO_MODULES_BY_MAJOR:
            self.skipTest("Odoo 20.0 is not in the list of versions to release")
        sections = dict(self._sections(20, "odoo_zetik_print"))
        for title, facts in {
            "Job status and history": (
                "Completed",
                "Failed",
                "Retry prints the label if Zetik Edge never received the job",
                "Retry prints nothing and the job stays Failed",
                "print again from the document",
                "chatter",
                "shows the reason at once and keeps the failed job",
                "keeps its SSCC",
            ),
            "Routing rules": ("user", "work center", "operation type", "location", "warehouse", "rule default"),
            "Field mapping with a preview": ("Odoo field", "preview", "real record"),
            "Controlled reprints": ("supervisor", "reason", "logged", "each click prints a new label"),
            # No real printer of this kind was tested, so the page has to state the limit next to the feature.
            "Printers that do not speak ZPL": (
                "output language",
                "simulated printer",
                "status query",
                "Failed",
                "no more labels",
                "Recover",
            ),
        }.items():
            with self.subTest(section=title):
                self.assertIn(title, sections)
                for fact in facts:
                    self.assertIn(fact, sections[title])

    def test_odoo20_page_says_that_barcode_stops_at_odoo19(self):
        if 20 not in ODOO_MODULES_BY_MAJOR:
            self.skipTest("Odoo 20.0 is not in the list of versions to release")
        requirements = _visible_text(self._page(20, "odoo_zetik_print"))
        self.assertIn("Thermal Labels: Barcode module stops at Odoo 19.0", requirements)

    def test_core_page_describes_the_message_after_the_first_print(self):
        # The Odoo Apps Store wants the page to describe what the module does, and this message is about its vendor.
        for major, addon in self.archives:
            if addon == "odoo_zetik_print":
                with self.subTest(version=major):
                    text = dict(self._sections(major, addon))["One message after the first print"]
                    for fact in ("once per database", "GitHub Discussion", "oss@zetik.io", "sends nothing"):
                        self.assertIn(fact, text)

    def test_store_copy_sources_stay_out_of_the_archives(self):
        for (major, addon), files in self.archives.items():
            with self.subTest(version=major, addon=addon):
                self.assertEqual([name for name in files if name.startswith("store/")], [])


if __name__ == "__main__":
    unittest.main()
