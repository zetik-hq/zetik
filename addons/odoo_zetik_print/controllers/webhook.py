# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import logging

from odoo import http
from odoo.http import Response, request

from ..core.webhooks import (
    WebhookAuthError,
    WebhookPayloadError,
    WebhookReplayError,
    parse_webhook_event,
    verify_webhook_signature,
)

_logger = logging.getLogger(__name__)


def _json_response(payload, status=200):
    return Response(
        json.dumps(payload, sort_keys=True),
        status=status,
        content_type="application/json; charset=utf-8",
    )


class ZetikWebhookController(http.Controller):
    @http.route(
        "/zetik/webhook/event",
        type="http",
        auth="none",
        methods=["POST"],
        csrf=False,
    )
    def receive_edge_event(self, **kwargs):
        """Verify HMAC-SHA256 signed `zetik-edge` webhook events, update state, and broadcast via `bus.bus`."""
        raw_body = request.httprequest.get_data(cache=False, as_text=False) or b""
        headers = request.httprequest.headers
        timestamp_header = headers.get("X-Zetik-Timestamp")
        signature_header = headers.get("X-Zetik-Signature-256")
        delivery_id = headers.get("X-Zetik-Delivery")

        try:
            event = parse_webhook_event(raw_body, delivery_id=delivery_id)
        except WebhookPayloadError as err:
            _logger.warning("Rejected malformed Zetik webhook payload: %s", err)
            return _json_response({"error": str(err)}, status=400)

        node = (
            request.env["zetik.edge.node"]
            .sudo()
            .search([("node_id", "=", event.node_id)], limit=1)
        )
        if not node or not node.webhook_secret:
            _logger.warning(
                "Rejected Zetik webhook for unknown or unconfigured node_id=%s",
                event.node_id,
            )
            return _json_response({"error": "Unknown Edge Node or missing webhook secret"}, status=401)

        try:
            verify_webhook_signature(
                secret=node.webhook_secret,
                timestamp_header=timestamp_header,
                signature_header=signature_header,
                raw_body=raw_body,
            )
        except WebhookReplayError as err:
            _logger.warning("Rejected replayed Zetik webhook for node %s: %s", event.node_id, err)
            return _json_response({"error": str(err)}, status=401)
        except WebhookAuthError as err:
            _logger.warning("Rejected invalid Zetik webhook signature for node %s: %s", event.node_id, err)
            return _json_response({"error": str(err)}, status=403)

        result = node._handle_webhook_event(event)
        return _json_response(
            {
                "status": "ok",
                "event_id": event.event_id,
                "event_type": event.event_type,
                "updated": result,
            },
            status=200,
        )
