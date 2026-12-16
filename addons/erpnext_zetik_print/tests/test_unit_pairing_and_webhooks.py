# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import base64
import hashlib
import hmac
import json
from pathlib import Path
import sys
import unittest

ADDON_ROOT = Path(__file__).resolve().parents[1]
if str(ADDON_ROOT) not in sys.path:
    sys.path.insert(0, str(ADDON_ROOT))


def _encode_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    b64 = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"ztk_pair_{b64}"


class TestPairingAndWebhooks(unittest.TestCase):
    def test_decode_lan_and_cloud_relay_pairing_keys_and_redact_repr(self):
        from erpnext_zetik_print.core.pairing import decode_pairing_key

        lan_key = _encode_key(
            {
                "edge_url": "http://192.168.10.20:4175/",
                "node_id": "edge-plant-1",
                "token": "secret-once-token-abc",
            }
        )
        lan = decode_pairing_key(lan_key)
        self.assertEqual(lan.edge_url, "http://192.168.10.20:4175")
        self.assertIsNone(lan.relay_url)
        self.assertEqual(lan.node_id, "edge-plant-1")
        self.assertEqual(lan.token, "secret-once-token-abc")
        self.assertEqual(lan.connection_mode, "lan")
        self.assertNotIn("secret-once-token-abc", repr(lan))
        self.assertIn("[REDACTED]", repr(lan))

        relay_key = _encode_key(
            {
                "edge_url": "http://10.0.0.5:4175",
                "relay_url": "https://relay.zetik.example/",
                "node_id": "edge-cloud-9",
                "token": "tok-relay-xyz",
            }
        )
        relay = decode_pairing_key(relay_key)
        self.assertEqual(relay.connection_mode, "cloud_relay")
        self.assertEqual(relay.relay_url, "https://relay.zetik.example")

    def test_decode_pairing_key_rejects_malformed_inputs(self):
        from erpnext_zetik_print.core.pairing import PairingKeyError, decode_pairing_key

        for bad in (
            "",
            "not_a_key",
            "ztk_pair_",
            "ztk_pair_!!!notbase64!!!",
            _encode_key({"edge_url": "ftp://bad", "node_id": "n1", "token": "t1"}),
            _encode_key({"edge_url": "http://127.0.0.1:4175", "node_id": "", "token": "t1"}),
            _encode_key({"edge_url": "http://127.0.0.1:4175", "node_id": "n1", "token": "  "}),
        ):
            with self.subTest(bad=bad):
                with self.assertRaises(PairingKeyError):
                    decode_pairing_key(bad)

    def test_parse_pair_exchange_response_enforces_connector_scope_and_redacts_secrets(self):
        from erpnext_zetik_print.core.pairing import PairingKeyError, parse_pair_exchange_response

        parsed = parse_pair_exchange_response(
            {
                "node_id": "edge-plant-1",
                "edge_url": "http://127.0.0.1:4175/",
                "relay_url": None,
                "api_key": "ztk_connector_live_secret",
                "api_key_id": "key-42",
                "scope": "connector",
                "webhook_secret": "whsec_live_secret",
            }
        )
        self.assertEqual(parsed.node_id, "edge-plant-1")
        self.assertEqual(parsed.edge_url, "http://127.0.0.1:4175")
        self.assertEqual(parsed.connection_mode, "lan")
        self.assertEqual(parsed.scope, "connector")
        self.assertEqual(parsed.api_key_id, "key-42")
        self.assertNotIn("ztk_connector_live_secret", repr(parsed))
        self.assertNotIn("whsec_live_secret", repr(parsed))

        with self.assertRaises(PairingKeyError):
            parse_pair_exchange_response(
                {
                    "node_id": "edge-plant-1",
                    "edge_url": "http://127.0.0.1:4175",
                    "api_key": "ztk_admin_key",
                    "api_key_id": "key-43",
                    "scope": "admin",
                    "webhook_secret": "whsec_x",
                }
            )

    def test_verify_webhook_signature_validates_hmac_and_replay_window(self):
        from erpnext_zetik_print.core.webhooks import verify_webhook_signature

        secret = "whsec_test_secret"
        timestamp = "1765190000"
        body = b'{"event_type":"job_completed","job_id":"job-1"}'
        sig = hmac.new(
            secret.encode("utf-8"),
            f"{timestamp}.".encode("utf-8") + body,
            hashlib.sha256,
        ).hexdigest()

        self.assertTrue(
            verify_webhook_signature(
                body=body,
                secret=secret,
                signature_header=f"sha256={sig}",
                timestamp_header=timestamp,
                now_unix=1765190010,
            )
        )
        # Tampered payload fails.
        self.assertFalse(
            verify_webhook_signature(
                body=body + b" ",
                secret=secret,
                signature_header=f"sha256={sig}",
                timestamp_header=timestamp,
                now_unix=1765190010,
            )
        )
        # Expired replay window fails.
        self.assertFalse(
            verify_webhook_signature(
                body=body,
                secret=secret,
                signature_header=f"sha256={sig}",
                timestamp_header=timestamp,
                now_unix=1765190600,
                max_age_seconds=300,
            )
        )


if __name__ == "__main__":
    unittest.main()
