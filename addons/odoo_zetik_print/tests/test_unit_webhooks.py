# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import hashlib
import hmac
import json
import os
import unittest

from addons.odoo_zetik_print.core.webhooks import (
    WebhookAuthError,
    WebhookPayloadError,
    WebhookReplayError,
    build_bus_notification_payload,
    compute_webhook_signature,
    parse_webhook_event,
    verify_webhook_signature,
)


class TestWebhookHmacVerification(unittest.TestCase):
    def setUp(self):
        self.secret = "whsec_0123456789abcdef0123456789abcdef"
        self.now_unix = 1765190000
        self.payload_dict = {
            "event_id": "evt-001",
            "event_type": "printer_faulted",
            "node_id": "edge-dock-north",
            "timestamp_utc": "2026-12-08T10:33:20Z",
            "timestamp_unix": self.now_unix,
            "data": {
                "type": "printer_faulted",
                "pool_id": "pool-dock-a",
                "printer_id": "zebra-zt411-1",
                "reason": "Ribbon out",
            },
        }
        self.raw_body = json.dumps(self.payload_dict, separators=(",", ":")).encode("utf-8")
        # Independently compute expected HMAC-SHA256 over "{timestamp}.{raw_body}"
        signing_input = f"{self.now_unix}.".encode("utf-8") + self.raw_body
        expected_hex = hmac.new(
            self.secret.encode("utf-8"),
            signing_input,
            hashlib.sha256,
        ).hexdigest()
        self.valid_signature = f"sha256={expected_hex}"

    def test_valid_hmac_signature_passes_within_tolerance_window(self):
        self.assertEqual(
            compute_webhook_signature(self.secret, str(self.now_unix), self.raw_body),
            self.valid_signature,
        )
        verify_webhook_signature(
            secret=self.secret,
            timestamp_header=str(self.now_unix),
            signature_header=self.valid_signature,
            raw_body=self.raw_body,
            now_unix=self.now_unix + 45,
        )

    def test_tampered_body_or_wrong_secret_raises_auth_error(self):
        tampered = self.raw_body.replace(b"Ribbon out", b"Paper jam ")
        with self.assertRaises(WebhookAuthError):
            verify_webhook_signature(
                secret=self.secret,
                timestamp_header=str(self.now_unix),
                signature_header=self.valid_signature,
                raw_body=tampered,
                now_unix=self.now_unix,
            )

        with self.assertRaises(WebhookAuthError):
            verify_webhook_signature(
                secret="whsec_wrong_secret",
                timestamp_header=str(self.now_unix),
                signature_header=self.valid_signature,
                raw_body=self.raw_body,
                now_unix=self.now_unix,
            )

    def test_missing_or_malformed_signature_raises_auth_error(self):
        for bad_sig in ("", "md5=deadbeef", "sha256=not_hex", "deadbeef"):
            with self.subTest(bad_sig=bad_sig):
                with self.assertRaises(WebhookAuthError):
                    verify_webhook_signature(
                        secret=self.secret,
                        timestamp_header=str(self.now_unix),
                        signature_header=bad_sig,
                        raw_body=self.raw_body,
                        now_unix=self.now_unix,
                    )

    def test_replayed_or_future_timestamp_raises_replay_error(self):
        # 10 minutes old (default max skew is 300s)
        with self.assertRaises(WebhookReplayError):
            verify_webhook_signature(
                secret=self.secret,
                timestamp_header=str(self.now_unix),
                signature_header=self.valid_signature,
                raw_body=self.raw_body,
                now_unix=self.now_unix + 601,
            )

        # 10 minutes in the future
        with self.assertRaises(WebhookReplayError):
            verify_webhook_signature(
                secret=self.secret,
                timestamp_header=str(self.now_unix),
                signature_header=self.valid_signature,
                raw_body=self.raw_body,
                now_unix=self.now_unix - 601,
            )

    def test_parse_webhook_event_and_build_bus_notification(self):
        event = parse_webhook_event(self.raw_body, delivery_id="wh_abc123")
        self.assertEqual(event.event_id, "evt-001")
        self.assertEqual(event.event_type, "printer_faulted")
        self.assertEqual(event.node_id, "edge-dock-north")
        self.assertEqual(event.pool_id, "pool-dock-a")
        self.assertEqual(event.printer_id, "zebra-zt411-1")
        self.assertEqual(event.delivery_id, "wh_abc123")

        bus_msg = build_bus_notification_payload(event, pool_name="Dock A")
        self.assertEqual(bus_msg["type"], "zetik_edge_event")
        self.assertEqual(bus_msg["event_type"], "printer_faulted")
        self.assertEqual(bus_msg["severity"], "danger")
        self.assertIn("Ribbon out", bus_msg["message"])
        self.assertEqual(bus_msg["pool_id"], "pool-dock-a")

    def test_parse_webhook_event_rejects_malformed_json_or_missing_node_id(self):
        with self.assertRaises(WebhookPayloadError):
            parse_webhook_event(b"{not-json")
        with self.assertRaises(WebhookPayloadError):
            parse_webhook_event(json.dumps({"event_type": "printer_faulted"}).encode("utf-8"))

    def test_parse_real_rust_nested_failover_triggered_fixture(self):
        # Exact JSON shape serialized by Rust `OdooWebhookPayload` + `EdgeEvent::FailoverTriggered`
        rust_fixture = {
            "event_id": "wh_01JFAILOVER",
            "event_type": "failover_triggered",
            "node_id": "edge-dock-north",
            "timestamp_utc": "2026-12-08T10:35:00Z",
            "timestamp_unix": self.now_unix,
            "data": {
                "type": "failover_triggered",
                "pool_id": "pool-dock-a",
                "record": {
                    "from_printer_id": "zebra-zt411-1",
                    "to_printer_id": "zebra-zt411-2",
                    "reason": "head_open",
                    "at_sequence": 42,
                    "failover_latency_ms": 115,
                },
            },
        }
        event = parse_webhook_event(json.dumps(rust_fixture).encode("utf-8"))
        self.assertEqual(event.pool_id, "pool-dock-a")
        self.assertEqual(event.from_printer_id, "zebra-zt411-1")
        self.assertEqual(event.to_printer_id, "zebra-zt411-2")
        self.assertEqual(event.printer_id, "zebra-zt411-1")
        self.assertEqual(event.reason, "head_open")

        bus_msg = build_bus_notification_payload(event, pool_name="Dock A")
        self.assertEqual(bus_msg["severity"], "warning")
        self.assertEqual(bus_msg["printer_id"], "zebra-zt411-1")
        self.assertIn("zebra-zt411-1", bus_msg["message"])
        self.assertIn("zebra-zt411-2", bus_msg["message"])
        self.assertIn("head_open", bus_msg["message"])

    def test_parse_real_rust_nested_wear_alert_fixture_and_flat_fallback(self):
        # Exact JSON shape serialized by Rust `OdooWebhookPayload` + `EdgeEvent::WearAlert`
        rust_fixture = {
            "event_id": "wh_01JWEAR",
            "event_type": "wear_alert",
            "node_id": "edge-dock-north",
            "timestamp_utc": "2026-12-08T10:36:00Z",
            "timestamp_unix": self.now_unix,
            "data": {
                "type": "wear_alert",
                "pool_id": "pool-dock-a",
                "alert": {
                    "printer_id": "zebra-zt411-1",
                    "level": "Amber",
                    "head_odometer_mm": 42000000,
                    "head_limit_mm": 50000000,
                },
            },
        }
        event = parse_webhook_event(json.dumps(rust_fixture).encode("utf-8"))
        self.assertEqual(event.pool_id, "pool-dock-a")
        self.assertEqual(event.printer_id, "zebra-zt411-1")
        self.assertEqual(event.wear_level, "Amber")
        self.assertEqual(event.threshold_pct, 84)

        bus_msg = build_bus_notification_payload(event, pool_name="Dock A")
        self.assertEqual(bus_msg["severity"], "warning")
        self.assertEqual(bus_msg["printer_id"], "zebra-zt411-1")
        self.assertIn("84%", bus_msg["message"])
        self.assertIn("zebra-zt411-1", bus_msg["message"])

        # Flat fallback shape (backward compatibility)
        flat_fixture = {
            "event_id": "wh_01JWEAR_FLAT",
            "event_type": "wear_alert",
            "node_id": "edge-dock-north",
            "timestamp_utc": "2026-12-08T10:37:00Z",
            "timestamp_unix": self.now_unix,
            "data": {
                "pool_id": "pool-dock-b",
                "printer_id": "sato-cl4nx-1",
                "level": "Red",
                "threshold_pct": 96,
            },
        }
        flat_event = parse_webhook_event(json.dumps(flat_fixture).encode("utf-8"))
        self.assertEqual(flat_event.printer_id, "sato-cl4nx-1")
        self.assertEqual(flat_event.threshold_pct, 96)
        flat_msg = build_bus_notification_payload(flat_event)
        self.assertEqual(flat_msg["severity"], "danger")
        self.assertIn("96%", flat_msg["message"])

    def test_parses_shared_rust_contract_fixture_file(self):
        fixture_path = (
            os.path.join(
                os.path.dirname(__file__),
                "fixtures",
                "edge_contract_fixtures.json",
            )
        )
        with open(fixture_path, "r", encoding="utf-8") as fh:
            fixtures = json.load(fh)

        fault = parse_webhook_event(json.dumps(fixtures["printer_faulted"]).encode("utf-8"))
        self.assertEqual(fault.printer_id, "zebra-zt411-1")
        self.assertEqual(fault.reason, "ribbon_out")

        failover = parse_webhook_event(
            json.dumps(fixtures["failover_triggered"]).encode("utf-8")
        )
        self.assertEqual(failover.from_printer_id, "zebra-zt411-1")
        self.assertEqual(failover.to_printer_id, "zebra-zt411-2")
        self.assertEqual(failover.reason, "ribbon_out")

        wear = parse_webhook_event(json.dumps(fixtures["wear_alert"]).encode("utf-8"))
        self.assertEqual(wear.printer_id, "zebra-zt411-1")
        self.assertEqual(wear.wear_level, "AMBER")
        self.assertEqual(wear.threshold_pct, 84)
        wear_msg = build_bus_notification_payload(wear, pool_name="Dock A")
        self.assertEqual(wear_msg["severity"], "warning")

        job = parse_webhook_event(json.dumps(fixtures["job_completed"]).encode("utf-8"))
        self.assertEqual(job.job_id, "job_01JCONTRACT")
        self.assertEqual(job.pool_id, "pool-dock-a")
        self.assertEqual(job.rfid_tags, [])

        rfid_job = parse_webhook_event(
            json.dumps(fixtures["job_completed_rfid"]).encode("utf-8")
        )
        self.assertEqual(rfid_job.job_id, "job_01JCONTRACTRFID")
        self.assertEqual(
            rfid_job.rfid_tags,
            [
                {
                    "sequence": 0,
                    "sscc": "006141410000000012",
                    "epc": "3154257BF400000001000000",
                    "tid": "E280116012345678",
                    "attempts": 1,
                }
            ],
        )


if __name__ == "__main__":
    unittest.main()
