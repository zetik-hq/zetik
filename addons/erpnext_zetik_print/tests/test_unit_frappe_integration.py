# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import base64
import importlib
import json
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))

from tests.frappe_stub import (  # noqa: E402
    FrappePermissionError,
    FrappeValidationError,
    StubDocument,
    install_frappe_stub,
    uninstall_frappe_stub,
)


def _encode_pairing_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    b64 = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"ztk_pair_{b64}"


class _StubServerState:
    def __init__(self) -> None:
        self.api_key = "ztk_connector_frappe_key"
        self.webhook_secret = "whsec_frappe_secret"
        self.jobs: list[dict] = []


def _make_server_handler(state: _StubServerState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):  # noqa: A002
            return

        def _send_json(self, code: int, payload: object) -> None:
            raw = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_json(self) -> dict:
            length = int(self.headers.get("Content-Length", "0"))
            return json.loads(self.rfile.read(length).decode("utf-8")) if length > 0 else {}

        def _auth(self) -> bool:
            return self.headers.get("Authorization") == f"Bearer {state.api_key}"

        def do_GET(self):  # noqa: N802
            if self.path == "/healthz":
                self._send_json(200, {"status": "ok"})
                return
            if not self._auth():
                self._send_json(401, {"error": "unauthorized", "message": "bad key"})
                return
            if self.path == "/api/v1/pools":
                self._send_json(200, [{"pool": {"id": "pool-a", "name": "Dock A"}}])
                return
            if self.path == "/api/v1/templates":
                self._send_json(200, [{"id": "tpl-1", "active_commit_id": "cmt-prod-1"}])
                return
            self._send_json(404, {"error": "not_found", "message": "not found"})

        def do_POST(self):  # noqa: N802
            body = self._read_json()
            if self.path == "/api/v1/auth/pair":
                self._send_json(
                    200,
                    {
                        "node_id": "edge-frappe-1",
                        "edge_url": f"http://127.0.0.1:{self.server.server_address[1]}",
                        "relay_url": None,
                        "api_key": state.api_key,
                        "api_key_id": "key-frappe-1",
                        "scope": "connector",
                        "webhook_secret": state.webhook_secret,
                    },
                )
                return
            if not self._auth():
                self._send_json(401, {"error": "unauthorized", "message": "bad key"})
                return
            if self.path in ("/api/v1/print", "/api/v1/print/batch"):
                if body.get("template_commit_id") == "cmt-draft":
                    self._send_json(
                        409,
                        {
                            "error": "conflict",
                            "message": "commit cmt-draft is DRAFT; only APPROVED_PROD allowed",
                        },
                    )
                    return
                state.jobs.append(
                    {"path": self.path, "idem": self.headers.get("Idempotency-Key"), "body": body}
                )
                total = len(body["items"]) if self.path.endswith("/batch") else 1
                self._send_json(
                    200,
                    {
                        "job_id": f"job-{len(state.jobs)}",
                        "status": "COMPLETED",
                        "deduplicated": False,
                        "total_labels": total,
                    },
                )
                return
            self._send_json(404, {"error": "not_found", "message": "not found"})

    return Handler


