# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import threading
import unittest

from addons.odoo_zetik_print.core.pairing import PAIRING_KEY_PREFIX
from addons.odoo_zetik_print.core.zetik_client import (
    ZetikApiError,
    ZetikAuthError,
    ZetikClientError,
    ZetikEdgeClient,
    ZetikTransportError,
)

with open(
    os.path.join(os.path.dirname(__file__), "fixtures", "edge_pools_response.json"),
    encoding="utf-8",
) as _pools_file:
    EDGE_POOLS_RESPONSE = json.load(_pools_file)


def _encode_pairing_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    b64 = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"{PAIRING_KEY_PREFIX}{b64}"


class _StubEdgeState:
    def __init__(self) -> None:
        self.requests: list[dict] = []
        self.expected_api_key = "ztk_connector_secret_123"
        self.paired_tokens: set[str] = set()
        self.printed_keys: dict[str, dict] = {}
        # Status and raw body of the next answers, by path.
        self.raw_answers: dict[str, tuple[int, bytes]] = {}


def _make_handler(state: _StubEdgeState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):  # noqa: A002
            return

        def _send_json(self, code: int, payload):
            self._send_raw(code, json.dumps(payload).encode("utf-8"))

        def _send_raw(self, code: int, body: bytes):
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _read_json(self):
            length = int(self.headers.get("Content-Length", "0"))
            if length == 0:
                return {}
            return json.loads(self.rfile.read(length).decode("utf-8"))

        def _check_auth(self) -> bool:
            return self.headers.get("Authorization") == f"Bearer {state.expected_api_key}"

        def do_GET(self):  # noqa: N802
            state.requests.append(
                {
                    "method": "GET",
                    "path": self.path,
                    "auth": self.headers.get("Authorization"),
                }
            )
            if self.path in state.raw_answers:
                self._send_raw(*state.raw_answers[self.path])
                return
            if not self._check_auth():
                self._send_json(401, {"error": "unauthorized"})
                return

            if self.path in ("/api/v1/pools", "/nodes/edge-cloud-1/api/v1/pools"):
                self._send_json(200, EDGE_POOLS_RESPONSE)
                return

            if self.path == "/api/v1/templates":
                self._send_json(
                    200,
                    [
                        {
                            "id": "tpl-receipt-01",
                            "slug": "receipt-label",
                            "name": "Receipt Identification",
                            "active_commit_id": "commit-abc",
                        }
                    ],
                )
                return

            if self.path == "/api/v1/templates/tpl-receipt-01/schema":
                self._send_json(
                    200,
                    {
                        "template_id": "tpl-receipt-01",
                        "slug": "receipt-label",
                        "name": "Receipt Identification",
                        "active_commit_id": "commit-abc",
                        "ir_version": "1.0",
                        "canvas": {"width_um": 100000, "height_um": 150000, "gap_um": 3000},
                        "supported_dpi": [203, 300, 600],
                        "variables": [{"name": "sku", "type": "string", "required": True}],
                        "computed": [],
                    },
                )
                return

            if self.path in (
                "/api/v1/scales/scale-line-1/weight",
                "/nodes/edge-cloud-1/api/v1/scales/scale-line-1/weight",
            ):
                self._send_json(
                    200,
                    {
                        "scale_id": "scale-line-1",
                        "weight_mg": 1250500,
                        "unit": "mg",
                        "stable": True,
                        "tare_mg": 250000,
                        "timestamp_utc": "2026-12-08T12:00:00Z",
                    },
                )
                return

            if self.path == "/api/v1/scales/scale-float-bug/weight":
                self._send_json(
                    200,
                    {
                        "scale_id": "scale-float-bug",
                        "weight_mg": 1250.5,
                        "unit": "mg",
                        "stable": True,
                        "tare_mg": 0,
                        "timestamp_utc": "2026-12-08T12:00:00Z",
                    },
                )
                return

            if self.path == "/api/v1/webhooks/odoo":
                self._send_json(
                    200,
                    {
                        "id": "wh-odoo",
                        "callback_url": "https://odoo.example.com/zetik/webhook/event",
                        "allowed_origins": ["https://odoo.example.com"],
                        "enabled": True,
                        "events": ["printer_faulted", "failover_triggered", "wear_alert", "job_completed"],
                    },
                )
                return

            self._send_json(404, {"error": "not found"})

        def do_PUT(self):  # noqa: N802
            body = self._read_json()
            state.requests.append({"method": "PUT", "path": self.path, "body": body})
            if not self._check_auth():
                self._send_json(401, {"error": "unauthorized"})
                return
            if self.path == "/api/v1/webhooks/odoo":
                self._send_json(
                    200,
                    {
                        "id": "wh-odoo",
                        "callback_url": body.get("callback_url"),
                        "allowed_origins": body.get("allowed_origins") or [],
                        "enabled": bool(body.get("enabled", True)),
                        "events": ["printer_faulted", "failover_triggered", "wear_alert", "job_completed"],
                    },
                )
                return
            self._send_json(404, {"error": "not found"})

        def do_POST(self):  # noqa: N802
            body = self._read_json()
            state.requests.append(
                {
                    "method": "POST",
                    "path": self.path,
                    "auth": self.headers.get("Authorization"),
                    "idempotency_key": self.headers.get("Idempotency-Key"),
                    "body": body,
                }
            )

            if self.path == "/api/v1/auth/pair":
                pairing_key = body.get("pairing_key", "")
                if pairing_key in state.paired_tokens:
                    self._send_json(401, {"error": "pairing token already used"})
                    return
                state.paired_tokens.add(pairing_key)
                self._send_json(
                    200,
                    {
                        "node_id": "edge-lan-01",
                        "edge_url": body.get("edge_url", "http://127.0.0.1:4175"),
                        "relay_url": None,
                        "api_key": state.expected_api_key,
                        "api_key_id": "key-01",
                        "scope": "connector",
                        "webhook_secret": "whsec_secret_456",
                    },
                )
                return

            if not self._check_auth():
                self._send_json(401, {"error": "unauthorized"})
                return

            if self.path in ("/api/v1/print", "/api/v1/print/batch"):
                idem = self.headers.get("Idempotency-Key")
                if not idem:
                    self._send_json(400, {"error": "missing Idempotency-Key"})
                    return
                if idem in state.printed_keys:
                    resp = dict(state.printed_keys[idem])
                    resp["deduplicated"] = True
                    self._send_json(200, resp)
                    return
                total = len(body.get("items", [])) if self.path.endswith("/batch") else body.get("quantity", 1)
                resp = {
                    "job_id": f"job-{len(state.printed_keys) + 1}",
                    "status": "COMPLETED",
                    "deduplicated": False,
                    "total_labels": total,
                    "printed_by_printer": {"zebra-01": total},
                    "failovers": [],
                    "wear_alerts": [],
                }
                state.printed_keys[idem] = resp
                self._send_json(200, resp)
                return

            if self.path == "/api/v1/sscc/allocate":
                if "sscc" in body:
                    self._send_json(
                        200,
                        {
                            "mode": "validated",
                            "sscc": body["sscc"],
                            "ssccs": [body["sscc"]],
                            "extension_digit": int(body["sscc"][0]),
                            "check_digit": int(body["sscc"][17]),
                            "valid": True,
                        },
                    )
                    return
                self._send_json(
                    200,
                    {
                        "mode": "allocated",
                        "sscc": "306141411234567891",
                        "ssccs": ["306141411234567891"],
                        "pool_id": body.get("pool_id") or "sscc-default",
                        "lease_id": "lease-99",
                        "extension_digit": int(body.get("extension_digit", 3)),
                        "company_prefix": body.get("company_prefix") or "0614141",
                        "serial_reference": "123456789",
                        "check_digit": 1,
                        "valid": True,
                    },
                )
                return

            self._send_json(404, {"error": "not found"})

    return Handler


