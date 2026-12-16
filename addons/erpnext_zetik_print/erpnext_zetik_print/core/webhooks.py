# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""HMAC-SHA256 webhook signature verification for Zetik Edge callbacks."""

from __future__ import annotations

import hashlib
import hmac
import time


def verify_webhook_signature(
    *,
    body: bytes,
    secret: str,
    signature_header: str,
    timestamp_header: str,
    now_unix: int | None = None,
    max_age_seconds: int = 300,
) -> bool:
    """Verify `X-Zetik-Signature` (`sha256=<hex>`) over `<timestamp>.<body>` with replay protection."""
    if not isinstance(body, (bytes, bytearray)) or not secret or not signature_header or not timestamp_header:
        return False

    try:
        ts_val = int(timestamp_header.strip())
    except ValueError:
        return False

    current = int(time.time()) if now_unix is None else int(now_unix)
    if abs(current - ts_val) > max_age_seconds:
        return False

    raw_sig = signature_header.strip()
    if raw_sig.startswith("sha256="):
        provided_hex = raw_sig[len("sha256=") :].strip().lower()
    else:
        provided_hex = raw_sig.lower()

    if len(provided_hex) != 64:
        return False

    signing_input = f"{ts_val}.".encode("utf-8") + bytes(body)
    expected_hex = hmac.new(
        secret.encode("utf-8"),
        signing_input,
        hashlib.sha256,
    ).hexdigest()

    return hmac.compare_digest(expected_hex, provided_hex)
