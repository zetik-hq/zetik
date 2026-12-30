# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import base64
import json
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))


def _encode_pairing_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    b64 = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"ztk_pair_{b64}"


class _MockEdgeState:
    def __init__(self) -> None:
        self.api_key = "ztk_connector_erpnext_secret"
        self.webhook_secret = "whsec_erpnext_987"
        self.used_pairing_keys: set[str] = set()
        self.printed_by_key: dict[str, dict] = {}
        self.requests: list[dict] = []


def _build_handler(state: _MockEdgeState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):  # noqa: A002
            return

        def _send_json(self, status: int, body: object) -> None:
            raw = json.dumps(body).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_json(self) -> dict:
            length = int(self.headers.get("Content-Length", "0"))
            if length <= 0:
                return {}
            return json.loads(self.rfile.read(length).decode("utf-8"))

        def _authorized(self) -> bool:
            return self.headers.get("Authorization") == f"Bearer {state.api_key}"

        def do_GET(self):  # noqa: N802
            state.requests.append({"method": "GET", "path": self.path})
            if self.path in ("/healthz", "/nodes/edge-cloud-1/healthz"):
                self._send_json(200, {"status": "ok"})
                return
            if not self._authorized():
                self._send_json(401, {"error": "unauthorized", "message": "missing or invalid api key"})
                return
            if self.path in ("/api/v1/pools", "/nodes/edge-cloud-1/api/v1/pools"):
                self._send_json(200, [{"pool": {"id": "pool-dock-1", "name": "Dock 1"}}])
                return
            if self.path == "/api/v1/templates":
                self._send_json(
                    200,
                    [{"id": "tpl-dn", "slug": "delivery-label", "active_commit_id": "cmt-prod-1"}],
                )
                return
            if self.path == "/api/v1/jobs/oversized-job":
                from erpnext_zetik_print.core.client import MAX_RESPONSE_BYTES

                oversized = b"x" * (MAX_RESPONSE_BYTES + 1)
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(oversized)))
                self.end_headers()
                self.wfile.write(oversized)
                return
            self._send_json(404, {"error": "not_found", "message": "not found"})

        def do_POST(self):  # noqa: N802
            body = self._read_json()
            state.requests.append(
                {
                    "method": "POST",
                    "path": self.path,
                    "idempotency_key": self.headers.get("Idempotency-Key"),
                    "body": body,
                }
            )
            if self.path == "/api/v1/auth/pair":
                key = body.get("pairing_key", "")
                if key in state.used_pairing_keys:
                    self._send_json(401, {"error": "unauthorized", "message": "pairing key already used"})
                    return
                state.used_pairing_keys.add(key)
                self._send_json(
                    200,
                    {
                        "node_id": "edge-plant-1",
                        "edge_url": f"http://127.0.0.1:{self.server.server_address[1]}",
                        "relay_url": None,
                        "api_key": state.api_key,
                        "api_key_id": "key-erpnext-1",
                        "scope": "connector",
                        "webhook_secret": state.webhook_secret,
                    },
                )
                return

            if not self._authorized():
                self._send_json(401, {"error": "unauthorized", "message": "invalid api key"})
                return

            if self.path in ("/api/v1/print", "/api/v1/print/batch", "/nodes/edge-cloud-1/api/v1/print"):
                commit_id = body.get("template_commit_id", "")
                if commit_id == "cmt-draft-only":
                    self._send_json(
                        409,
                        {
                            "error": "conflict",
                            "message": "template commit `cmt-draft-only` is in DRAFT state; only APPROVED_PROD commits may print",
                        },
                    )
                    return

                variables = (
                    body["items"][0]["variables"]
                    if self.path.endswith("/batch")
                    else body.get("variables", {})
                )
                if not variables.get("item_code"):
                    self._send_json(
                        400,
                        {
                            "error": "bad_request",
                            "message": "required template variable `item_code` was not provided",
                        },
                    )
                    return

                # zetik-edge ignores a header value that is not printable ASCII, so it finds no key.
                idem = self.headers.get("Idempotency-Key") or ""
                if not idem or not all(" " <= ch <= "~" for ch in idem):
                    self._send_json(400, {"error": "bad_request", "message": "missing Idempotency-Key"})
                    return
                if idem in state.printed_by_key:
                    cached = dict(state.printed_by_key[idem])
                    cached["deduplicated"] = True
                    self._send_json(200, cached)
                    return

                total = len(body["items"]) if self.path.endswith("/batch") else int(body.get("quantity", 1))
                resp = {
                    "job_id": f"job-{len(state.printed_by_key) + 1}",
                    "status": "COMPLETED",
                    "deduplicated": False,
                    "total_labels": total,
                }
                state.printed_by_key[idem] = resp
                self._send_json(200, resp)
                return

            self._send_json(404, {"error": "not_found", "message": "not found"})

    return Handler


