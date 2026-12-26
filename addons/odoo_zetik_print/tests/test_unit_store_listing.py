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

TARGET_VERSIONS = (16, 17, 18, 19)
# Capture that the Odoo Apps page shows as the big screenshot, per module.
MAIN_SCREENSHOTS = {
    "odoo_zetik_print": "label_mapper_screenshot.png",
    "odoo_zetik_print_delivery": "delivery_rule_screenshot.png",
    "odoo_zetik_print_mrp": "weigh_and_label_screenshot.png",
    "odoo_zetik_print_barcode": "edge_cockpit_screenshot.png",
}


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
            for major in TARGET_VERSIONS:
                for addon in MAIN_SCREENSHOTS:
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

    def test_barcode_page_says_its_capture_is_not_the_odoo_barcode_app(self):
        for major in TARGET_VERSIONS:
            html = self.archives[major, "odoo_zetik_print_barcode"]["static/description/index.html"]
            self.assertIn(
                "not a screenshot of the Odoo Barcode app", _visible_text(html.decode("utf-8"))
            )

    def test_store_copy_sources_stay_out_of_the_archives(self):
        for (major, addon), files in self.archives.items():
            with self.subTest(version=major, addon=addon):
                self.assertEqual([name for name in files if name.startswith("store/")], [])


if __name__ == "__main__":
    unittest.main()
