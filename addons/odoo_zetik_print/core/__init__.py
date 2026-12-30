# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python, zero-Odoo-dependency core library for `odoo_zetik_print`."""

from .chatter import (
    render_failed_badge,
    render_failover_badge,
    render_hardware_alert_badge,
    render_not_started_badge,
    render_printed_badge,
    render_reprint_badge,
)
from .idempotency import build_initial_idempotency_key, build_reprint_idempotency_key
from .mapping_engine import (
    DictRecord,
    FieldDescriptor,
    FieldMappingSpec,
    MappingPathError,
    VALID_FORMATTERS,
    VALID_GRANULARITIES,
    check_rule_paths,
    evaluate_mapping_rule,
    format_value,
    resolve_field_path,
)
from .pairing import PAIRING_KEY_PREFIX, PairingKeyError, PairingPayload, decode_pairing_key
from .pool_health import derive_pool_health, has_wear_alert
from .reprint import (
    REPRINT_REASON_CHOICES,
    REPRINT_REASON_LABELS,
    ReprintDispatchPlan,
    ReprintPermissionError,
    ReprintValidationError,
    build_reprint_dispatch_plan,
    validate_reprint_request,
)
from .routing import RoutingDecision, RoutingError, resolve_printer_pool
from .sscc import (
    SsccResolution,
    SsccValidationError,
    build_package_sync_values,
    compute_sscc_check_digit,
    resolve_package_sscc,
    validate_sscc18,
)
from .webhooks import (
    DEFAULT_MAX_SKEW_SECONDS,
    WebhookAuthError,
    WebhookError,
    WebhookEvent,
    WebhookPayloadError,
    WebhookReplayError,
    build_bus_notification_payload,
    compute_webhook_signature,
    parse_webhook_event,
    verify_webhook_signature,
)
from .zetik_client import (
    ZetikApiError,
    ZetikAuthError,
    ZetikClientError,
    ZetikEdgeClient,
    ZetikTransportError,
)

__all__ = [
    "DictRecord",
    "FieldDescriptor",
    "FieldMappingSpec",
    "MappingPathError",
    "PAIRING_KEY_PREFIX",
    "PairingKeyError",
    "PairingPayload",
    "RoutingDecision",
    "RoutingError",
    "VALID_FORMATTERS",
    "VALID_GRANULARITIES",
    "ZetikApiError",
    "ZetikAuthError",
    "ZetikClientError",
    "ZetikEdgeClient",
    "ZetikTransportError",
    "build_initial_idempotency_key",
    "build_reprint_idempotency_key",
    "check_rule_paths",
    "decode_pairing_key",
    "derive_pool_health",
    "evaluate_mapping_rule",
    "format_value",
    "has_wear_alert",
    "render_failed_badge",
    "render_failover_badge",
    "render_not_started_badge",
    "render_printed_badge",
    "resolve_field_path",
    "resolve_printer_pool",
]
