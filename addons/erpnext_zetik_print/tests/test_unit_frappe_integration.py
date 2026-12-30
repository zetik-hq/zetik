# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import base64
import importlib
import json
import socket
import sys
import threading
import unittest
from datetime import datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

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

# Seconds, in the test where the answer never comes.
CLIENT_TIMEOUT = 0.3


def _encode_pairing_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    b64 = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"ztk_pair_{b64}"


class _StubServerState:
    def __init__(self) -> None:
        self.api_key = "ztk_connector_frappe_key"
        self.webhook_secret = "whsec_frappe_secret"
        self.reset()

    def reset(self) -> None:
        # `jobs` holds one entry per new Idempotency-Key, `stored` the answer zetik-edge keeps for it.
        self.jobs: list[dict] = []
        self.stored: dict[str, dict] = {}
        self.labels_out = 0
        self.print_requests = 0
        # How the next new job ends: "COMPLETED", "FAILED", "PAUSED" or "DISPATCHING".
        self.job_status = "COMPLETED"
        # What zetik-edge sends back for the next new job: "job", "http_503", "nothing", "cut", "late",
        # "not_a_job" or "job_without_status".
        self.answer = "job"
        # A "late" answer waits for this, so it can never arrive before the client times out.
        self.client_gave_up = threading.Event()

    def printer_fails_after_the_label(self) -> None:
        """The label comes out, the printer stops answering, and zetik-edge reports a 503."""
        self.job_status = "FAILED"
        self.answer = "http_503"

    def printer_is_back(self) -> None:
        self.job_status = "COMPLETED"
        self.answer = "job"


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
                state.print_requests += 1
                idem = self.headers.get("Idempotency-Key") or ""
                # zetik-edge ignores a header value that is not printable ASCII, so it finds no key.
                if not idem or not all(" " <= ch <= "~" for ch in idem):
                    self._send_json(
                        400,
                        {
                            "error": "bad_request",
                            "message": "missing Idempotency-Key header or JSON idempotency_key field",
                        },
                    )
                    return
                known = state.stored.get(idem)
                if known is not None:
                    # zetik-edge replays the stored job whatever its status, and refuses other data.
                    if known["body"] != body:
                        self._send_json(
                            409,
                            {"error": "conflict", "message": f"Idempotency-Key `{idem}` already bound"},
                        )
                        return
                    self._send_json(200, {**known["job"], "deduplicated": True})
                    return
                state.jobs.append({"path": self.path, "idem": idem, "body": body})
                total = len(body["items"]) if self.path.endswith("/batch") else 1
                job = {
                    "job_id": f"job-{len(state.jobs)}",
                    "status": state.job_status,
                    "deduplicated": False,
                    "total_labels": total,
                }
                state.stored[idem] = {"body": body, "job": job}
                if state.job_status in ("COMPLETED", "FAILED"):
                    state.labels_out += total
                if state.answer == "http_503":
                    self._send_json(
                        503,
                        {
                            "error": "service_unavailable",
                            "message": "all printers in pool 'pool-a' are unavailable",
                        },
                    )
                elif state.answer == "nothing":
                    self.close_connection = True
                elif state.answer == "cut":
                    self.send_response(201)
                    self.send_header("Transfer-Encoding", "chunked")
                    self.end_headers()
                    self.wfile.write(b'40\r\n{"job_id":')
                    self.close_connection = True
                elif state.answer == "late":
                    state.client_gave_up.wait(timeout=30)
                    self.close_connection = True
                elif state.answer == "not_a_job":
                    self._send_json(200, ["not", "a", "job"])
                elif state.answer == "job_without_status":
                    self._send_json(200, {"job_id": job["job_id"]})
                else:
                    self._send_json(201, job)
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
        self.state.reset()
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
            "Item": StubDocument("Item", "ITEM-1", {"item_code": "A", "item_name": "Part A"}).save(),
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
        self.assertEqual(
            [job["idem"] for job in self.state.jobs],
            [
                "erpnext:erp.plant1.local:Delivery_Note:DN-1:on_submit:v1",
                "erpnext:erp.plant1.local:Stock_Entry:STE-1:on_submit:v1",
                "erpnext:erp.plant1.local:Purchase_Receipt:PR-1:on_submit:v1",
                "erpnext:erp.plant1.local:Work_Order:WO-1:on_submit:v1",
                "erpnext:erp.plant1.local:Batch:BATCH-1:after_insert:v1",
                "erpnext:erp.plant1.local:Serial_No:SN-1:after_insert:v1",
                "erpnext:erp.plant1.local:Item:ITEM-1:on_update:v20261228090507000042",
            ],
        )

    def _configure_item_printing(self) -> StubDocument:
        settings = self.frappe.get_single("Zetik Print Settings")
        settings.edge_url = self.base_url
        settings.connection_mode = "lan"
        settings.node_id = "edge-frappe-1"
        settings.api_key = self.state.api_key
        settings.default_pool_id = "pool-a"
        settings.auto_print_enabled = 1
        item = StubDocument("Item", "SKU-42", {"item_code": "SKU-42", "item_name": "Sensor"})
        self.frappe._docs[("Item", "SKU-42")] = item
        item.save()
        return item

    def _save(self, item: StubDocument, **changes) -> dict | None:
        """Change the Item, save it, and run the handler as Frappe does."""
        import erpnext_zetik_print.events as events

        for field, value in changes.items():
            setattr(item, field, value)
        item.save()
        return events.on_item_update(item, "on_update")

    def _printed_variables(self) -> list[dict[str, str]]:
        return [job["body"]["variables"] for job in self.state.jobs]

    def _printed_names(self) -> list[str]:
        return [variables["item_name"] for variables in self._printed_variables()]

    def test_an_item_prints_when_it_is_created_and_each_time_its_label_data_changes(self):
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()

        events.on_item_update(item)
        self._save(item, item_name="Sensor B")
        # Putting the old value back is a change too.
        self._save(item, item_name="Sensor")

        self.assertEqual(self._printed_names(), ["Sensor", "Sensor B", "Sensor"])
        self.assertEqual(self.frappe._messages, [])
        self.assertEqual(self.frappe._errors, [])

    def test_saving_an_item_without_a_change_on_its_label_sends_nothing_and_shows_nothing(self):
        item = self._configure_item_printing()

        self._save(item)
        self._save(item, standard_rate=12.5)
        self.assertEqual(self.state.print_requests, 0)

        self._save(item, item_name="Sensor B")
        self._save(item)
        self.assertEqual(self._printed_names(), ["Sensor B"])

        # Nothing to print, so a connector that is not paired is not a problem either.
        self.frappe.get_single("Zetik Print Settings").api_key = ""
        self._save(item)
        self.assertEqual(self.frappe._messages, [])
        self.assertEqual(self.frappe._errors, [])

    def _configure_item_rule(self, **rule) -> None:
        settings = self.frappe.get_single("Zetik Print Settings")
        settings.doctype_rules_json = json.dumps({"Item": rule})

    def test_an_item_prints_when_the_label_of_its_previous_version_cannot_be_built(self):
        item = self._configure_item_printing()
        # "n/a" and "inf" fail in different ways in the `int` formatter.
        for unusable in ("n/a", "inf"):
            with self.subTest(previous=unusable):
                self.state.reset()
                self._configure_item_rule(enabled=False)
                self._save(item, shelf_life=unusable)
                self._configure_item_rule(
                    mappings=[{"variable_name": "days", "field_path": "shelf_life", "formatter": "int"}]
                )

                self._save(item, shelf_life="30")

                self.assertEqual(self._printed_variables(), [{"days": "30"}])
                self.assertEqual(self.frappe._messages, [])

    def test_custom_field_mappings_decide_which_change_prints(self):
        item = self._configure_item_printing()
        self._configure_item_rule(mappings=[{"variable_name": "shelf", "field_path": "shelf"}])

        self._save(item, item_name="Sensor B")
        self.assertEqual(self.state.print_requests, 0)

        self._save(item, shelf="A3")
        self.assertEqual(self._printed_variables(), [{"shelf": "A3"}])

    def test_a_whole_number_that_a_form_sends_again_is_not_a_change(self):
        item = self._configure_item_printing()
        self._configure_item_rule(mappings=[{"variable_name": "price", "field_path": "standard_rate"}])

        # The form sends `12`, the database gives `12.0` back.
        self._save(item, standard_rate=12)
        self._save(item, standard_rate=12)
        self.assertEqual(self._printed_variables(), [{"price": "12.0"}])

        self._save(item, standard_rate=13)
        self.assertEqual(self.state.print_requests, 2)

    def test_a_new_item_prints_even_if_another_app_changed_it_during_its_creation(self):
        import erpnext_zetik_print.events as events

        self._configure_item_printing()
        item = StubDocument("Item", "SKU-43", {"item_code": "SKU-43", "item_name": "Valve"}).save()
        # What an `after_insert` handler of another app can do before `on_update`.
        item.db_set("description", "Brass")
        events.on_item_update(item)

        self.assertEqual(self._printed_names(), ["Valve"])

    def test_a_label_value_that_cannot_be_formatted_does_not_block_the_save(self):
        item = self._configure_item_printing()
        self._configure_item_rule(
            mappings=[{"variable_name": "days", "field_path": "shelf_life", "formatter": "int"}]
        )
        for unusable in ("n/a", "inf", datetime(2026, 12, 28)):
            with self.subTest(value=unusable):
                self.frappe._messages.clear()
                self.assertIsNone(self._save(item, shelf_life=unusable))
                self.assertEqual([popup["indicator"] for popup in self.frappe._messages], ["red"])
        self.assertEqual(len(self.frappe._errors), 3)
        self.assertEqual(self.state.print_requests, 0)

    def test_a_disabled_rule_turns_item_prints_off(self):
        item = self._configure_item_printing()
        self._configure_item_rule(enabled=False)

        self._save(item, item_name="Sensor B")

        self.assertEqual(self.state.print_requests, 0)

    def test_an_item_printed_before_the_upgrade_or_deleted_and_created_again_gets_its_label(self):
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        self.state.stored["erpnext:erp.plant1.local:Item:SKU-42:on_update:v1"] = {
            "body": {"variables": {"item_name": "Old label"}},
            "job": {"job_id": "job-old", "status": "COMPLETED", "total_labels": 1},
        }

        self._save(item, item_name="Sensor B")
        created_again = StubDocument("Item", "SKU-42", {"item_code": "SKU-42", "item_name": "Sensor C"})
        events.on_item_update(created_again.save())

        self.assertEqual(self._printed_names(), ["Sensor B", "Sensor C"])
        self.assertEqual(self.frappe._messages, [])

    def test_the_same_save_handled_twice_prints_one_label(self):
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        self._save(item, item_name="Sensor B")
        for again in (item, self.frappe.get_doc("Item", "SKU-42")):
            self.assertEqual(events.on_item_update(again)["outcome"], "already_printed")
        self.assertEqual(self.state.labels_out, 1)

    def test_a_failed_item_print_is_reported_once_and_not_retried_by_the_next_save(self):
        item = self._configure_item_printing()
        self.state.printer_fails_after_the_label()

        self.assertIsNone(self._save(item, item_name="Sensor B"))
        self.assertEqual([popup["indicator"] for popup in self.frappe._messages], ["red"])
        self.assertEqual(len(self.frappe._errors), 1)

        self.state.printer_is_back()
        self._save(item)
        self.assertEqual(self.state.print_requests, 1)
        self.assertEqual(len(self.frappe._messages), 1)

    def test_an_automatic_print_that_gets_a_failed_job_back_is_reported_as_an_error(self):
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        self.state.printer_fails_after_the_label()
        events.on_item_update(item)
        self.state.printer_is_back()
        self.frappe._messages.clear()
        self.frappe._errors.clear()

        # The same event again: zetik-edge sends the earlier FAILED job back.
        self.assertIsNone(events.on_item_update(item))

        self.assertEqual(len(self.frappe._messages), 1)
        popup = self.frappe._messages[0]
        self.assertEqual(popup["indicator"], "red")
        self.assertIn("job-1", popup["msg"])
        self.assertIn("Check the printer before you print again", popup["msg"])
        self.assertEqual(len(self.frappe._errors), 1)
        self.assertIn("SKU-42", self.frappe._errors[0]["title"])
        self.assertEqual(
            self.state.jobs[0]["idem"],
            "erpnext:erp.plant1.local:Item:SKU-42:on_update:v20261228090507000042",
        )

    def test_each_click_prints_again_even_after_a_failure_or_when_the_label_data_changed(self):
        import erpnext_zetik_print.api as api

        item = self._configure_item_printing()
        self.state.printer_fails_after_the_label()
        with self.assertRaises(FrappeValidationError):
            api.print_document("Item", "SKU-42", click_number="111")
        self.assertEqual(self.state.labels_out, 1)

        self.state.printer_is_back()
        after_failure = api.print_document("Item", "SKU-42", click_number="222")
        self.assertEqual(after_failure["status"], "COMPLETED")
        self.assertFalse(after_failure["deduplicated"])
        self.assertEqual(self.state.labels_out, 2)

        item.item_name = "Sensor, new name"
        api.print_document("Item", "SKU-42", click_number=333)
        self.assertEqual(self.state.labels_out, 3)

        # Frappe receives the same request a second time.
        repeated = api.print_document("Item", "SKU-42", click_number=333)
        self.assertTrue(repeated["deduplicated"])
        self.assertEqual(self.state.labels_out, 3)

        self.assertEqual(
            [job["idem"] for job in self.state.jobs],
            [f"erpnext:erp.plant1.local:Item:SKU-42:reprint:{number}" for number in (111, 222, 333)],
        )
        for job in self.state.jobs:
            self.assertEqual(job["body"]["reprint_operator"], "operator@plant1.local")
            self.assertNotIn("reprint_reason", job["body"])

    def test_a_click_number_that_is_not_a_positive_safe_integer_is_refused_before_zetik_edge(self):
        import erpnext_zetik_print.api as api

        self._configure_item_printing()
        refused = (0, "0", -1, "-1", "", " ", "abc", "1.5", 1.5, True, "1e3", "²", "٣", 2**53, str(2**53))
        for value in refused:
            with self.subTest(click_number=value):
                with self.assertRaises(FrappeValidationError) as err_ctx:
                    api.print_document("Item", "SKU-42", click_number=value)
                self.assertIn("click_number", str(err_ctx.exception))
        self.assertEqual(self.state.print_requests, 0)

        largest = api.print_document("Item", "SKU-42", click_number=str(2**53 - 1))
        self.assertTrue(largest["idempotency_key"].endswith(":reprint:9007199254740991"))

    def _print_error(self, click_number: int, **overrides) -> str:
        import erpnext_zetik_print.api as api

        with self.assertRaises(FrappeValidationError) as err_ctx:
            api.print_document("Item", "SKU-42", click_number=click_number, **overrides)
        return str(err_ctx.exception)

    def test_an_unconfirmed_print_tells_the_user_to_check_the_printer_first(self):
        import erpnext_zetik_print.events as events
        from erpnext_zetik_print.core.client import ZetikEdgeClient

        item = self._configure_item_printing()
        advice = "Check the printer before you print again"
        answers = {
            "job": "job-1",
            "http_503": "all printers in pool 'pool-a' are unavailable",
            "nothing": "",
            "cut": "",
            "late": "",
            "not_a_job": "",
            "job_without_status": "",
        }
        defaults = ZetikEdgeClient.__init__.__kwdefaults__
        for number, (answer, reason) in enumerate(answers.items(), start=1):
            timeout = CLIENT_TIMEOUT if answer == "late" else defaults["timeout"]
            with self.subTest(answer=answer), mock.patch.dict(defaults, timeout=timeout):
                self.state.reset()
                self.state.job_status = "FAILED"
                self.state.answer = answer
                message = self._print_error(number)
                self.state.client_gave_up.set()
                self.assertIn(advice, message)
                self.assertIn(reason, message)

                self.state.reset()
                self.state.job_status = "FAILED"
                self.state.answer = answer
                self.frappe._messages.clear()
                self.frappe._errors.clear()
                self.assertIsNone(events.on_item_update(item))
                self.state.client_gave_up.set()
                self.assertIn(advice, self.frappe._messages[0]["msg"])
                self.assertEqual(self.frappe._messages[0]["indicator"], "red")
                self.assertEqual(len(self.frappe._errors), 1)

    def test_a_request_refused_before_printing_keeps_its_message(self):
        self._configure_item_printing()
        advice = "Check the printer"

        refused = self._print_error(1, template_commit_id="cmt-draft")
        self.assertIn("Promote the label template commit to APPROVED_PROD", refused)
        self.assertNotIn(advice, refused)

        settings = self.frappe.get_single("Zetik Print Settings")
        settings.api_key = "ztk_wrong"
        self.assertNotIn(advice, self._print_error(2))
        settings.api_key = self.state.api_key

        # Nothing listens there: the request never reached zetik-edge.
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            free_port = probe.getsockname()[1]
        settings.edge_url = f"http://127.0.0.1:{free_port}"
        unreachable = self._print_error(3)
        self.assertIn("verify the Zetik Edge node is online", unreachable)
        self.assertNotIn(advice, unreachable)

    def test_a_job_that_is_paused_or_in_progress_is_not_reported_as_printed(self):
        import erpnext_zetik_print.api as api
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        for number, status in enumerate(("PAUSED", "DISPATCHING"), start=1):
            with self.subTest(status=status):
                self.state.reset()
                self.state.job_status = status
                for deduplicated in (False, True):
                    result = api.print_document("Item", "SKU-42", click_number=number)
                    self.assertEqual(result["outcome"], "not_printed_yet")
                    self.assertEqual(result["status"], status)
                    self.assertEqual(result["job_id"], "job-1")
                    self.assertEqual(result["deduplicated"], deduplicated)

                self.state.reset()
                self.state.job_status = status
                for _attempt in range(2):
                    self.frappe._messages.clear()
                    self.assertEqual(events.on_item_update(item)["outcome"], "not_printed_yet")
                    self.assertEqual(len(self.frappe._messages), 1)
                    popup = self.frappe._messages[0]
                    self.assertEqual(popup["indicator"], "orange")
                    self.assertIn("not printed yet", popup["msg"])
                    self.assertIn(status, popup["msg"])
                    self.assertIn("job-1", popup["msg"])

    def test_a_cancelled_job_is_an_error_because_it_will_never_print(self):
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        self.state.job_status = "PAUSED"
        events.on_item_update(item)
        # Someone cancels the paused job in Zetik Edge, then the same event comes again.
        for stored in self.state.stored.values():
            stored["job"]["status"] = "CANCELLED"
        self.frappe._messages.clear()

        self.assertIsNone(events.on_item_update(item))
        popup = self.frappe._messages[0]
        self.assertEqual(popup["indicator"], "red")
        self.assertIn("job-1 as CANCELLED", popup["msg"])
        self.assertIn("Check the printer before you print again", popup["msg"])

    def test_a_completed_job_is_printed_once_then_already_printed(self):
        import erpnext_zetik_print.api as api
        import erpnext_zetik_print.events as events

        item = self._configure_item_printing()
        outcomes = [api.print_document("Item", "SKU-42", click_number=7)["outcome"] for _ in range(2)]
        self.assertEqual(outcomes, ["printed", "already_printed"])
        self.assertEqual([events.on_item_update(item)["outcome"] for _ in range(2)], outcomes)
        self.assertEqual(self.frappe._messages, [])
        self.assertEqual(self.frappe._errors, [])
        self.assertEqual(self.state.labels_out, 2)

    def test_a_caller_without_a_click_number_keeps_the_former_keys(self):
        import erpnext_zetik_print.api as api

        self._configure_item_printing()
        api.print_document("Item", "SKU-42")
        api.print_document("Item", "SKU-42", seq="2")
        api.print_document("Item", "SKU-42", reprint_reason="Damaged label", seq="3")

        self.assertEqual(
            [job["idem"] for job in self.state.jobs],
            [
                "erpnext:erp.plant1.local:Item:SKU-42:manual:v1",
                "erpnext:erp.plant1.local:Item:SKU-42:manual:v2",
                "erpnext:erp.plant1.local:Item:SKU-42:reprint:3",
            ],
        )
        self.assertNotIn("reprint_operator", self.state.jobs[0]["body"])
        self.assertEqual(self.state.jobs[2]["body"]["reprint_reason"], "Damaged label")

    def test_an_item_prints_whatever_characters_its_name_contains(self):
        import erpnext_zetik_print.api as api
        import erpnext_zetik_print.events as events

        self._configure_item_printing()
        # The last two: a no-break space, and the longest name Frappe allows, 4 bytes per character.
        for name in ("SKU 5", "A:B", "CRÈME-1", "商品-1", "SKU\u00a05", "\U00020000" * 140):
            with self.subTest(name=name):
                self.state.reset()
                item = StubDocument("Item", name, {"item_code": name, "item_name": "Sensor"})
                self.frappe._docs[("Item", name)] = item
                item.save()

                # Each request arrives twice: the second one must find the job of the first.
                clicks = [api.print_document("Item", name, click_number=7)["outcome"] for _ in range(2)]
                self.assertEqual(clicks, ["printed", "already_printed"])
                saves = [events.on_item_update(item) for _ in range(2)]
                self.assertEqual(self.frappe._messages, [])
                self.assertEqual([result["outcome"] for result in saves], ["printed", "already_printed"])

                self.assertEqual(self.state.labels_out, 2)
                self.assertEqual([v["item_code"] for v in self._printed_variables()], [name, name])


if __name__ == "__main__":
    unittest.main()
