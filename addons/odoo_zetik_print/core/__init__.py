# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python, zero-Odoo-dependency core library for `odoo_zetik_print`."""

from .chatter import render_failed_badge, render_failover_badge, render_printed_badge
from .idempotency import build_initial_idempotency_key, build_reprint_idempotency_key
from .mapping_engine import (
    DictRecord,
    FieldDescriptor,
    FieldMappingSpec,
    MappingPathError,
    VALID_FORMATTERS,
    VALID_GRANULARITIES,
    evaluate_mapping_rule,
    format_value,
    resolve_field_path,
)
from .pairing import PAIRING_KEY_PREFIX, PairingKeyError, PairingPayload, decode_pairing_key
from .routing import RoutingDecision, RoutingError, resolve_printer_pool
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
    "decode_pairing_key",
    "evaluate_mapping_rule",
    "format_value",
    "render_failed_badge",
    "render_failover_badge",
    "render_printed_badge",
    "resolve_field_path",
    "resolve_printer_pool",
]
