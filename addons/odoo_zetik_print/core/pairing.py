# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Self-describing `ztk_pair_<base64url>` pairing key decoder and validator."""

from __future__ import annotations

import base64
import binascii
from dataclasses import dataclass
import json
from urllib.parse import urlparse

PAIRING_KEY_PREFIX = "ztk_pair_"


class PairingKeyError(ValueError):
    """Raised when a Zetik pairing key cannot be decoded or fails validation."""


def _validate_http_url(raw_url: str, field_name: str) -> str:
    if not isinstance(raw_url, str):
        raise PairingKeyError(f"{field_name} must be a string")
    cleaned = raw_url.strip().rstrip("/")
    parsed = urlparse(cleaned)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        raise PairingKeyError(f"{field_name} must be a valid http(s) URL")
    return cleaned


@dataclass(frozen=True)
class PairingPayload:
    """Decoded self-describing Zetik pairing key payload."""

    edge_url: str
    node_id: str
    token: str
    relay_url: str | None = None

    @property
    def connection_mode(self) -> str:
        """Return `'cloud_relay'` when a relay URL is embedded, else `'lan'`."""
        return "cloud_relay" if self.relay_url else "lan"

    def __repr__(self) -> str:
        return (
            f"PairingPayload(node_id={self.node_id!r}, "
            f"edge_url={self.edge_url!r}, "
            f"relay_url={self.relay_url!r}, "
            f"token='[REDACTED]')"
        )


def decode_pairing_key(raw: str) -> PairingPayload:
    """Decode and validate a `ztk_pair_<base64url>` pairing key."""
    if not isinstance(raw, str):
        raise PairingKeyError("pairing key must be a string")
    trimmed = raw.strip()
    if not trimmed.startswith(PAIRING_KEY_PREFIX):
        raise PairingKeyError(f"pairing key must start with `{PAIRING_KEY_PREFIX}`")

    encoded = trimmed[len(PAIRING_KEY_PREFIX) :]
    if not encoded:
        raise PairingKeyError("pairing key payload is empty")

    padding = "=" * (-len(encoded) % 4)
    try:
        decoded_bytes = base64.urlsafe_b64decode((encoded + padding).encode("ascii"))
    except (ValueError, binascii.Error, UnicodeEncodeError) as err:
        raise PairingKeyError(f"invalid base64url encoding in pairing key: {err}") from err

    try:
        data = json.loads(decoded_bytes.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as err:
        raise PairingKeyError(f"invalid JSON payload in pairing key: {err}") from err

    if not isinstance(data, dict):
        raise PairingKeyError("pairing key payload must be a JSON object")

    node_id = data.get("node_id")
    token = data.get("token")
    edge_url = data.get("edge_url")
    relay_url = data.get("relay_url")

    if not isinstance(node_id, str) or not node_id.strip():
        raise PairingKeyError("pairing key must contain a non-empty `node_id`")
    if not isinstance(token, str) or not token.strip():
        raise PairingKeyError("pairing key must contain a non-empty `token`")

    validated_edge_url = _validate_http_url(edge_url, "edge_url")
    validated_relay_url = (
        _validate_http_url(relay_url, "relay_url") if relay_url else None
    )

    return PairingPayload(
        edge_url=validated_edge_url,
        relay_url=validated_relay_url,
        node_id=node_id.strip(),
        token=token.strip(),
    )
