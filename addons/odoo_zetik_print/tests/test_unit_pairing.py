# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import base64
import json
import unittest

from addons.odoo_zetik_print.core.pairing import (
    PAIRING_KEY_PREFIX,
    PairingKeyError,
    decode_pairing_key,
)


def _make_pairing_key(payload: dict) -> str:
    raw = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    encoded = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"{PAIRING_KEY_PREFIX}{encoded}"


class TestPairingKey(unittest.TestCase):
    def test_decodes_valid_lan_pairing_key(self):
        key = _make_pairing_key(
            {
                "edge_url": "http://192.168.10.25:4175/",
                "node_id": "edge-dock-01",
                "token": "tok_secret_123456",
            }
        )
        payload = decode_pairing_key(key)
        self.assertEqual(payload.edge_url, "http://192.168.10.25:4175")
        self.assertIsNone(payload.relay_url)
        self.assertEqual(payload.node_id, "edge-dock-01")
        self.assertEqual(payload.token, "tok_secret_123456")
        self.assertEqual(payload.connection_mode, "lan")

    def test_decodes_valid_cloud_relay_pairing_key(self):
        key = _make_pairing_key(
            {
                "edge_url": "http://192.168.10.25:4175",
                "relay_url": "https://relay.zetik.example/",
                "node_id": "edge-dock-02",
                "token": "tok_cloud_999",
            }
        )
        payload = decode_pairing_key(f"  {key}\n")
        self.assertEqual(payload.edge_url, "http://192.168.10.25:4175")
        self.assertEqual(payload.relay_url, "https://relay.zetik.example")
        self.assertEqual(payload.connection_mode, "cloud_relay")

    def test_repr_redacts_token(self):
        key = _make_pairing_key(
            {
                "edge_url": "http://127.0.0.1:4175",
                "node_id": "edge-01",
                "token": "super_secret_token",
            }
        )
        payload = decode_pairing_key(key)
        self.assertNotIn("super_secret_token", repr(payload))
        self.assertIn("[REDACTED]", repr(payload))

    def test_rejects_malformed_or_unsafe_keys(self):
        with self.assertRaises(PairingKeyError):
            decode_pairing_key("not_a_pairing_key")
        with self.assertRaises(PairingKeyError):
            decode_pairing_key("ztk_pair_!!!invalid!!!")
        with self.assertRaises(PairingKeyError):
            decode_pairing_key(
                _make_pairing_key(
                    {
                        "edge_url": "javascript:alert(1)",
                        "node_id": "edge-01",
                        "token": "tok",
                    }
                )
            )
        with self.assertRaises(PairingKeyError):
            decode_pairing_key(
                _make_pairing_key(
                    {
                        "edge_url": "http://127.0.0.1:4175",
                        "node_id": "",
                        "token": "tok",
                    }
                )
            )


if __name__ == "__main__":
    unittest.main()
