# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""HMAC-SHA256 webhook signature verification, replay protection, and event parsing."""

from __future__ import annotations

from dataclasses import dataclass
import hashlib
import hmac
import json
import time
from typing import Any

DEFAULT_MAX_SKEW_SECONDS = 300
SIGNATURE_PREFIX = "sha256="


class WebhookError(Exception):
    """Base error raised while validating or parsing a `zetik-edge` webhook."""


class WebhookAuthError(WebhookError):
    """Raised when the HMAC-SHA256 signature or webhook secret is missing or invalid."""


class WebhookReplayError(WebhookError):
    """Raised when `X-Zetik-Timestamp` falls outside the allowed replay tolerance window."""


class WebhookPayloadError(WebhookError):
    """Raised when the webhook JSON envelope is malformed or missing required fields."""


@dataclass(frozen=True)
class WebhookEvent:
    """Normalized `EdgeEvent` envelope delivered by `zetik-edge`."""

    event_id: str
    event_type: str
    node_id: str
    timestamp_utc: str
    timestamp_unix: int
    data: dict[str, Any]
    delivery_id: str | None = None

    @property
    def pool_id(self) -> str | None:
        val = self.data.get("pool_id")
        return str(val).strip() if val else None

    @property
    def printer_id(self) -> str | None:
        val = self.data.get("printer_id") or self.data.get("from_printer_id")
        return str(val).strip() if val else None

    @property
    def job_id(self) -> str | None:
        val = self.data.get("job_id")
        return str(val).strip() if val else None

    @property
    def reason(self) -> str | None:
        val = self.data.get("reason") or self.data.get("message")
        return str(val).strip() if val else None


def compute_webhook_signature(secret: str, timestamp: str | int, raw_body: bytes) -> str:
    """Compute `sha256=<64hex>` over `"{timestamp}.{raw_body}"` matching `zetik-edge`."""
    if not secret or not isinstance(secret, str):
        raise WebhookAuthError("Webhook secret is not configured")
    ts_str = str(timestamp).strip()
    if not ts_str:
        raise WebhookAuthError("Missing X-Zetik-Timestamp header")
    body_bytes = raw_body if isinstance(raw_body, bytes) else str(raw_body).encode("utf-8")
    signing_input = f"{ts_str}.".encode("utf-8") + body_bytes
    digest = hmac.new(secret.encode("utf-8"), signing_input, hashlib.sha256).hexdigest()
    return f"{SIGNATURE_PREFIX}{digest}"


def verify_webhook_signature(
    *,
    secret: str,
    timestamp_header: str | None,
    signature_header: str | None,
    raw_body: bytes,
    now_unix: int | None = None,
    max_skew_seconds: int = DEFAULT_MAX_SKEW_SECONDS,
) -> int:
    """Verify `X-Zetik-Timestamp` freshness and `X-Zetik-Signature-256` in constant time."""
    if not secret or not isinstance(secret, str):
        raise WebhookAuthError("Edge Node has no webhook secret configured")

    ts_raw = (timestamp_header or "").strip()
    if not ts_raw:
        raise WebhookAuthError("Missing X-Zetik-Timestamp header")
    try:
        ts_int = int(ts_raw)
    except ValueError as err:
        raise WebhookAuthError("Malformed X-Zetik-Timestamp header") from err

    sig_raw = (signature_header or "").strip()
    if not sig_raw.startswith(SIGNATURE_PREFIX):
        raise WebhookAuthError("Missing or malformed X-Zetik-Signature-256 header")
    sig_hex = sig_raw[len(SIGNATURE_PREFIX) :]
    if len(sig_hex) != 64:
        raise WebhookAuthError("Invalid X-Zetik-Signature-256 digest length")
    try:
        bytes.fromhex(sig_hex)
    except ValueError as err:
        raise WebhookAuthError("Non-hex X-Zetik-Signature-256 digest") from err

    current_ts = int(time.time()) if now_unix is None else int(now_unix)
    if abs(current_ts - ts_int) > max(0, int(max_skew_seconds)):
        raise WebhookReplayError(
            f"Webhook timestamp {ts_int} is outside the +/-{max_skew_seconds}s replay window"
        )

    expected = compute_webhook_signature(secret, ts_raw, raw_body)
    if not hmac.compare_digest(expected, sig_raw.lower()):
        raise WebhookAuthError("Invalid X-Zetik-Signature-256 signature")

    return ts_int


def parse_webhook_event(raw_body: bytes, *, delivery_id: str | None = None) -> WebhookEvent:
    """Parse the JSON webhook body emitted by `zetik-edge` into a `WebhookEvent`."""
    try:
        payload = json.loads(raw_body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as err:
        raise WebhookPayloadError(f"Malformed JSON webhook body: {err}") from err

    if not isinstance(payload, dict):
        raise WebhookPayloadError("Webhook body must be a JSON object")

    node_id = str(payload.get("node_id") or "").strip()
    event_type = str(payload.get("event_type") or "").strip()
    if not node_id:
        raise WebhookPayloadError("Webhook payload missing node_id")
    if not event_type:
        raise WebhookPayloadError("Webhook payload missing event_type")

    data = payload.get("data")
    if not isinstance(data, dict):
        data = {}

    return WebhookEvent(
        event_id=str(payload.get("event_id") or delivery_id or "").strip(),
        event_type=event_type,
        node_id=node_id,
        timestamp_utc=str(payload.get("timestamp_utc") or "").strip(),
        timestamp_unix=int(payload.get("timestamp_unix") or 0),
        data=data,
        delivery_id=(delivery_id or "").strip() or None,
    )


def build_bus_notification_payload(
    event: WebhookEvent,
    *,
    pool_name: str | None = None,
) -> dict[str, Any]:
    """Build a normalized `bus.bus` payload for live OWL toast/status updates."""
    display_pool = pool_name or event.pool_id or event.node_id
    severity = "info"
    title = "Zetik Edge Event"
    message = f"{event.event_type} on {display_pool}"

    if event.event_type == "printer_faulted":
        severity = "danger"
        title = f"Printer Fault ({display_pool})"
        printer = event.printer_id or "printer"
        reason = event.reason or "hardware fault"
        message = f"Printer {printer} faulted on {display_pool}: {reason}"
    elif event.event_type == "failover_triggered":
        severity = "warning"
        title = f"Auto-Failover ({display_pool})"
        src = str(event.data.get("from_printer_id") or "primary")
        dst = str(event.data.get("to_printer_id") or "standby")
        reason = event.reason or "hardware fault"
        message = f"Pool {display_pool} failed over from {src} to {dst} ({reason})"
    elif event.event_type == "wear_alert":
        severity = "warning"
        title = f"Printhead Wear Alert ({display_pool})"
        printer = event.printer_id or "printer"
        message = f"Printhead wear threshold reached on {printer} ({display_pool})"
    elif event.event_type == "job_completed":
        severity = "success"
        title = f"Print Job Completed ({display_pool})"
        job_ref = event.job_id or event.event_id
        message = f"Job {job_ref} completed on {display_pool}"

    return {
        "type": "zetik_edge_event",
        "event_id": event.event_id,
        "event_type": event.event_type,
        "node_id": event.node_id,
        "pool_id": event.pool_id or "",
        "pool_name": display_pool,
        "printer_id": event.printer_id or "",
        "job_id": event.job_id or "",
        "severity": severity,
        "title": title,
        "message": message,
        "timestamp_utc": event.timestamp_utc,
    }