class TestZetikEdgeClient(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.state = _StubEdgeState()
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), _make_handler(cls.state))
        cls.port = cls.server.server_address[1]
        cls.base_url = f"http://127.0.0.1:{cls.port}"
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()

    def test_one_click_pairing_and_replay_rejection(self):
        pairing_key = _encode_pairing_key(
            {
                "edge_url": self.base_url,
                "node_id": "edge-lan-01",
                "token": "tok-once-123",
            }
        )
        exchanged = ZetikEdgeClient.pair(pairing_key, connector_name="odoo-prod")
        self.assertEqual(exchanged["scope"], "connector")
        self.assertEqual(exchanged["api_key"], self.state.expected_api_key)
        self.assertEqual(exchanged["webhook_secret"], "whsec_secret_456")

        with self.assertRaises(ZetikAuthError):
            ZetikEdgeClient.pair(pairing_key, connector_name="odoo-prod")

    def test_lan_and_cloud_relay_sync_and_idempotent_print(self):
        client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="lan",
            node_id="edge-lan-01",
        )
        self.assertNotIn(self.state.expected_api_key, repr(client))

        pools = client.list_pools()
        self.assertEqual(pools[0]["pool"]["id"], "pool-dock-a")

        templates = client.list_templates()
        self.assertEqual(templates[0]["id"], "tpl-receipt-01")
        schema = client.get_template_schema("tpl-receipt-01")
        self.assertEqual(schema["variables"][0]["name"], "sku")

        idem_key = "odoo:prod:stock.picking:42:rule:7:v1"
        first = client.print_batch(
            pool_id="pool-dock-a",
            idempotency_key=idem_key,
            template_commit_id="commit-abc",
            items=[{"variables": {"sku": "A"}}, {"variables": {"sku": "B"}}],
        )
        self.assertFalse(first["deduplicated"])
        self.assertEqual(first["total_labels"], 2)

        retry = client.print_batch(
            pool_id="pool-dock-a",
            idempotency_key=idem_key,
            template_commit_id="commit-abc",
            items=[{"variables": {"sku": "A"}}, {"variables": {"sku": "B"}}],
        )
        self.assertTrue(retry["deduplicated"])
        self.assertEqual(retry["job_id"], first["job_id"])

        # Cloud relay mode routes through /nodes/{node_id}/api/v1/...
        relay_client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="cloud_relay",
            node_id="edge-cloud-1",
            relay_url=self.base_url,
        )
        relay_pools = relay_client.list_pools()
        self.assertEqual(relay_pools[0]["pool"]["id"], "pool-dock-a")

    def test_auth_error_and_transport_error_mapping(self):
        bad_auth = ZetikEdgeClient(base_url=self.base_url, api_key="ztk_wrong")
        with self.assertRaises(ZetikAuthError):
            bad_auth.list_pools()

        offline = ZetikEdgeClient(
            base_url="http://127.0.0.1:1",
            api_key=self.state.expected_api_key,
            timeout=(0.5, 0.5),
        )
        with self.assertRaises(ZetikTransportError):
            offline.list_pools()

        good = ZetikEdgeClient(base_url=self.base_url, api_key=self.state.expected_api_key)
        with self.assertRaises(ZetikApiError):
            good.get_template_schema("nonexistent")

    def test_an_error_shows_the_sentence_of_zetik_edge(self):
        sentence = "bad request: invalid character ` ` at position 4 for AI `420` (expected CSET 82)"
        for body, expected in (
            ({"error": "bad_request", "message": sentence}, sentence),
            ({"error": "bad_request"}, "bad_request"),
            ({"error": "bad_request", "message": ""}, "bad_request"),
            ({"error": "bad_request", "message": {"text": sentence}}, "bad_request"),
        ):
            with self.subTest(body=body):
                raw = json.dumps(body).encode("utf-8")
                self.assertEqual(self._refusal(400, raw), f"HTTP 400: {expected}")
                self.assertEqual(self._refusal(401, raw), expected)
                self.assertEqual(self._refusal(403, raw), expected)

    def test_an_error_without_a_reason_shows_the_http_status(self):
        for raw in (b"", b"{}", b'{"detail": 1}', b'{"error": {"code": 7}}', b"[]"):
            with self.subTest(raw=raw):
                self.assertEqual(self._refusal(503, raw), "HTTP 503: Service Unavailable")
                self.assertEqual(self._refusal(401, raw), "HTTP 401")

    def test_an_error_that_is_not_json_shows_its_text(self):
        self.assertEqual(self._refusal(502, b"upstream is down\n"), "HTTP 502: upstream is down")
        self.assertEqual(self._refusal(403, b"blocked by the proxy"), "blocked by the proxy")

    def _refusal(self, status: int, raw: bytes) -> str:
        """The text of the error that the client raises for this answer of zetik-edge."""
        self.state.raw_answers["/api/v1/templates"] = (status, raw)
        self.addCleanup(self.state.raw_answers.clear)
        client = ZetikEdgeClient(base_url=self.base_url, api_key=self.state.expected_api_key)
        with self.assertRaises(ZetikAuthError if status in (401, 403) else ZetikApiError) as caught:
            client.list_templates()
        if status not in (401, 403):
            self.assertEqual(caught.exception.status_code, status)
        return str(caught.exception)

    def test_read_scale_weight_enforces_integer_mg_and_validates_scale_id(self):
        client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="lan",
            node_id="edge-lan-01",
        )
        reading = client.read_scale_weight("scale-line-1")
        self.assertEqual(reading["scale_id"], "scale-line-1")
        self.assertIs(type(reading["weight_mg"]), int)
        self.assertEqual(reading["weight_mg"], 1250500)
        self.assertIs(type(reading["tare_mg"]), int)
        self.assertEqual(reading["tare_mg"], 250000)
        self.assertTrue(reading["stable"])
        self.assertEqual(reading["unit"], "mg")

        relay_client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="cloud_relay",
            node_id="edge-cloud-1",
            relay_url=self.base_url,
        )
        relay_reading = relay_client.read_scale_weight("scale-line-1")
        self.assertEqual(relay_reading["weight_mg"], 1250500)

        for bad_id in ("", "   ", "../etc/passwd", "scale with spaces", "a" * 65):
            with self.subTest(scale_id=bad_id):
                with self.assertRaises(ZetikClientError):
                    client.read_scale_weight(bad_id)

        with self.assertRaises(ZetikClientError):
            client.read_scale_weight("scale-float-bug")

    def test_sscc_webhook_and_presuffixed_relay_url(self):
        client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="lan",
            node_id="edge-lan-01",
        )
        allocated = client.allocate_sscc(pool_id="sscc-dock-a", extension_digit=3, company_prefix="0614141")
        self.assertEqual(allocated["mode"], "allocated")
        self.assertEqual(allocated["sscc"], "306141411234567891")

        validated = client.validate_sscc("306141411234567891")
        self.assertEqual(validated["mode"], "validated")
        self.assertTrue(validated["valid"])

        registered = client.register_odoo_webhook(
            callback_url="https://odoo.example.com/zetik/webhook/event",
            allowed_origins=["https://odoo.example.com"],
            enabled=True,
            webhook_secret="whsec_abc",
        )
        self.assertEqual(registered["callback_url"], "https://odoo.example.com/zetik/webhook/event")
        fetched = client.get_odoo_webhook()
        self.assertTrue(fetched["enabled"])

        # Cloud relay_url that already ends with /nodes/{node_id} must not double-append.
        presuffixed = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="cloud_relay",
            node_id="edge-cloud-1",
            relay_url=f"{self.base_url}/nodes/edge-cloud-1",
        )
        self.assertEqual(presuffixed.endpoint_root, f"{self.base_url}/nodes/edge-cloud-1")
        self.assertEqual(presuffixed.list_pools()[0]["pool"]["id"], "pool-dock-a")

    def test_print_single_and_batch_forward_reprint_metadata(self):
        client = ZetikEdgeClient(
            base_url=self.base_url,
            api_key=self.state.expected_api_key,
            connection_mode="lan",
            node_id="edge-lan-01",
        )
        client.print_single(
            pool_id="pool-dock-a",
            idempotency_key="odoo:db:stock.picking:99:reprint:1",
            variables={"sku": "SKU-1"},
            reprint_reason="Damaged Label: torn on conveyor",
            reprint_operator="Alice Supervisor",
        )
        single_req = self.state.requests[-1]
        self.assertEqual(single_req["path"], "/api/v1/print")
        self.assertEqual(single_req["body"]["reprint_reason"], "Damaged Label: torn on conveyor")
        self.assertEqual(single_req["body"]["reprint_operator"], "Alice Supervisor")

        client.print_batch(
            pool_id="pool-dock-a",
            idempotency_key="odoo:db:stock.picking:100:reprint:1",
            items=[{"variables": {"sku": "SKU-1"}}, {"variables": {"sku": "SKU-2"}}],
            reprint_reason="Smudged Barcode",
            reprint_operator="Bob Supervisor",
        )
        batch_req = self.state.requests[-1]
        self.assertEqual(batch_req["path"], "/api/v1/print/batch")
        self.assertEqual(batch_req["body"]["reprint_reason"], "Smudged Barcode")
        self.assertEqual(batch_req["body"]["reprint_operator"], "Bob Supervisor")


if __name__ == "__main__":
    unittest.main()