class TestFrappeIntegration(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.state = _StubServerState()
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), _make_server_handler(cls.state))
        cls.base_url = f"http://127.0.0.1:{cls.server.server_address[1]}"
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self) -> None:
        self.state.jobs.clear()
        self.frappe = install_frappe_stub()

    def tearDown(self) -> None:
        for mod_name in list(sys.modules):
            if mod_name.startswith("erpnext_zetik_print.api") or mod_name.startswith(
                "erpnext_zetik_print.events"
            ):
                sys.modules.pop(mod_name, None)
        uninstall_frappe_stub()

    def test_whitelisted_pair_test_connection_and_manual_print(self):
        import erpnext_zetik_print.api as api

        self.assertTrue(getattr(api.pair_with_edge, "_is_whitelisted", False))
        self.assertTrue(getattr(api.test_connection, "_is_whitelisted", False))
        self.assertTrue(getattr(api.print_document, "_is_whitelisted", False))

        pairing_key = _encode_pairing_key(
            {"edge_url": self.base_url, "node_id": "edge-frappe-1", "token": "tok-1"}
        )
        paired = api.pair_with_edge(pairing_key)
        self.assertEqual(paired["node_id"], "edge-frappe-1")
        self.assertEqual(paired["scope"], "connector")

        settings = self.frappe.get_single("Zetik Print Settings")
        self.assertEqual(settings.get_password("api_key"), self.state.api_key)
        self.assertEqual(settings.get_password("webhook_secret"), self.state.webhook_secret)
        self.assertEqual(settings.pairing_key, "")

        settings.default_pool_id = "pool-a"
        conn = api.test_connection()
        self.assertTrue(conn["ok"])
        self.assertEqual(conn["pool_count"], 1)

        self.frappe._docs[("Item", "SKU-42")] = StubDocument(
            "Item",
            "SKU-42",
            {"item_code": "SKU-42", "item_name": "Sensor", "item_group": "Parts", "stock_uom": "Nos"},
        )
        printed = api.print_document("Item", "SKU-42")
        self.assertEqual(printed["status"], "COMPLETED")
        self.assertEqual(printed["total_labels"], 1)

        # APPROVED_PROD error surfaces explicitly via frappe.throw with actionable hint.
        with self.assertRaises(FrappeValidationError) as err_ctx:
            api.print_document("Item", "SKU-42", template_commit_id="cmt-draft")
        self.assertIn("APPROVED_PROD", str(err_ctx.exception))

    def test_whitelisted_endpoints_enforce_frappe_permissions(self):
        import erpnext_zetik_print.api as api

        settings = self.frappe.get_single("Zetik Print Settings")
        settings.edge_url = self.base_url
        settings.connection_mode = "lan"
        settings.node_id = "edge-frappe-1"
        settings.api_key = self.state.api_key
        settings.default_pool_id = "pool-a"
        self.frappe._docs[("Item", "SKU-42")] = StubDocument(
            "Item",
            "SKU-42",
            {"item_code": "SKU-42", "item_name": "Sensor"},
        )

        # Deny write on Zetik Print Settings -> pair_with_edge must reject without saving.
        self.frappe._denied_permissions.add(("Zetik Print Settings", "write"))
        pairing_key = _encode_pairing_key(
            {"edge_url": self.base_url, "node_id": "edge-frappe-1", "token": "tok-unauth"}
        )
        saves_before = settings.saved_count
        with self.assertRaises(FrappePermissionError):
            api.pair_with_edge(pairing_key)
        self.assertEqual(settings.saved_count, saves_before)

        # Deny read on Zetik Print Settings -> test_connection, list_pools, list_templates must reject.
        self.frappe._denied_permissions.add(("Zetik Print Settings", "read"))
        for fn in (api.test_connection, api.list_pools, api.list_templates):
            with self.subTest(endpoint=fn.__name__):
                with self.assertRaises(FrappePermissionError):
                    fn()

        # Deny read on Item -> print_document must reject without dispatching any print job.
        self.frappe._denied_permissions.add(("Item", "read"))
        jobs_before = len(self.state.jobs)
        with self.assertRaises(FrappePermissionError):
            api.print_document("Item", "SKU-42")
        self.assertEqual(len(self.state.jobs), jobs_before)

    def test_all_hooks_doc_events_resolve_and_respect_auto_print_toggle(self):
        import erpnext_zetik_print.hooks as hooks

        settings = self.frappe.get_single("Zetik Print Settings")
        settings.edge_url = self.base_url
        settings.connection_mode = "lan"
        settings.node_id = "edge-frappe-1"
        settings.api_key = self.state.api_key
        settings.default_pool_id = "pool-a"
        settings.auto_print_enabled = 0

        sample_docs = {
            "Delivery Note": StubDocument(
                "Delivery Note", "DN-1", {"customer": "Acme", "items": [{"item_code": "A", "qty": 1}]}
            ),
            "Stock Entry": StubDocument(
                "Stock Entry",
                "STE-1",
                {"stock_entry_type": "Material Receipt", "items": [{"item_code": "A", "qty": 1}]},
            ),
            "Purchase Receipt": StubDocument(
                "Purchase Receipt", "PR-1", {"supplier": "Sup", "items": [{"item_code": "A", "qty": 1}]}
            ),
            "Work Order": StubDocument("Work Order", "WO-1", {"production_item": "A", "qty": 5}),
            "Batch": StubDocument("Batch", "BATCH-1", {"item": "A", "batch_qty": 10}),
            "Serial No": StubDocument("Serial No", "SN-1", {"item_code": "A"}),
            "Item": StubDocument("Item", "ITEM-1", {"item_code": "A", "item_name": "Part A"}),
        }

        # With auto_print_enabled = 0, no jobs are dispatched.
        for doctype, event_map in hooks.doc_events.items():
            for method_name, dotted_path in event_map.items():
                mod_path, fn_name = dotted_path.rsplit(".", 1)
                fn = getattr(importlib.import_module(mod_path), fn_name)
                fn(sample_docs[doctype], method_name)
        self.assertEqual(len(self.state.jobs), 0)

        # With auto_print_enabled = 1, all 7 DocType hooks dispatch cleanly.
        settings.auto_print_enabled = 1
        for doctype, event_map in hooks.doc_events.items():
            for method_name, dotted_path in event_map.items():
                mod_path, fn_name = dotted_path.rsplit(".", 1)
                fn = getattr(importlib.import_module(mod_path), fn_name)
                fn(sample_docs[doctype], method_name)
        self.assertEqual(len(self.state.jobs), 7)


if __name__ == "__main__":
    unittest.main()
