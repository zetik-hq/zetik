# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import ast
import re
import unittest
from pathlib import Path

from addons.odoo_zetik_print.core.first_print import is_completed_print

ADDON_ROOT = Path(__file__).resolve().parent.parent
PYTHON_NETWORK_MODULES = {"aiohttp", "http", "httpx", "requests", "smtplib", "socket", "urllib", "urllib3"}
JS_NETWORK_CALL = re.compile(r"\b(fetch|XMLHttpRequest|sendBeacon|WebSocket|EventSource|Image)\b")


class TestCompletedPrint(unittest.TestCase):
    def test_a_job_that_edge_completed_counts(self):
        # The answer of zetik-edge to POST /v1/print.
        self.assertTrue(is_completed_print({"job_id": "j-1", "status": "COMPLETED", "deduplicated": False}))
        # The status that a `job_completed` webhook stands for.
        self.assertTrue(is_completed_print({"status": "completed"}))

    def test_a_queued_failed_or_deduplicated_job_does_not_count(self):
        for response in (
            {"status": "QUEUED"},
            {"status": "FAILED"},
            {"status": "PAUSED"},
            {"status": "COMPLETED", "deduplicated": True},
            {"status": None},
            {},
        ):
            with self.subTest(response=response):
                self.assertFalse(is_completed_print(response))


class TestNoNewOutboundRequest(unittest.TestCase):
    """The message sends nothing: only the calls to the paired Zetik Edge node leave Odoo or the browser."""

    def test_only_the_edge_client_opens_a_connection_from_odoo(self):
        callers = set()
        for path in ADDON_ROOT.rglob("*.py"):
            name = path.relative_to(ADDON_ROOT).as_posix()
            if name.startswith("tests/"):
                continue
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
                if isinstance(node, ast.Import):
                    modules = {alias.name for alias in node.names}
                elif isinstance(node, ast.ImportFrom) and not node.level:
                    modules = {node.module}
                else:
                    continue
                # `urllib.parse` reads an address and opens nothing.
                if any(m.split(".")[0] in PYTHON_NETWORK_MODULES for m in modules - {"urllib.parse"}):
                    callers.add(name)
        self.assertEqual(callers, {"core/zetik_client.py"})

    def test_only_the_lan_fallback_opens_a_connection_from_the_browser(self):
        scripts = (ADDON_ROOT / "static" / "src").rglob("*.js")
        callers = {
            path.relative_to(ADDON_ROOT).as_posix()
            for path in scripts
            if JS_NETWORK_CALL.search(path.read_text(encoding="utf-8"))
        }
        self.assertEqual(callers, {"static/src/core/lan_fallback_logic.js"})


if __name__ == "__main__":
    unittest.main()