class TestClientAndDispatch(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.state = _MockEdgeState()
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), _build_handler(cls.state))
        cls.port = cls.server.server_address[1]
        cls.base_url = f"http://127.0.0.1:{cls.port}"
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.server.shutdown()
        cls.server.server_close()

    def test_one_click_pair_and_replay_rejected(self):
        from erpnext_zetik_print.core.client import ZetikEdgeClient
        from erpnext_zetik_print.core.errors import ZetikAuthError

        key = _encode_pairing_key({"edge_url": self.base_url, "node_id": "edge-plant-1", "token": "tok-1"})
        paired = ZetikEdgeClient.pair(key, connector_name="erpnext-prod")
        self.assertEqual(paired.scope, "connector")
        self.assertEqual(paired.api_key, self.state.api_key)
        self.assertEqual(paired.webhook_secret, self.state.webhook_secret)

        with self.assertRaises(ZetikAuthError):
            ZetikEdgeClient.pair(key, connector_name="erpnext-prod")

    def test_dispatch_single_and_batch_with_idempotency_and_cloud_relay(self):
        from erpnext_zetik_print.core.client import ZetikEdgeClient
        from erpnext_zetik_print.core.dispatch import dispatch_document_print
        from erpnext_zetik_print.core.mapping import DocTypePrintRule

        client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.api_key,
            node_id="edge-plant-1",
        )
        self.assertNotIn(self.state.api_key, repr(client))

        dn_doc = {
            "name": "MAT-DN-2026-0042",
            "customer": "Acme Corp",
            "posting_date": "2026-12-14",
            "items": [
                {"item_code": "SKU-A", "item_name": "Part A", "qty": 2},
                {"item_code": "SKU-B", "item_name": "Part B", "qty": 1},
            ],
        }
        rule = DocTypePrintRule(
            doctype="Delivery Note",
            pool_id="pool-dock-1",
            template_commit_id="cmt-prod-1",
        )

        first = dispatch_document_print(
            client,
            site_name="plant1.local",
            doctype="Delivery Note",
            doc=dn_doc,
            rule=rule,
            trigger="on_submit",
        )
        self.assertFalse(first["deduplicated"])
        self.assertEqual(first["total_labels"], 2)
        self.assertEqual(
            first["idempotency_key"],
            "erpnext:plant1.local:Delivery_Note:MAT-DN-2026-0042:on_submit:v1",
        )

        # Retry with the same key deduplicates cleanly.
        retry = dispatch_document_print(
            client,
            site_name="plant1.local",
            doctype="Delivery Note",
            doc=dn_doc,
            rule=rule,
            trigger="on_submit",
        )
        self.assertTrue(retry["deduplicated"])
        self.assertEqual(retry["job_id"], first["job_id"])

        # Cloud relay routing works via /nodes/{node_id}/...
        relay_client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.api_key,
            connection_mode="cloud_relay",
            node_id="edge-cloud-1",
            relay_url=self.base_url,
        )
        self.assertEqual(relay_client.healthz()["status"], "ok")
        self.assertEqual(relay_client.list_pools()[0]["pool"]["id"], "pool-dock-1")

    def test_dispatch_surfaces_variable_contract_and_approved_prod_errors(self):
        from erpnext_zetik_print.core.client import ZetikEdgeClient
        from erpnext_zetik_print.core.dispatch import dispatch_document_print
        from erpnext_zetik_print.core.errors import (
            ZetikTemplateLifecycleError,
            ZetikVariableContractError,
        )
        from erpnext_zetik_print.core.mapping import DocTypePrintRule

        client = ZetikEdgeClient(base_url=self.base_url, api_key=self.state.api_key)

        with self.assertRaises(ZetikTemplateLifecycleError) as lc_ctx:
            dispatch_document_print(
                client,
                site_name="plant1.local",
                doctype="Item",
                doc={"name": "SKU-1", "item_code": "SKU-1", "item_name": "Widget"},
                rule=DocTypePrintRule(
                    doctype="Item",
                    pool_id="pool-dock-1",
                    template_commit_id="cmt-draft-only",
                ),
                trigger="manual",
            )
        self.assertIn("APPROVED_PROD", str(lc_ctx.exception))

        with self.assertRaises(ZetikVariableContractError) as vc_ctx:
            dispatch_document_print(
                client,
                site_name="plant1.local",
                doctype="Item",
                doc={"name": "SKU-EMPTY", "item_code": "", "item_name": "Widget"},
                rule=DocTypePrintRule(
                    doctype="Item",
                    pool_id="pool-dock-1",
                    template_commit_id="cmt-prod-1",
                ),
                trigger="manual",
            )
        self.assertIn("item_code", str(vc_ctx.exception))

    def test_response_size_cap_accepts_exact_limit_and_rejects_one_byte_over(self):
        import io

        from erpnext_zetik_print.core.client import (
            MAX_RESPONSE_BYTES,
            ZetikEdgeClient,
            _read_bounded,
        )
        from erpnext_zetik_print.core.errors import ZetikTransportError

        # Exact limit is accepted.
        exact = _read_bounded(io.BytesIO(b"a" * 64), limit=64)
        self.assertEqual(len(exact), 64)

        # One byte over the limit is rejected with ZetikTransportError.
        with self.assertRaises(ZetikTransportError):
            _read_bounded(io.BytesIO(b"a" * 65), limit=64)

        # End-to-end HTTP seam: MAX_RESPONSE_BYTES + 1 body is rejected.
        client = ZetikEdgeClient(base_url=self.base_url, api_key=self.state.api_key)
        with self.assertRaises(ZetikTransportError) as err_ctx:
            client.get_job("oversized-job")
        self.assertIn(str(MAX_RESPONSE_BYTES), str(err_ctx.exception))


if __name__ == "__main__":
    unittest.main()
