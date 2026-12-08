# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import hashlib
import hmac
import json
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


if __name__ == "__main__":
    unittest.main()
